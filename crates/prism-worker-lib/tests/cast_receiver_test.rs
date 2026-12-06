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
use common::Harness;
use prism_crypto::{PrismCryptFileKey, decrypt_all, encrypt_all};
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
            "testsrc=size=160x90:rate=10:duration=1",
        ])
        .args(["-f", "lavfi", "-i", "sine=frequency=440:duration=1"])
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
    link.url.rsplit('/').next().unwrap()
}

async fn direct_status(h: &Harness, link: &CastLinkResponse) -> StatusCode {
    reqwest::get(format!("{}/api/v1/cast/direct/{}", h.base, token_of(link)))
        .await
        .unwrap()
        .status()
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
    let sw = reqwest::get(format!("{}/cast-receiver/sw.js", h.base))
        .await
        .unwrap();
    assert_eq!(sw.status(), StatusCode::OK);
    assert!(
        sw.headers()["content-type"]
            .to_str()
            .unwrap()
            .contains("javascript")
    );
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
async fn encrypted_s3_direct_delivery() {
    let Ok(minio) = std::env::var("PRISM_TEST_MINIO_ENDPOINT") else {
        eprintln!("PRISM_TEST_MINIO_ENDPOINT unset: skipping the encrypted S3 cast receiver test");
        return;
    };
    let access =
        std::env::var("PRISM_TEST_MINIO_ACCESS_KEY").unwrap_or_else(|_| "minioadmin".into());
    let secret =
        std::env::var("PRISM_TEST_MINIO_SECRET_KEY").unwrap_or_else(|_| "minioadmin".into());
    let media = tempfile::tempdir().unwrap();
    let h = Harness::start(media.path(), None).await;

    let bucket = format!("prism-cast-{}", prism_core::new_id());
    prism_storage::S3Driver::new(prism_storage::S3Config {
        endpoint_url: Some(minio.clone()),
        presign_public_endpoint_url: None,
        region: "us-east-1".into(),
        bucket: bucket.clone(),
        root_prefix: prism_core::RelPath::root(),
        path_style: true,
        credentials: prism_storage::S3Credentials {
            access_key_id: access.clone(),
            secret_access_key: secret.clone(),
        },
    })
    .ensure_bucket()
    .await
    .unwrap();
    let conn = h
        .post(
            "/api/v1/admin/storage-connections",
            json!({
                "name": "MinIO", "endpoint_url": minio, "region": "us-east-1", "bucket": bucket,
                "access_key_id": access, "secret_access_key": secret, "path_style": true,
                "presign_public_endpoint_url": null
            }),
        )
        .await;
    let src = h
        .post("/api/v1/admin/sources", json!({
            "name": "Encrypted movies", "driver_kind": "s3", "storage_connection_id": conn["id"],
            "encrypt_s3": true, "s3_filename_mode": null, "root_path_or_prefix": "movies",
            "access_mode": "read_write", "watch_enabled": false
        }))
        .await;

    let clip_dir = tempfile::tempdir().unwrap();
    let clip_path = clip_dir.path().join("Nebula Drift (2024).mp4");
    make_clip(&clip_path);
    let clip = std::fs::read(&clip_path).unwrap();
    upload_encrypted(&h, &src["id"], "Nebula Drift (2024).mp4", &clip).await;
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
    assert!(
        custom.url.contains("/api/v1/cast/stream/"),
        "{}",
        custom.url
    );
    let d: CastDirectResponse = reqwest::get(format!(
        "{}/api/v1/cast/direct/{}",
        h.base,
        token_of(&custom)
    ))
    .await
    .unwrap()
    .error_for_status()
    .unwrap()
    .json()
    .await
    .unwrap();
    assert!(d.url.starts_with(&minio), "{}", d.url);
    assert!(d.expires_at <= custom.expires_at + chrono::Duration::seconds(1));
    let dec = d.decryption.expect("encrypted file carries its key");
    let ciphertext = reqwest::get(&d.url).await.unwrap().bytes().await.unwrap();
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
    h.worker.shutdown().await;
}

/// Uploads `bytes` encrypted into a MinIO-backed source of the harness library.
async fn upload_encrypted(h: &Harness, src_id: &Value, name: &str, bytes: &[u8]) {
    let up = h
        .post(
            "/api/v1/uploads",
            json!({
                "target_library_id": h.library.id, "target_source_id": src_id,
                "relative_path": name, "plaintext_size_bytes": bytes.len(),
                "chunk_size_bytes": null, "conflict_policy": null, "pre_identified": null
            }),
        )
        .await;
    let enc = &up["encryption"];
    let fk = PrismCryptFileKey::from_parts(
        STANDARD
            .decode(enc["file_key_b64"].as_str().unwrap())
            .unwrap()
            .try_into()
            .unwrap(),
        STANDARD
            .decode(enc["file_salt_b64"].as_str().unwrap())
            .unwrap()
            .try_into()
            .unwrap(),
        enc["chunk_size_bytes"].as_u64().unwrap() as u32,
    )
    .unwrap();
    let upload_id = up["upload_id"].as_str().unwrap();
    let presign: Value = h
        .get(&format!("/api/v1/uploads/{upload_id}/parts/1/presign"))
        .await;
    let put = reqwest::Client::new()
        .put(presign["url"].as_str().unwrap())
        .body(encrypt_all(&fk, bytes).unwrap())
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let etag = put.headers()["etag"]
        .to_str()
        .unwrap()
        .trim_matches('"')
        .to_string();
    h.post(
        &format!("/api/v1/uploads/{upload_id}/complete"),
        json!({"parts": [{"part_number": 1, "etag": etag}], "expected_blake3": null}),
    )
    .await;
}
