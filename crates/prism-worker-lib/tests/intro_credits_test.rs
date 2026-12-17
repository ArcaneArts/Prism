//! Phase 3 Cycle 6: intro / credits detection. Generates the synthetic season from
//! `tests/fixtures/generate_intro_fixtures.sh` (3 episodes sharing an intro at different offsets
//! plus a shared credits tail, and one chaptered episode), runs a live worker over it and asserts
//! the detected ranges are within ±1 s of `ground_truth.json`, that playback sessions carry the
//! markers, that manual overrides win, and that the source files are untouched.

use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::time::Duration;

use prism_core::WorkerRuntimeConfig;
use prism_protocol::{
    AuthResponse, MarkerType, MediaItemSummaryDto, MediaMarkerDto, PlaybackSessionResponse,
};
use prism_worker_lib::PrismWorkerHandle;
use reqwest::Method;
use serde_json::json;

const TOLERANCE_MS: i64 = 1_000;

struct Api {
    http: reqwest::Client,
    base: String,
}

impl Api {
    async fn call(
        &self,
        method: Method,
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
        method: Method,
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
        method: Method,
        token: &str,
        path: &str,
        body: Option<serde_json::Value>,
    ) -> u16 {
        self.call(method, token, path, body).await.status().as_u16()
    }
}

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
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

fn snapshot(root: &Path) -> Vec<(String, u64, u64, i64)> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for e in std::fs::read_dir(&dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                stack.push(p);
            } else {
                let md = std::fs::metadata(&p).unwrap();
                out.push((
                    p.display().to_string(),
                    md.ino(),
                    md.len(),
                    md.mtime() * 1_000_000_000 + md.mtime_nsec(),
                ));
            }
        }
    }
    out.sort();
    out
}

fn secs_to_ms(v: &serde_json::Value) -> (i64, i64) {
    let a = v.as_array().unwrap();
    (
        (a[0].as_f64().unwrap() * 1000.0).round() as i64,
        (a[1].as_f64().unwrap() * 1000.0).round() as i64,
    )
}

fn assert_close(label: &str, got: &MediaMarkerDto, want: (i64, i64), source: &str) {
    assert_eq!(got.source, source, "{label}: source");
    assert!(
        (got.start_ms - want.0).abs() <= TOLERANCE_MS
            && (got.end_ms - want.1).abs() <= TOLERANCE_MS,
        "{label}: detected {}..{} ms, expected {}..{} ms (±{TOLERANCE_MS})",
        got.start_ms,
        got.end_ms,
        want.0,
        want.1
    );
}

fn marker(markers: &[MediaMarkerDto], t: MarkerType) -> Option<&MediaMarkerDto> {
    markers.iter().find(|m| m.marker_type == t)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn intro_and_credits_detected_from_chapters_and_cross_episode_audio() {
    let media = tempfile::tempdir().unwrap();
    let script = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/generate_intro_fixtures.sh");
    let gen = std::process::Command::new("bash")
        .arg(&script)
        .arg(media.path())
        .output()
        .unwrap();
    assert!(
        gen.status.success(),
        "fixture generator failed: {}",
        String::from_utf8_lossy(&gen.stderr)
    );
    let truth: serde_json::Value =
        serde_json::from_slice(&std::fs::read(media.path().join("ground_truth.json")).unwrap())
            .unwrap();
    // The library only sees the TV tree.
    let root = media.path().join("TV");
    let before = snapshot(&root);

    let data_dir = tempfile::tempdir().unwrap();
    let handle = PrismWorkerHandle::start(
        WorkerRuntimeConfig {
            bind_addr: "127.0.0.1:0".parse().unwrap(),
            data_dir: data_dir.path().to_path_buf(),
            database_url: None,
            display_name: "Intro Test".into(),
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
    let admin: AuthResponse = api
        .http
        .post(format!("{}/api/v1/auth/bootstrap", api.base))
        .json(&json!({"setup_token": null, "username": "alice", "display_name": "Alice", "password": "alice-password", "worker_display_name": null}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let a = admin.access_token.clone();
    let viewer: serde_json::Value = api
        .ok(Method::POST, &a, "/api/v1/admin/users", Some(json!({"username": "bob", "display_name": "Bob", "password": "bob-password", "is_admin": false})))
        .await;
    let bob: AuthResponse = api
        .http
        .post(format!("{}/api/v1/auth/login", api.base))
        .json(&json!({"username": "bob", "password": "bob-password", "device_id": "dev-bob", "device_name": "test", "platform": "web"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let b = bob.access_token.clone();

    let src: serde_json::Value = api
        .ok(Method::POST, &a, "/api/v1/admin/sources", Some(json!({
            "name": "Shows", "driver_kind": "local_fs", "storage_connection_id": null, "encrypt_s3": false,
            "s3_filename_mode": "plaintext", "root_path_or_prefix": root.to_str().unwrap(),
            "access_mode": "read_only", "watch_enabled": false
        })))
        .await;
    let lib: serde_json::Value = api
        .ok(Method::POST, &a, "/api/v1/admin/libraries", Some(json!({
            "name": "TV", "content_type": "tv", "description": null, "default_upload_source_id": null,
            "default_upload_subpath": null,
            "sources": [{"source_id": src["id"], "priority": 0, "include_globs": [], "exclude_globs": [], "allow_uploads": false}]
        })))
        .await;
    let lib_id = lib["id"].as_str().unwrap().to_string();

    // Episode NFOs name the episode; the series comes from the file name ("Prism Signal").
    let series: Vec<MediaItemSummaryDto> = wait_for("series item", 60, || async {
        let s: Vec<MediaItemSummaryDto> = api
            .ok(
                Method::GET,
                &a,
                &format!("/api/v1/libraries/{lib_id}/items?kind=series"),
                None,
            )
            .await;
        (!s.is_empty()).then_some(s)
    })
    .await;
    assert_eq!(
        series.iter().map(|s| s.title.as_str()).collect::<Vec<_>>(),
        ["Prism Signal"]
    );

    let episodes: Vec<MediaItemSummaryDto> = wait_for("4 episodes identified", 90, || async {
        let items: Vec<MediaItemSummaryDto> = api
            .ok(
                Method::GET,
                &a,
                &format!("/api/v1/libraries/{lib_id}/items?kind=episode"),
                None,
            )
            .await;
        let titles = [
            "Signal One",
            "Signal Two",
            "Signal Three",
            "Chaptered Return",
        ];
        (items.len() == 4 && titles.iter().all(|t| items.iter().any(|i| i.title == *t)))
            .then_some(items)
    })
    .await;
    let by_title = |t: &str| {
        episodes
            .iter()
            .find(|e| e.title == t)
            .unwrap_or_else(|| panic!("no episode {t}: {episodes:?}"))
    };

    // Season 1: cross-episode audio alignment.
    for ep in truth["season1"].as_array().unwrap() {
        let item = by_title(ep["title"].as_str().unwrap());
        let path = format!("/api/v1/items/{}/markers", item.id);
        let markers: Vec<MediaMarkerDto> = wait_for("season 1 intro + credits", 120, || async {
            let m: Vec<MediaMarkerDto> = api.ok(Method::GET, &a, &path, None).await;
            (marker(&m, MarkerType::Intro).is_some() && marker(&m, MarkerType::Credits).is_some())
                .then_some(m)
        })
        .await;
        let label = ep["file"].as_str().unwrap();
        assert_close(
            &format!("{label} intro"),
            marker(&markers, MarkerType::Intro).unwrap(),
            secs_to_ms(&ep["intro"]),
            "fingerprint",
        );
        assert_close(
            &format!("{label} credits"),
            marker(&markers, MarkerType::Credits).unwrap(),
            secs_to_ms(&ep["credits"]),
            "fingerprint",
        );
        assert!(
            marker(&markers, MarkerType::Recap).is_none(),
            "{label}: no recap expected"
        );
    }

    // Season 2: container chapters (Intro, End Credits, and a "Previously on" recap).
    let ch = &truth["chaptered"];
    let chaptered = by_title(ch["title"].as_str().unwrap());
    let path = format!("/api/v1/items/{}/markers", chaptered.id);
    let markers: Vec<MediaMarkerDto> = wait_for("chapter markers", 60, || async {
        let m: Vec<MediaMarkerDto> = api.ok(Method::GET, &a, &path, None).await;
        (m.len() >= 3).then_some(m)
    })
    .await;
    assert_close(
        "chaptered intro",
        marker(&markers, MarkerType::Intro).unwrap(),
        secs_to_ms(&ch["intro"]),
        "chapter",
    );
    assert_close(
        "chaptered credits",
        marker(&markers, MarkerType::Credits).unwrap(),
        secs_to_ms(&ch["credits"]),
        "chapter",
    );
    assert_close(
        "chaptered recap",
        marker(&markers, MarkerType::Recap).unwrap(),
        secs_to_ms(&ch["recap"]),
        "chapter",
    );

    // Playback sessions carry the effective markers.
    let s1e2 = by_title("Signal Two");
    let session: PlaybackSessionResponse = api
        .ok(Method::POST, &a, "/api/v1/playback/session", Some(json!({
            "item_id": s1e2.id, "media_file_id": null, "start_position_ms": null,
            "audio_stream_index": null, "subtitle_stream_index": null,
            "capabilities": {"containers": ["webm"], "video_codecs": ["vp9"], "audio_codecs": ["opus"],
                             "supports_s3_direct_decrypt": true, "max_bitrate_bps": null}
        })))
        .await;
    assert_close(
        "session intro",
        marker(&session.markers, MarkerType::Intro).unwrap(),
        secs_to_ms(&truth["season1"][1]["intro"]),
        "fingerprint",
    );

    // Non-admins can read but not override; a manual override wins and can be removed again.
    let st = api
        .status(
            Method::PUT,
            &b,
            &format!("/api/v1/items/{}/markers/intro", s1e2.id),
            Some(json!({"marker_type": "intro", "start_ms": 0, "end_ms": 1000})),
        )
        .await;
    assert!(
        st == 403 || st == 404,
        "viewer override must be refused: {st}"
    );
    assert_eq!(
        api.status(
            Method::GET,
            &b,
            &format!("/api/v1/items/{}/markers", s1e2.id),
            None
        )
        .await,
        404,
        "bob has no library access yet"
    );
    let st = api
        .status(Method::PUT, &a, &format!("/api/v1/admin/users/{}/permissions", viewer["id"].as_str().unwrap()), Some(json!({"permissions": [
            {"library_id": lib_id, "access_level": "read", "can_delete": false, "can_download": false}
        ]})))
        .await;
    assert!((200..300).contains(&st), "set permissions: {st}");
    let seen: Vec<MediaMarkerDto> = api
        .ok(
            Method::GET,
            &b,
            &format!("/api/v1/items/{}/markers", s1e2.id),
            None,
        )
        .await;
    assert!(marker(&seen, MarkerType::Intro).is_some());
    assert_eq!(
        api.status(
            Method::PUT,
            &a,
            &format!("/api/v1/items/{}/markers/intro", s1e2.id),
            Some(json!({"marker_type": "credits", "start_ms": 0, "end_ms": 1000}))
        )
        .await,
        400
    );
    assert_eq!(
        api.status(
            Method::PUT,
            &a,
            &format!("/api/v1/items/{}/markers/intro", s1e2.id),
            Some(json!({"marker_type": "intro", "start_ms": 5000, "end_ms": 5000}))
        )
        .await,
        400
    );
    let manual: Vec<MediaMarkerDto> = api
        .ok(
            Method::PUT,
            &a,
            &format!("/api/v1/items/{}/markers/intro", s1e2.id),
            Some(json!({"marker_type": "intro", "start_ms": 12000, "end_ms": 33000})),
        )
        .await;
    let m = marker(&manual, MarkerType::Intro).unwrap();
    assert_eq!(
        (m.source.as_str(), m.start_ms, m.end_ms),
        ("manual", 12000, 33000)
    );
    assert_eq!(
        api.status(
            Method::DELETE,
            &a,
            &format!("/api/v1/items/{}/markers/intro", s1e2.id),
            None
        )
        .await,
        204
    );
    assert_eq!(
        api.status(
            Method::DELETE,
            &a,
            &format!("/api/v1/items/{}/markers/intro", s1e2.id),
            None
        )
        .await,
        404
    );
    let back: Vec<MediaMarkerDto> = api
        .ok(
            Method::GET,
            &a,
            &format!("/api/v1/items/{}/markers", s1e2.id),
            None,
        )
        .await;
    assert_eq!(
        marker(&back, MarkerType::Intro).unwrap().source,
        "fingerprint"
    );

    // Re-detection reuses the cached prints and reproduces the same ranges.
    assert_eq!(
        api.status(
            Method::POST,
            &a,
            &format!("/api/v1/items/{}/markers/detect", s1e2.id),
            None
        )
        .await,
        202
    );
    assert_eq!(
        api.status(
            Method::POST,
            &b,
            &format!("/api/v1/items/{}/markers/detect", s1e2.id),
            None
        )
        .await,
        403
    );
    tokio::time::sleep(Duration::from_secs(6)).await;
    let again: Vec<MediaMarkerDto> = api
        .ok(
            Method::GET,
            &a,
            &format!("/api/v1/items/{}/markers", s1e2.id),
            None,
        )
        .await;
    assert_close(
        "re-detected intro",
        marker(&again, MarkerType::Intro).unwrap(),
        secs_to_ms(&truth["season1"][1]["intro"]),
        "fingerprint",
    );

    // Analysis is read-only.
    assert_eq!(
        snapshot(&root),
        before,
        "source files changed during analysis"
    );
    handle.shutdown().await;
}
