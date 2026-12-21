//! Prism's own Cast receiver: the receiver app ID setting (`/api/v1/cast/config`,
//! `/api/v1/admin/settings/cast`), which links get direct S3 delivery, and
//! `GET /api/v1/cast/direct/{token}` handing the receiver a presigned URL and the file's key so it
//! decrypts on the device. The encrypted S3 part needs `PRISM_TEST_MINIO_ENDPOINT`.

mod common;

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use chrono::{DateTime, NaiveDateTime, Utc};
use common::Harness;
use prism_crypto::{PrismCryptFileKey, decrypt_all};
use prism_protocol::{CastConfigResponse, CastDirectResponse, CastLinkResponse};
use reqwest::StatusCode;
use serde_json::{Value, json};

fn make_clip(path: &Path) {
    let ok = Command::new("ffmpeg")
        .args([
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=320x180:rate=24:duration=4",
        ])
        .args(["-f", "lavfi", "-i", "sine=frequency=440:duration=4"])
        .args([
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-shortest",
            "-movflags",
            "+faststart",
        ])
        .arg(path)
        .status()
        .expect("ffmpeg")
        .success();
    assert!(ok, "ffmpeg failed to make the test clip");
}

async fn link(h: &Harness, item: &str, receiver: &str, custom: bool) -> CastLinkResponse {
    let resp = h
        .http
        .post(format!("{}/api/v1/cast/links", h.base))
        .bearer_auth(&h.token)
        .json(&json!({"item_id": item, "media_file_id": null, "receiver": receiver, "custom_receiver": custom}))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CREATED);
    resp.json().await.unwrap()
}

fn token_of(link: &CastLinkResponse) -> &str {
    link.url
        .trim_end_matches("/index.m3u8")
        .rsplit('/')
        .next()
        .unwrap()
}

async fn set_account_limit(worker: &Harness, limit: Option<i64>) {
    let owner: Value = worker.get("/api/v1/auth/me").await;
    let id = owner["id"].as_str().unwrap();
    worker
        .http
        .patch(format!("{}/api/v1/admin/users/{id}", worker.base))
        .bearer_auth(&worker.token)
        .json(&json!({"max_bitrate_bps": limit}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
}

async fn direct_status(h: &Harness, link: &CastLinkResponse) -> StatusCode {
    reqwest::get(format!("{}/api/v1/cast/direct/{}", h.base, token_of(link)))
        .await
        .unwrap()
        .status()
}

async fn credentials(worker: &Harness, cast: &CastLinkResponse) -> CastDirectResponse {
    let response = worker
        .http
        .get(format!(
            "{}/api/v1/cast/direct/{}",
            worker.base,
            token_of(cast)
        ))
        .send()
        .await
        .map_err(reqwest::Error::without_url)
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()["cache-control"], "no-store");
    response
        .json()
        .await
        .map_err(reqwest::Error::without_url)
        .unwrap()
}

fn check_deadline(direct: &CastDirectResponse, deadline: DateTime<Utc>) {
    let url = url::Url::parse(&direct.url).unwrap();
    let field = |name: &str| {
        url.query_pairs()
            .find(|(key, _)| key == name)
            .unwrap()
            .1
            .into_owned()
    };
    let signed = NaiveDateTime::parse_from_str(&field("X-Amz-Date"), "%Y%m%dT%H%M%SZ")
        .unwrap()
        .and_utc();
    let seconds = field("X-Amz-Expires").parse::<i64>().unwrap();
    let expiry = signed + chrono::Duration::seconds(seconds);
    eprintln!(
        "S3 GET: {seconds}s signed, {}ms until authorization ends",
        (deadline - signed).num_milliseconds()
    );
    assert!((1..=7200).contains(&seconds));
    assert!(expiry <= deadline);
    assert_eq!(direct.expires_at, expiry);
}

async fn bucket_get(worker: &Harness, direct: &CastDirectResponse) -> reqwest::Response {
    worker
        .http
        .get(&direct.url)
        .send()
        .await
        .map_err(reqwest::Error::without_url)
        .unwrap()
}

async fn put_app_id(h: &Harness, id: Option<&str>) -> reqwest::Response {
    h.http
        .put(format!("{}/api/v1/admin/settings/cast", h.base))
        .bearer_auth(&h.token)
        .json(&json!({ "receiver_app_id": id }))
        .send()
        .await
        .unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn receiver_app_id_setting() {
    let media = tempfile::tempdir().unwrap();
    let h = Harness::start(media.path(), None).await;

    let c: CastConfigResponse = h.get("/api/v1/cast/config").await;
    assert_eq!(c.receiver_app_id, None);
    assert_eq!(c.source, "default");
    assert_eq!(c.receiver_path, "/cast-receiver/");

    let bad = put_app_id(&h, Some("not-an-id")).await;
    assert_eq!(bad.status(), StatusCode::BAD_REQUEST);
    let set: CastConfigResponse = put_app_id(&h, Some(" 1a2b3c4d "))
        .await
        .json()
        .await
        .unwrap();
    assert_eq!(set.receiver_app_id.as_deref(), Some("1A2B3C4D"));
    assert_eq!(set.source, "setting");
    let read: CastConfigResponse = h.get("/api/v1/cast/config").await;
    assert_eq!(read.receiver_app_id.as_deref(), Some("1A2B3C4D"));
    let cleared: CastConfigResponse = put_app_id(&h, Some("")).await.json().await.unwrap();
    assert_eq!(cleared.receiver_app_id, None);

    // Only admins change it; any signed-in user may read it.
    let anon = reqwest::Client::new()
        .put(format!("{}/api/v1/admin/settings/cast", h.base))
        .json(&json!({"receiver_app_id": "1A2B3C4D"}))
        .send()
        .await
        .unwrap();
    assert_eq!(anon.status(), StatusCode::UNAUTHORIZED);

    // The receiver page is served at its folder path, not the SPA fallback.
    let page = reqwest::get(format!("{}/cast-receiver/", h.base))
        .await
        .unwrap();
    assert_eq!(page.status(), StatusCode::OK);
    let html = page.text().await.unwrap();
    assert!(
        html.contains("prism-receiver-status"),
        "got the app, not the receiver: {html}"
    );
    for script in ["/cast-receiver/sw.js?v=2", "/prism-media-sw.js"] {
        let sw = reqwest::get(format!("{}{script}", h.base)).await.unwrap();
        assert_eq!(sw.status(), StatusCode::OK);
        assert!(
            sw.headers()["content-type"]
                .to_str()
                .unwrap()
                .contains("javascript")
        );
    }
    h.worker.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn local_files_never_get_direct_delivery() {
    let media = tempfile::tempdir().unwrap();
    make_clip(&media.path().join("Harbor Lights (2021).mp4"));
    let h = Harness::start(media.path(), None).await;
    h.scan().await;
    let item = wait_filed(&h, "Harbor Lights").await;

    let custom = link(&h, &item, "chromecast", true).await;
    assert!(!custom.direct, "a local file streams from the worker");
    assert_eq!(direct_status(&h, &custom).await, StatusCode::NOT_FOUND);
    h.worker.shutdown().await;
}

/// Waits until a scanned or uploaded movie titled like `title` has its file attached; returns its
/// item id. (Uploaded encrypted files are filed by name; the cloud lane probes them later.)
async fn wait_filed(h: &Harness, title: &str) -> String {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(90);
    loop {
        let items: Vec<Value> = h
            .get(&format!("/api/v1/libraries/{}/items", h.library.id))
            .await;
        if let Some(it) = items
            .iter()
            .find(|i| i["title"].as_str().is_some_and(|t| t.contains(title)))
        {
            let id = it["id"].as_str().unwrap().to_string();
            let d: Value = h.get(&format!("/api/v1/items/{id}")).await;
            if d["files"][0]["id"].is_string() {
                return id;
            }
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "{title} was never filed"
        );
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn raw_s3_cast_cannot_outlive_the_sending_session() {
    use prism_storage::StorageDriver;
    use prism_worker_lib::state::ResolvedDriver;

    let Ok(endpoint) = std::env::var("PRISM_TEST_MINIO_ENDPOINT") else {
        eprintln!("PRISM_TEST_MINIO_ENDPOINT unset: skipping raw S3 Cast expiry");
        return;
    };
    let media = tempfile::tempdir().unwrap();
    let worker = Harness::start(media.path(), None).await;
    let private =
        common::unattached_minio_source(&worker, &endpoint, "prism-cast", "private").await;
    let raw = worker.post("/api/v1/admin/sources", json!({
        "name":"Raw S3", "driver_kind":"s3", "storage_connection_id":private["storage_connection_id"],
        "encrypt_s3":false, "root_path_or_prefix":"raw", "access_mode":"read_write", "watch_enabled":false
    })).await;
    let id = serde_json::from_value(raw["id"].clone()).unwrap();
    common::attach_upload_source(
        &worker.http,
        &worker.base,
        &worker.token,
        &worker.library,
        id,
    )
    .await;
    let state = &worker.worker.state;
    let pool = state.db.pool();
    let source = prism_db::repos::storage::get_source(pool, id)
        .await
        .unwrap()
        .unwrap();
    let ResolvedDriver::S3(driver) = state.resolve_source_driver(&source).await.unwrap() else {
        panic!("expected S3 source");
    };
    let fixtures = tempfile::tempdir().unwrap();
    let name = "Voyage (2024).mp4";
    let path = fixtures.path().join(name);
    make_clip(&path);
    let clip = std::fs::read(&path).unwrap();
    driver
        .put_bytes(
            &prism_core::RelPath::parse(name).unwrap(),
            clip.clone().into(),
        )
        .await
        .unwrap();
    worker
        .post(&format!("/api/v1/admin/sources/{id}/scan"), json!({}))
        .await;
    let item = wait_filed(&worker, "Voyage").await;
    let existing = link(&worker, &item, "chromecast", true).await;
    let deadline = sqlx::query_scalar("UPDATE sessions SET expires_at = NOW() + INTERVAL '20 seconds' WHERE id = (SELECT session_id FROM cast_links WHERE id = $1) RETURNING expires_at")
        .bind(existing.id).fetch_one(pool).await.unwrap();
    let direct = credentials(&worker, &existing).await;
    check_deadline(&direct, deadline);
    assert!(direct.decryption.is_none());
    let response = bucket_get(&worker, &direct).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert!(response.bytes().await.unwrap().as_ref() == clip);
    let new = link(&worker, &item, "chromecast", true).await;
    assert_eq!(new.expires_at, deadline);
    check_deadline(&credentials(&worker, &new).await, deadline);
    worker.worker.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn encrypted_s3_direct_delivery() {
    let Ok(minio) = std::env::var("PRISM_TEST_MINIO_ENDPOINT") else {
        eprintln!("PRISM_TEST_MINIO_ENDPOINT unset: skipping the encrypted S3 cast receiver test");
        return;
    };
    let media = tempfile::tempdir().unwrap();
    let h = Harness::start(media.path(), None).await;
    let src = common::encrypted_minio_source(&h, &minio, "prism-cast", "movies").await;

    let clip_dir = tempfile::tempdir().unwrap();
    let clip_path = clip_dir.path().join("Nebula Drift (2024).mp4");
    make_clip(&clip_path);
    let clip = std::fs::read(&clip_path).unwrap();
    common::upload_encrypted(&h, &src["id"], "Nebula Drift (2024).mp4", &clip).await;
    let item = wait_filed(&h, "Nebula Drift").await;
    let detail: Value = h.get(&format!("/api/v1/items/{item}")).await;
    assert_eq!(detail["files"][0]["is_encrypted_s3"], true);

    // Google's Default Media Receiver and AirPlay can't decrypt: no direct delivery for them.
    let default_rx = link(&h, &item, "chromecast", false).await;
    assert!(!default_rx.direct);
    assert_eq!(direct_status(&h, &default_rx).await, StatusCode::NOT_FOUND);
    let airplay = link(&h, &item, "airplay", true).await;
    assert!(!airplay.direct);
    assert_eq!(direct_status(&h, &airplay).await, StatusCode::NOT_FOUND);

    // Prism's receiver: the link is direct, keeps the worker stream as its fallback, and the
    // direct endpoint (no bearer header, only the token) hands over the S3 URL and the key.
    let custom = link(&h, &item, "chromecast", true).await;
    assert!(custom.direct);
    assert!(custom.url.contains("/api/v1/cast/stream/"));
    let d = credentials(&h, &custom).await;
    assert!(d.url.starts_with(&minio));
    let ciphertext = bucket_get(&h, &d).await.bytes().await.unwrap();
    let dec = d
        .decryption
        .as_ref()
        .expect("encrypted file carries its key");
    assert_eq!(ciphertext.len() as u64, dec.ciphertext_size_bytes);
    let fk = PrismCryptFileKey::from_parts(
        STANDARD
            .decode(&dec.file_key_b64)
            .unwrap()
            .try_into()
            .unwrap(),
        STANDARD
            .decode(&dec.file_salt_b64)
            .unwrap()
            .try_into()
            .unwrap(),
        dec.chunk_size_bytes,
    )
    .unwrap();
    assert_eq!(
        decrypt_all(&fk, &ciphertext).unwrap(),
        clip,
        "decrypted bytes match the upload"
    );

    h.put(
        &format!("/api/v1/admin/libraries/{}/sources", h.library.id),
        json!({"sources":h.library.sources}),
    )
    .await;
    assert_eq!(direct_status(&h, &custom).await, StatusCode::UNAUTHORIZED);
    assert_eq!(
        h.http
            .get(&custom.url)
            .send()
            .await
            .map_err(reqwest::Error::without_url)
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
    assert!(bucket_get(&h, &d).await.bytes().await.unwrap() == ciphertext);
    common::attach_upload_source(
        &h.http,
        &h.base,
        &h.token,
        &h.library,
        serde_json::from_value(src["id"].clone()).unwrap(),
    )
    .await;
    assert_eq!(direct_status(&h, &custom).await, StatusCode::OK);

    let short = link(&h, &item, "chromecast", true).await;
    let pool = h.worker.state.db.pool();
    let deadline = sqlx::query_scalar("UPDATE cast_links SET expires_at = NOW() + INTERVAL '4 seconds' WHERE id = $1 RETURNING expires_at")
        .bind(short.id).fetch_one(pool).await.unwrap();
    let limited = credentials(&h, &short).await;
    check_deadline(&limited, deadline);
    check_deadline(&d, custom.expires_at);
    assert!(limited.decryption.is_some());
    assert!(bucket_get(&h, &limited).await.bytes().await.unwrap() == ciphertext);
    let last_second = deadline - chrono::Duration::milliseconds(750);
    tokio::time::sleep((last_second - Utc::now()).to_std().unwrap_or_default()).await;
    assert_eq!(direct_status(&h, &short).await, StatusCode::UNAUTHORIZED);
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(
        bucket_get(&h, &limited).await.status(),
        StatusCode::FORBIDDEN
    );

    set_account_limit(&h, Some(128_000)).await;
    assert_eq!(direct_status(&h, &custom).await, StatusCode::UNAUTHORIZED);
    for receiver in [&custom, &default_rx, &airplay] {
        assert_eq!(
            reqwest::get(&receiver.url).await.unwrap().status(),
            StatusCode::UNAUTHORIZED
        );
    }
    let capped = link(&h, &item, "chromecast", true).await;
    assert!(!capped.direct && capped.url.contains("/cast/hls/"));
    let raw = format!("{}/api/v1/cast/stream/{}", h.base, token_of(&capped));
    assert_eq!(
        reqwest::get(raw).await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );
    let segment = capped.url.replace("index.m3u8", "seg_00000.m4s");
    let bytes = reqwest::get(&segment)
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .bytes()
        .await
        .unwrap();
    assert!(!bytes.is_empty() && bytes.len() * 8 <= 128_000 * 4);
    eprintln!("Cast 128 kbps limit: {} bps", bytes.len() * 8 / 4);
    set_account_limit(&h, Some(64_000)).await;
    for asset in [&capped.url, &segment] {
        assert_eq!(
            reqwest::get(asset).await.unwrap().status(),
            StatusCode::UNAUTHORIZED
        );
    }
    let lower = link(&h, &item, "chromecast", true).await;
    assert!(!lower.direct && lower.url.contains("/cast/hls/"));
    let lower_segment = lower.url.replace("index.m3u8", "seg_00000.m4s");
    let bytes = reqwest::get(&lower_segment)
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .bytes()
        .await
        .unwrap();
    assert!(!bytes.is_empty() && bytes.len() * 8 <= 64_000 * 4);
    eprintln!("Cast 64 kbps limit: {} bps", bytes.len() * 8 / 4);
    set_account_limit(&h, None).await;
    assert_eq!(
        reqwest::get(&lower_segment).await.unwrap().status(),
        StatusCode::OK
    );
    assert_eq!(direct_status(&h, &custom).await, StatusCode::OK);

    // Revoking the link takes the key away with it.
    h.http
        .delete(format!("{}/api/v1/cast/links/{}", h.base, custom.id))
        .bearer_auth(&h.token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    assert_eq!(direct_status(&h, &custom).await, StatusCode::UNAUTHORIZED);
    let remaining = link(&h, &item, "chromecast", true).await;
    assert_eq!(direct_status(&h, &remaining).await, StatusCode::OK);
    let scratch = &h.worker.state.transcode_dir;
    assert!(scratch.join(lower.id.to_string()).is_dir());
    let next_profile = h
        .post("/api/v1/me/profiles", json!({"name": "Second viewer"}))
        .await;
    h.post(
        "/api/v1/me/profiles/select",
        json!({"profile_id": next_profile["id"]}),
    )
    .await;
    assert_eq!(
        direct_status(&h, &remaining).await,
        StatusCode::UNAUTHORIZED
    );
    for asset in [&lower.url, &lower_segment, &default_rx.url, &airplay.url] {
        assert_eq!(
            reqwest::get(asset).await.unwrap().status(),
            StatusCode::UNAUTHORIZED
        );
    }
    for link_id in [capped.id, lower.id] {
        assert!(!scratch.join(link_id.to_string()).exists());
    }
    h.worker.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn profile_changes_during_cast_startup_cannot_publish_an_old_link() {
    let media = tempfile::tempdir().unwrap();
    make_clip(&media.path().join("Rainfall (2022).mp4"));
    let worker = Harness::start(media.path(), None).await;
    worker.scan().await;
    let item = wait_filed(&worker, "Rainfall").await;
    set_account_limit(&worker, Some(128_000)).await;
    let next = worker
        .post("/api/v1/me/profiles", json!({"name":"Viewer"}))
        .await;
    let state = &worker.worker.state;
    let pool = state.db.pool();
    let mut switch = pool.begin().await.unwrap();
    let blocker: i32 = sqlx::query_scalar("SELECT pg_backend_pid() FROM sessions FOR UPDATE")
        .fetch_one(&mut *switch)
        .await
        .unwrap();
    let create = worker
        .http
        .post(format!("{}/api/v1/cast/links", worker.base))
        .bearer_auth(&worker.token)
        .json(&json!({"item_id":item,"receiver":"chromecast"}))
        .send();
    let finish_switch = async {
        tokio::time::timeout(Duration::from_secs(20), async {
            while !sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS (SELECT 1 FROM pg_stat_activity WHERE $1 = ANY(pg_blocking_pids(pid)))",
            ).bind(blocker).fetch_one(pool).await.unwrap() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        }).await.expect("waiting for the cast to reach the locked session");
        assert_eq!(state.transcoder.active_sessions().await.len(), 1);
        sqlx::query("UPDATE sessions SET active_profile_id = $1::text::uuid")
            .bind(next["id"].as_str().unwrap())
            .execute(&mut *switch)
            .await
            .unwrap();
        switch.commit().await.unwrap();
    };
    let (response, ()) = tokio::join!(create, finish_switch);
    assert_eq!(response.unwrap().status(), StatusCode::UNAUTHORIZED);
    assert!(state.transcoder.active_sessions().await.is_empty());
    assert_eq!(std::fs::read_dir(&state.transcode_dir).unwrap().count(), 0);
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM cast_links")
            .fetch_one(pool)
            .await
            .unwrap(),
        0
    );
    worker.worker.shutdown().await;
}
