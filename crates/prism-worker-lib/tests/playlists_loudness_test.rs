//! Phase 3 Cycle 4: playlists (manual / smart / collaborative), ratings, play history & stats,
//! playback preferences and the pure-Rust R128 loudness job — over real HTTP against a live
//! worker with embedded PostgreSQL. With `PRISM_TEST_MINIO_ENDPOINT` set, the R128 job also runs
//! on an encrypted S3 upload (decrypted to a worker temp file, never written back to S3).

use std::io::Write;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::time::Duration;

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use prism_core::{ItemKind, RelPath, WorkerRuntimeConfig};
use prism_crypto::{encrypt_all, PrismCryptFileKey};
use prism_protocol::{
    AuthResponse, ListenHomeResponse, LoudnessDto, PlayHistoryEntryDto, PlaylistDetailResponse,
    PlaylistDto, UploadSessionResponse, UserActivityResponse,
};
use prism_storage::StorageDriver;
use prism_worker_lib::PrismWorkerHandle;
use serde_json::json;
use uuid::Uuid;

fn write_sine_wav(path: &Path, peak_dbfs: f64, seconds: f64) {
    let (rate, channels) = (48_000u32, 2u16);
    let amp = 10f64.powf(peak_dbfs / 20.0);
    let frames = (seconds * rate as f64) as u32;
    let data_len = frames * channels as u32 * 2;
    let mut out = Vec::with_capacity(44 + data_len as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * channels as u32 * 2).to_le_bytes());
    out.extend_from_slice(&(channels * 2).to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for i in 0..frames {
        let s =
            (amp * (2.0 * std::f64::consts::PI * 1000.0 * i as f64 / rate as f64).sin() * 32767.0)
                .round() as i16;
        for _ in 0..channels {
            out.extend_from_slice(&s.to_le_bytes());
        }
    }
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::File::create(path)
        .unwrap()
        .write_all(&out)
        .unwrap();
}

struct Api {
    http: reqwest::Client,
    base: String,
}

impl Api {
    async fn call(
        &self,
        method: reqwest::Method,
        token: &str,
        path: &str,
        body: Option<serde_json::Value>,
    ) -> reqwest::Response {
        let mut req = self
            .http
            .request(method, format!("{}{path}", self.base))
            .bearer_auth(token);
        if let Some(b) = body {
            req = req.json(&b);
        }
        req.send().await.unwrap()
    }
    async fn ok<T: serde::de::DeserializeOwned>(
        &self,
        method: reqwest::Method,
        token: &str,
        path: &str,
        body: Option<serde_json::Value>,
    ) -> T {
        let res = self.call(method, token, path, body).await;
        let status = res.status();
        let text = res.text().await.unwrap();
        assert!(status.is_success(), "{path}: {status} {text}");
        serde_json::from_str(&text).unwrap_or_else(|e| panic!("{path}: {e}: {text}"))
    }
    async fn status(
        &self,
        method: reqwest::Method,
        token: &str,
        path: &str,
        body: Option<serde_json::Value>,
    ) -> u16 {
        self.call(method, token, path, body).await.status().as_u16()
    }
}

use reqwest::Method;

async fn wait_for<T, F, Fut>(what: &str, secs: u64, mut f: F) -> T
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Option<T>>,
{
    let deadline = tokio::time::Instant::now() + Duration::from_secs(secs);
    loop {
        if let Some(v) = f().await {
            return v;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for {what}"
        );
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

fn snapshot(root: &Path) -> Vec<(String, u64, u64, i64)> {
    let mut out = Vec::new();
    for entry in walkdir(root) {
        let md = std::fs::metadata(&entry).unwrap();
        out.push((
            entry.display().to_string(),
            md.ino(),
            md.len(),
            md.mtime_nsec() + md.mtime() * 1_000_000_000,
        ));
    }
    out.sort();
    out
}

fn walkdir(root: &Path) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for e in std::fs::read_dir(&dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                stack.push(p);
            } else {
                out.push(p);
            }
        }
    }
    out
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn playlists_smart_rules_history_stats_and_r128_loudness() {
    let media = tempfile::tempdir().unwrap();
    let album = media
        .path()
        .join("Music")
        .join("Prism Tones")
        .join("Calibration");
    write_sine_wav(&album.join("01 - Loud Tone.wav"), -14.0, 12.0);
    write_sine_wav(&album.join("02 - Quiet Tone.wav"), -30.0, 12.0);
    let before = snapshot(media.path());

    let data_dir = tempfile::tempdir().unwrap();
    let handle = PrismWorkerHandle::start(
        WorkerRuntimeConfig {
            bind_addr: "127.0.0.1:0".parse().unwrap(),
            data_dir: data_dir.path().to_path_buf(),
            database_url: None,
            display_name: "Playlists Test".into(),
            // Metadata providers point nowhere: tests never call the real services.
            musicbrainz_api_base_url: Some("http://127.0.0.1:9".into()),
            coverart_api_base_url: Some("http://127.0.0.1:9".into()),
            openlibrary_api_base_url: Some("http://127.0.0.1:9".into()),
            audnexus_api_base_url: Some("http://127.0.0.1:9".into()),
            audible_api_base_url: Some("http://127.0.0.1:9".into()),
            lrclib_api_base_url: Some("http://127.0.0.1:9".into()),
            deezer_api_base_url: Some("http://127.0.0.1:9".into()),
            itunes_api_base_url: Some("http://127.0.0.1:9".into()),
            tvmaze_api_base_url: Some("http://127.0.0.1:9".into()),
            ..Default::default()
        },
        None,
    )
    .await
    .unwrap();
    let api = Api {
        http: reqwest::Client::new(),
        base: format!("http://{}", handle.local_addr),
    };

    let alice: AuthResponse = api
        .http
        .post(format!("{}/api/v1/auth/bootstrap", api.base))
        .json(&json!({"setup_token": null, "username": "alice", "display_name": "Alice", "password": "alice-password", "worker_display_name": null}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let a = alice.access_token.clone();
    let mut tokens = Vec::new();
    let mut user_ids = Vec::new();
    for (u, d) in [("bob", "Bob"), ("dave", "Dave")] {
        let created: serde_json::Value = api
            .ok(Method::POST, &a, "/api/v1/admin/users", Some(json!({"username": u, "display_name": d, "password": format!("{u}-password"), "is_admin": false})))
            .await;
        user_ids.push(created["id"].as_str().unwrap().to_string());
        let login: AuthResponse = api
            .http
            .post(format!("{}/api/v1/auth/login", api.base))
            .json(&json!({"username": u, "password": format!("{u}-password"), "device_id": format!("dev-{u}"), "device_name": "test", "platform": "web"}))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        tokens.push(login.access_token);
    }
    let (b, d) = (tokens[0].clone(), tokens[1].clone());

    let src: serde_json::Value = api
        .ok(Method::POST, &a, "/api/v1/admin/sources", Some(json!({
            "name": "Tones", "driver_kind": "local_fs", "storage_connection_id": null, "encrypt_s3": false,
            "s3_filename_mode": "plaintext", "root_path_or_prefix": media.path().to_str().unwrap(),
            "access_mode": "read_only", "watch_enabled": false
        })))
        .await;
    let lib: serde_json::Value = api
        .ok(Method::POST, &a, "/api/v1/admin/libraries", Some(json!({
            "name": "Music", "content_type": "music", "description": null, "default_upload_source_id": null,
            "default_upload_subpath": null,
            "sources": [{"source_id": src["id"], "priority": 0, "include_globs": [], "exclude_globs": [], "allow_uploads": false}]
        })))
        .await;
    // Bob may read the library; Dave gets no library at all.
    let permissions = format!("/api/v1/admin/users/{}/permissions", user_ids[0]);
    let read = json!({"permissions": [
        {"library_id": lib["id"], "access_level": "read", "can_delete": false, "can_download": false}
    ]});
    assert_eq!(
        api.status(Method::PUT, &a, &permissions, Some(read.clone()))
            .await,
        204
    );

    let tracks = wait_for("both tones scanned", 30, || async {
        let home: ListenHomeResponse = api.ok(Method::GET, &a, "/api/v1/listen/home", None).await;
        (home.recent_tracks.len() >= 2).then_some(home.recent_tracks)
    })
    .await;
    let loud = tracks
        .iter()
        .find(|t| t.title.contains("Loud"))
        .expect("loud tone")
        .id;
    let quiet = tracks
        .iter()
        .find(|t| t.title.contains("Quiet"))
        .expect("quiet tone")
        .id;

    // ---- R128 job: untagged WAVs are measured in pure Rust (ReplayGain 2.0 reference -18 LUFS) ----
    for (item, level) in [(loud, -14.0f32), (quiet, -30.0f32)] {
        let l: LoudnessDto = wait_for("r128 measurement", 60, || async {
            api.ok::<Option<LoudnessDto>>(
                Method::GET,
                &a,
                &format!("/api/v1/items/{item}/loudness"),
                None,
            )
            .await
            .filter(|l| l.track_gain_db.is_some())
        })
        .await;
        assert_eq!(l.method, "r128");
        let lufs = l.integrated_lufs.unwrap();
        assert!(
            (lufs - level).abs() <= 0.5,
            "{level} dBFS tone measured {lufs} LUFS"
        );
        assert!((l.track_gain_db.unwrap() - (-18.0 - level)).abs() <= 0.5);
    }
    assert_eq!(
        before,
        snapshot(media.path()),
        "loudness analysis must not modify sources (inode/size/mtime)"
    );

    // ---- Manual playlist + collaboration permissions ----
    let created: PlaylistDetailResponse = api
        .ok(
            Method::POST,
            &a,
            "/api/v1/playlists",
            Some(json!({"name": "Calibration", "kind": "manual", "item_ids": [loud, quiet]})),
        )
        .await;
    let pid = created.playlist.id;
    assert_eq!(created.entries.len(), 2);
    assert!(created.playlist.is_owner && created.playlist.can_edit);
    assert_eq!(created.playlist.item_count, 2);
    assert_eq!(
        api.status(Method::GET, &b, &format!("/api/v1/playlists/{pid}"), None)
            .await,
        404,
        "private playlist hidden"
    );
    let _: PlaylistDetailResponse = api
        .ok(
            Method::PUT,
            &a,
            &format!("/api/v1/playlists/{pid}/collaborators"),
            Some(json!({"username": "BOB", "can_edit": false})),
        )
        .await;
    let as_bob: PlaylistDetailResponse = api
        .ok(Method::GET, &b, &format!("/api/v1/playlists/{pid}"), None)
        .await;
    assert!(!as_bob.playlist.can_edit && as_bob.entries.len() == 2);
    assert_eq!(
        api.status(
            Method::POST,
            &b,
            &format!("/api/v1/playlists/{pid}/items"),
            Some(json!({"item_ids": [loud]}))
        )
        .await,
        403
    );
    let _: PlaylistDetailResponse = api
        .ok(
            Method::PUT,
            &a,
            &format!("/api/v1/playlists/{pid}/collaborators"),
            Some(json!({"username": "bob", "can_edit": true})),
        )
        .await;
    let added: PlaylistDetailResponse = api
        .ok(
            Method::POST,
            &b,
            &format!("/api/v1/playlists/{pid}/items"),
            Some(json!({"item_ids": [loud]})),
        )
        .await;
    assert_eq!(added.entries.len(), 3);
    assert_eq!(
        added.entries[2].added_by_user_id.map(|u| u.to_string()),
        Some(user_ids[0].clone())
    );
    let order: Vec<Uuid> = added
        .entries
        .iter()
        .rev()
        .map(|e| e.entry_id.unwrap())
        .collect();
    let reordered: PlaylistDetailResponse = api
        .ok(
            Method::PUT,
            &b,
            &format!("/api/v1/playlists/{pid}/order"),
            Some(json!({"entry_ids": order})),
        )
        .await;
    assert_eq!(
        reordered
            .entries
            .iter()
            .map(|e| e.entry_id.unwrap())
            .collect::<Vec<_>>(),
        order
    );
    assert_eq!(
        api.status(
            Method::PATCH,
            &b,
            &format!("/api/v1/playlists/{pid}"),
            Some(json!({"name": "Hijacked"}))
        )
        .await,
        403
    );
    assert_eq!(
        api.status(
            Method::DELETE,
            &b,
            &format!("/api/v1/playlists/{pid}"),
            None
        )
        .await,
        403
    );
    // Dave has no library access: public visibility shows the playlist but none of its tracks.
    assert_eq!(
        api.status(Method::GET, &d, &format!("/api/v1/playlists/{pid}"), None)
            .await,
        404
    );
    let _: PlaylistDetailResponse = api
        .ok(
            Method::PATCH,
            &a,
            &format!("/api/v1/playlists/{pid}"),
            Some(json!({"visibility": "public"})),
        )
        .await;
    let as_dave: PlaylistDetailResponse = api
        .ok(Method::GET, &d, &format!("/api/v1/playlists/{pid}"), None)
        .await;
    assert!(as_dave.entries.is_empty() && !as_dave.playlist.can_edit);
    assert_eq!(as_dave.playlist.item_count, 0);
    assert_eq!(as_dave.playlist.total_duration_ms, 0);
    let public: Vec<PlaylistDto> = api.ok(Method::GET, &d, "/api/v1/playlists", None).await;
    let public = public.iter().find(|playlist| playlist.id == pid).unwrap();
    assert_eq!((public.item_count, public.total_duration_ms), (0, 0));
    assert_eq!(
        api.status(
            Method::POST,
            &d,
            &format!("/api/v1/playlists/{pid}/items"),
            Some(json!({"item_ids": [loud]}))
        )
        .await,
        403
    );
    let lists: Vec<PlaylistDto> = api.ok(Method::GET, &b, "/api/v1/playlists", None).await;
    assert!(lists
        .iter()
        .any(|p| p.id == pid && p.can_edit && !p.is_owner));

    assert_eq!(
        api.status(
            Method::PUT,
            &a,
            &permissions,
            Some(json!({"permissions":[]}))
        )
        .await,
        204
    );
    let restricted: ListenHomeResponse = api.ok(Method::GET, &b, "/api/v1/listen/home", None).await;
    let shelf = &restricted.recent_playlists[0];
    assert_eq!(shelf.playlist.id, pid);
    assert_eq!(
        (shelf.playlist.item_count, shelf.playlist.total_duration_ms),
        (0, 0)
    );
    assert!(shelf.cover_artifact_ids.is_empty());
    assert_eq!(
        api.status(
            Method::DELETE,
            &b,
            &format!("/api/v1/playlists/{pid}/items/{}", order[0]),
            None
        )
        .await,
        404
    );
    assert_eq!(
        api.status(
            Method::PUT,
            &b,
            &format!("/api/v1/playlists/{pid}/order"),
            Some(json!({"entry_ids":order}))
        )
        .await,
        400
    );
    assert_eq!(
        api.status(Method::PUT, &a, &permissions, Some(read.clone()))
            .await,
        204
    );
    let restored: PlaylistDetailResponse = api
        .ok(Method::GET, &b, &format!("/api/v1/playlists/{pid}"), None)
        .await;
    assert_eq!(
        restored
            .entries
            .iter()
            .map(|entry| entry.entry_id.unwrap())
            .collect::<Vec<_>>(),
        order
    );

    // ---- Smart playlists (rules evaluated in Postgres, per viewer) + ratings ----
    let _: serde_json::Value = api
        .ok(
            Method::PUT,
            &b,
            &format!("/api/v1/items/{quiet}/rating"),
            Some(json!({"rating": 5, "favorite": true})),
        )
        .await;
    assert_eq!(
        api.status(
            Method::PUT,
            &b,
            &format!("/api/v1/items/{quiet}/rating"),
            Some(json!({"rating": 9}))
        )
        .await,
        400
    );
    let fav_rules =
        json!({"match_mode": "all", "rules": [{"field": "rating", "operator": "gte", "value": 5}]});
    let smart: PlaylistDetailResponse = api
        .ok(Method::POST, &b, "/api/v1/playlists", Some(json!({"name": "Five stars", "kind": "smart", "smart_rules": fav_rules, "smart_sort": "title_asc"})))
        .await;
    assert_eq!(
        smart.entries.iter().map(|e| e.item.id).collect::<Vec<_>>(),
        vec![quiet]
    );
    assert!(smart.entries[0].entry_id.is_none());
    let home: ListenHomeResponse = api.ok(Method::GET, &b, "/api/v1/listen/home", None).await;
    let favorite = home
        .recent_playlists
        .iter()
        .find(|shelf| shelf.playlist.id == smart.playlist.id)
        .unwrap();
    assert_eq!(favorite.playlist.item_count, 1);
    assert_eq!(
        favorite.playlist.total_duration_ms,
        smart.entries[0].item.duration_ms.unwrap()
    );
    let preview_alice: Vec<serde_json::Value> = api
        .ok(
            Method::POST,
            &a,
            "/api/v1/playlists/smart/preview",
            Some(json!({"rules": fav_rules})),
        )
        .await;
    assert!(preview_alice.is_empty(), "ratings are per user");
    let by_title: Vec<serde_json::Value> = api
        .ok(
            Method::POST,
            &a,
            "/api/v1/playlists/smart/preview",
            Some(json!({
                "rules": {"match_mode": "any", "rules": [
                    {"field": "title", "operator": "contains", "value": "loud"},
                    {"field": "duration_ms", "operator": "gt", "value": 3_600_000}
                ]},
                "sort": "title_asc"
            })),
        )
        .await;
    assert_eq!(by_title.len(), 1);
    assert_eq!(by_title[0]["id"].as_str().unwrap(), loud.to_string());
    assert_eq!(
        api.status(Method::POST, &a, "/api/v1/playlists/smart/preview", Some(json!({"rules": {"rules": [{"field": "year", "operator": "contains", "value": "x"}]}}))).await,
        400
    );
    assert_eq!(
        api.status(
            Method::POST,
            &b,
            &format!("/api/v1/playlists/{}/items", smart.playlist.id),
            Some(json!({"item_ids": [loud]}))
        )
        .await,
        400
    );

    // ---- Play history & listening stats from the regular progress endpoint ----
    for pos in [0, 5_000, 10_000, 600_000_i64] {
        let _: serde_json::Value = api
            .ok(Method::PUT, &b, &format!("/api/v1/progress/{loud}"), Some(json!({"position_ms": pos.min(11_000), "percent_complete": 0.5, "playback_rate": 1.0})))
            .await;
    }
    let history: Vec<PlayHistoryEntryDto> = api
        .ok(Method::GET, &b, "/api/v1/me/history?kind=track", None)
        .await;
    assert_eq!(
        history.len(),
        1,
        "pings within the merge window form one session"
    );
    assert_eq!(history[0].item.id, loud);
    assert_eq!(history[0].played_ms, 11_000);
    let stats: serde_json::Value = api
        .ok(
            Method::GET,
            &b,
            "/api/v1/me/stats/listening?range=week",
            None,
        )
        .await;
    assert_eq!(stats["tracks_played"], 1);
    assert_eq!(
        stats["top_tracks"][0]["item_id"].as_str().unwrap(),
        loud.to_string()
    );
    assert_eq!(
        api.status(
            Method::GET,
            &b,
            "/api/v1/me/stats/listening?range=decade",
            None
        )
        .await,
        400
    );
    let play_count_rules =
        json!({"rules": [{"field": "play_count", "operator": "gte", "value": 1}]});
    let played: Vec<serde_json::Value> = api
        .ok(
            Method::POST,
            &b,
            "/api/v1/playlists/smart/preview",
            Some(json!({"rules": play_count_rules})),
        )
        .await;
    assert_eq!(played.len(), 1);

    assert_eq!(
        api.status(
            Method::PUT,
            &a,
            &permissions,
            Some(json!({"permissions":[]}))
        )
        .await,
        204
    );
    let hidden: UserActivityResponse = api.ok(Method::GET, &b, "/api/v1/me/activity", None).await;
    let revoked: serde_json::Value = api
        .ok(
            Method::GET,
            &b,
            "/api/v1/me/stats/listening?range=week",
            None,
        )
        .await;
    let audit: UserActivityResponse = api
        .ok(
            Method::GET,
            &a,
            &format!("/api/v1/admin/users/{}/activity", user_ids[0]),
            None,
        )
        .await;
    assert_eq!(audit.stats.listen_ms, 11_000);
    assert_eq!(audit.history[0].item.id, loud);
    assert_eq!(
        api.status(Method::PUT, &a, &permissions, Some(read)).await,
        204
    );
    let restored: UserActivityResponse = api.ok(Method::GET, &b, "/api/v1/me/activity", None).await;
    assert_eq!(restored.stats.listen_ms, 11_000);
    assert_eq!(restored.history[0].id, history[0].id);
    assert!(hidden.history.is_empty());
    assert_eq!(
        (
            hidden.stats.plays,
            hidden.stats.listen_ms,
            hidden.stats.last_played_at
        ),
        (0, 0, None)
    );
    assert_eq!(revoked["tracks_played"], 0);
    assert_eq!(revoked["top_tracks"], json!([]));
    assert_eq!(revoked["top_artists"], json!([]));

    // ---- Playback preferences (normalization mode) ----
    let prefs: serde_json::Value = api
        .ok(Method::GET, &b, "/api/v1/me/preferences/playback", None)
        .await;
    assert_eq!(prefs["normalization"], "track");
    let prefs: serde_json::Value = api
        .ok(Method::PUT, &b, "/api/v1/me/preferences/playback", Some(json!({"auto_skip_intro": true, "auto_skip_credits": false, "normalization": "album"})))
        .await;
    assert_eq!(
        (
            prefs["normalization"].as_str(),
            prefs["auto_skip_intro"].as_bool()
        ),
        (Some("album"), Some(true))
    );
    assert_eq!(
        api.status(Method::PUT, &b, "/api/v1/me/preferences/playback", Some(json!({"auto_skip_intro": false, "auto_skip_credits": false, "normalization": "loud"}))).await,
        400
    );
    assert_eq!(
        api.status(Method::POST, &b, "/api/v1/admin/loudness/analyze", None)
            .await,
        403
    );

    // ---- Optional: R128 on an encrypted S3 upload (plaintext never written to S3) ----
    if let Ok(minio_ep) = std::env::var("PRISM_TEST_MINIO_ENDPOINT") {
        let access =
            std::env::var("PRISM_TEST_MINIO_ACCESS_KEY").unwrap_or_else(|_| "minioadmin".into());
        let secret =
            std::env::var("PRISM_TEST_MINIO_SECRET_KEY").unwrap_or_else(|_| "minioadmin".into());
        let bucket = format!("prism-p3-r128-{}", prism_core::new_id());
        let s3 = prism_storage::S3Driver::new(prism_storage::S3Config {
            endpoint_url: Some(minio_ep.clone()),
            presign_public_endpoint_url: None,
            region: "us-east-1".into(),
            bucket: bucket.clone(),
            root_prefix: RelPath::root(),
            path_style: true,
            credentials: prism_storage::S3Credentials {
                access_key_id: access.clone(),
                secret_access_key: secret.clone(),
            },
        });
        s3.ensure_bucket().await.unwrap();
        let conn: serde_json::Value = api
            .ok(Method::POST, &a, "/api/v1/admin/storage-connections", Some(json!({
                "name": "MinIO", "endpoint_url": minio_ep, "region": "us-east-1", "bucket": bucket,
                "access_key_id": access, "secret_access_key": secret, "path_style": true, "presign_public_endpoint_url": null
            })))
            .await;
        let s3_src: serde_json::Value = api
            .ok(Method::POST, &a, "/api/v1/admin/sources", Some(json!({
                "name": "Encrypted", "driver_kind": "s3", "storage_connection_id": conn["id"], "encrypt_s3": true,
                "s3_filename_mode": "object_id", "root_path_or_prefix": "music", "access_mode": "read_write", "watch_enabled": false
            })))
            .await;
        let s3_lib: serde_json::Value = api
            .ok(Method::POST, &a, "/api/v1/admin/libraries", Some(json!({
                "name": "Cloud Music", "content_type": "music", "description": null, "default_upload_source_id": s3_src["id"],
                "default_upload_subpath": null,
                "sources": [{"source_id": s3_src["id"], "priority": 0, "include_globs": [], "exclude_globs": [], "allow_uploads": true}]
            })))
            .await;
        let wav = media.path().join("upload.wav");
        write_sine_wav(&wav, -20.0, 8.0);
        let plaintext = std::fs::read(&wav).unwrap();
        let up: UploadSessionResponse = api
            .ok(Method::POST, &a, "/api/v1/uploads", Some(json!({
                "target_library_id": s3_lib["id"], "target_source_id": s3_src["id"], "relative_path": "Cipher Tone.wav",
                "plaintext_size_bytes": plaintext.len(), "chunk_size_bytes": null, "conflict_policy": null,
                "pre_identified": {"provider": "manual", "external_id": "cipher-tone", "item_kind": ItemKind::Track,
                                   "title": "Cipher Tone", "year": 2026, "season_number": null, "episode_number": null}
            })))
            .await;
        let enc = up.encryption.expect("encrypted upload params");
        let key: [u8; 32] = STANDARD
            .decode(&enc.file_key_b64)
            .unwrap()
            .try_into()
            .unwrap();
        let salt: [u8; 32] = STANDARD
            .decode(&enc.file_salt_b64)
            .unwrap()
            .try_into()
            .unwrap();
        let fk = PrismCryptFileKey::from_parts(key, salt, enc.chunk_size_bytes).unwrap();
        let ciphertext = encrypt_all(&fk, &plaintext).unwrap();
        let presigned: serde_json::Value = api
            .ok(
                Method::GET,
                &a,
                &format!("/api/v1/uploads/{}/parts/1/presign", up.upload_id),
                None,
            )
            .await;
        let put = api
            .http
            .put(presigned["url"].as_str().unwrap())
            .body(ciphertext.clone())
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
        let etag = put.headers()["etag"].to_str().unwrap().to_string();
        let done: serde_json::Value = api
            .ok(
                Method::POST,
                &a,
                &format!("/api/v1/uploads/{}/complete", up.upload_id),
                Some(json!({"parts": [{"part_number": 1, "etag": etag}], "expected_blake3": null})),
            )
            .await;
        let cipher_item: Uuid = serde_json::from_value(done["item_ids"][0].clone()).unwrap();
        // Identification may already have queued the measurement; the sweep must not duplicate it.
        let _: serde_json::Value = api
            .ok(Method::POST, &a, "/api/v1/admin/loudness/analyze", None)
            .await;
        let again: serde_json::Value = api
            .ok(Method::POST, &a, "/api/v1/admin/loudness/analyze", None)
            .await;
        assert_eq!(
            again["enqueued"], 0,
            "a pending R128 job must not be queued twice: {again}"
        );
        let l: LoudnessDto = wait_for("encrypted r128", 60, || async {
            api.ok::<Option<LoudnessDto>>(
                Method::GET,
                &a,
                &format!("/api/v1/items/{cipher_item}/loudness"),
                None,
            )
            .await
            .filter(|l| l.track_gain_db.is_some())
        })
        .await;
        assert!((l.integrated_lufs.unwrap() - -20.0).abs() <= 0.5, "{l:?}");
        // Bucket still holds exactly the one ciphertext object; the worker temp copy is gone.
        let objects = s3.list_prefix(&RelPath::root()).await.unwrap();
        assert_eq!(objects.len(), 1, "{objects:?}");
        let stored = s3
            .read_range(&objects[0].relative_path, 0..64)
            .await
            .unwrap();
        assert_ne!(
            &stored[..],
            &plaintext[..64],
            "S3 must only ever hold ciphertext"
        );
        let tmp = data_dir.path().join("tmp").join("analysis");
        assert!(
            !tmp.exists() || std::fs::read_dir(&tmp).unwrap().next().is_none(),
            "analysis temp files must be removed"
        );
    }

    verify_interrupted_analysis(handle, loud).await;
}

async fn verify_interrupted_analysis(handle: PrismWorkerHandle, item: Uuid) {
    let config = (*handle.state.config).clone();
    let pool = handle.state.db.pool();
    let object: Uuid = sqlx::query_scalar(
        "DELETE FROM loudness_analysis WHERE item_id = $1 RETURNING source_object_id",
    )
    .bind(item)
    .fetch_one(pool)
    .await
    .unwrap();
    let job = prism_db::repos::jobs::enqueue_job(
        pool,
        prism_core::JobType::AnalyzeLoudness,
        json!({"source_object_id": object, "item_id": item}),
    )
    .await
    .unwrap();
    tokio::time::timeout(Duration::from_secs(60), async {
        while !handle.state.activity.snapshot().contains_key(&job.id) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("loudness job started");
    handle.shutdown().await;

    let database = prism_db::PrismDb::connect(&config.data_dir, None)
        .await
        .unwrap();
    let interrupted: (String, i32, bool) =
        sqlx::query_as("SELECT state, attempts, started_at IS NULL FROM jobs WHERE id = $1")
            .bind(job.id)
            .fetch_one(database.pool())
            .await
            .unwrap();
    let partial = prism_db::repos::markers::get_loudness(database.pool(), object)
        .await
        .unwrap();
    database.shutdown().await;
    assert_eq!(interrupted, ("queued".into(), 0, true));
    assert!(partial.is_none());

    let restarted = PrismWorkerHandle::start(config, None).await.unwrap();
    let measured: (f32, i32) = wait_for("requeued measurement", 60, || async {
        sqlx::query_as(
            "SELECT integrated_lufs, attempts FROM loudness_analysis, jobs
             WHERE source_object_id = $1 AND jobs.id = $2 AND state = 'succeeded'",
        )
        .bind(object)
        .bind(job.id)
        .fetch_optional(restarted.state.db.pool())
        .await
        .unwrap()
    })
    .await;
    restarted.shutdown().await;
    assert!((measured.0 + 14.0).abs() <= 0.5);
    assert_eq!(measured.1, 1);
}
