//! Offline downloads of files that aren't encrypted in storage: the worker seals them on the way out.

mod common;

use std::sync::atomic::Ordering;

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use common::Harness;
use prism_core::RelPath;
use prism_crypto::prismcrypt::{decrypt_all, PRISM_CRYPT_DEFAULT_CHUNK_SIZE};
use prism_crypto::PrismCryptFileKey;
use prism_db::repos::storage;
use serde_json::{json, Value};
use uuid::Uuid;

const NAME: &str = "Night Ferry (2001).mp4";

/// Bytes that don't repeat, so a misplaced chunk can't go unnoticed.
fn film(length: usize, seed: u64) -> Vec<u8> {
    let mut state = seed;
    (0..length)
        .map(|_| {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (state >> 56) as u8
        })
        .collect()
}

async fn file_of(h: &Harness, source: Uuid) -> (Uuid, Uuid) {
    sqlx::query_as(
        "SELECT mf.item_id, mf.id FROM media_files mf JOIN source_objects so ON so.id = mf.source_object_id
         WHERE so.filename = $1 AND so.source_id = $2",
    )
    .bind(NAME)
    .bind(source)
    .fetch_one(h.worker.state.db.pool())
    .await
    .unwrap()
}

async fn request(h: &Harness, (item, file): (Uuid, Uuid)) -> reqwest::Response {
    h.http
        .post(format!("{}/api/v1/offline/devices/phone/download", h.base))
        .bearer_auth(&h.token)
        .json(&json!({"item_id": item, "media_file_id": file}))
        .send()
        .await
        .unwrap()
}

async fn granted(h: &Harness, file: (Uuid, Uuid)) -> Value {
    let response = request(h, file).await;
    assert_eq!(response.status(), 200, "{:?}", response.text().await);
    response.json().await.unwrap()
}

async fn fetch(h: &Harness, link: &Value, range: Option<&str>) -> (u16, Vec<u8>) {
    // The link stands alone, like a signed one: the device's downloader sends no account token.
    let mut request = h.http.get(link["stream_url"].as_str().unwrap());
    if let Some(range) = range {
        request = request.header("Range", range);
    }
    let response = request.send().await.unwrap();
    let status = response.status().as_u16();
    (status, response.bytes().await.unwrap().to_vec())
}

fn open(link: &Value, sealed: &[u8]) -> Vec<u8> {
    let part = |name: &str| -> [u8; 32] {
        let text = link["decryption"][name].as_str().unwrap();
        BASE64.decode(text).unwrap().try_into().unwrap()
    };
    let (key, salt) = (part("file_key_b64"), part("file_salt_b64"));
    let key = PrismCryptFileKey::from_parts(key, salt, PRISM_CRYPT_DEFAULT_CHUNK_SIZE).unwrap();
    decrypt_all(&key, sealed).unwrap()
}

/// Downloads in one go, in two parts and again later. Every way gives the same original.
async fn downloads(h: &Harness, file: (Uuid, Uuid), original: &[u8]) -> Value {
    let link = granted(h, file).await;
    assert_eq!(link["delivery"], "worker_stream");
    assert_eq!(link["decryption"]["plaintext_size_bytes"], original.len());
    let (status, sealed) = fetch(h, &link, None).await;
    assert_eq!(status, 200);
    assert_eq!(link["decryption"]["ciphertext_size_bytes"], sealed.len());
    assert!(!sealed.windows(64).any(|part| part == &original[..64]), "sent in the clear");
    assert!(open(&link, &sealed) == original, "a different file came out");

    // An interrupted download goes on where it stopped, with a link of its own.
    let again = granted(h, file).await;
    assert_ne!(again["stream_url"], link["stream_url"]);
    assert_eq!(again["decryption"], link["decryption"]);
    for cut in [10, 64, 100_000, sealed.len() - 5] {
        let (status, rest) = fetch(h, &again, Some(&format!("bytes={cut}-"))).await;
        assert_eq!(status, 206);
        assert!(rest == sealed[cut..], "a download continued at {cut} differs");
    }
    let (status, middle) = fetch(h, &again, Some("bytes=65000-66000")).await;
    assert_eq!((status, middle.as_slice()), (206, &sealed[65_000..=66_000]));
    link
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn ordinary_files_download_sealed_and_continue_after_an_interruption() {
    let media = tempfile::tempdir().unwrap();
    let path = media.path().join("Movies").join(NAME);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let chunk = PRISM_CRYPT_DEFAULT_CHUNK_SIZE as usize;
    let original = film(chunk * 40 + 1234, 7);
    std::fs::write(&path, &original).unwrap();
    let h = Harness::start(media.path(), None).await;
    h.worker.state.jobs_paused.store(true, Ordering::Relaxed);
    h.scan().await;
    h.put(
        "/api/v1/offline/devices/phone",
        json!({"device_name": "Phone", "platform": "android"}),
    )
    .await;
    let file = file_of(&h, h.source.id).await;
    let link = downloads(&h, file, &original).await;

    let mut wrong = link.clone();
    wrong["stream_url"] = json!(format!("{}x", link["stream_url"].as_str().unwrap()));
    assert_eq!(fetch(&h, &wrong, None).await.0, 401);

    // Another version of the file never shares a key with this one.
    let replaced = film(original.len(), 8);
    std::fs::write(&path, &replaced).unwrap();
    std::fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(5))
        .unwrap();
    let newer = granted(&h, file).await;
    assert_ne!(newer["decryption"]["file_key_b64"], link["decryption"]["file_key_b64"]);
    let (_, sealed) = fetch(&h, &newer, None).await;
    assert!(open(&newer, &sealed) == replaced);
    std::fs::write(&path, &original[..5000]).unwrap();
    let changed = request(&h, file).await;
    assert_eq!(changed.status(), 409);

    // Whole chunks only: the last one is full.
    std::fs::write(&path, &original[..chunk * 16]).unwrap();
    h.scan().await;
    downloads(&h, file, &original[..chunk * 16]).await;
    h.worker.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn plain_s3_files_download_sealed() {
    let Ok(endpoint) = std::env::var("PRISM_TEST_MINIO_ENDPOINT") else {
        eprintln!("PRISM_TEST_MINIO_ENDPOINT unset: skipping");
        return;
    };
    let media = tempfile::tempdir().unwrap();
    let h = Harness::start(media.path(), None).await;
    let state = &h.worker.state;
    state.jobs_paused.store(true, Ordering::Relaxed);
    let bucket = common::unattached_minio_source(&h, &endpoint, "prism-sealed", "private").await;
    let source = h
        .post(
            "/api/v1/admin/sources",
            json!({
                "name": "Raw S3", "driver_kind": "s3", "encrypt_s3": false,
                "storage_connection_id": bucket["storage_connection_id"],
                "root_path_or_prefix": "raw", "access_mode": "read_write", "watch_enabled": false
            }),
        )
        .await;
    let id: Uuid = serde_json::from_value(source["id"].clone()).unwrap();
    sqlx::query("INSERT INTO library_sources (library_id, source_id) VALUES ($1, $2)")
        .bind(h.library.id)
        .bind(id)
        .execute(state.db.pool())
        .await
        .unwrap();
    let original = film(3_000_000, 9);
    let row = storage::get_source(state.db.pool(), id).await.unwrap().unwrap();
    let driver = state.resolve_source_driver(&row).await.unwrap();
    driver
        .as_driver()
        .put_bytes(&RelPath::parse(NAME).unwrap(), original.clone().into())
        .await
        .unwrap();
    h.post(&format!("/api/v1/admin/sources/{id}/scan"), json!({}))
        .await;
    h.put(
        "/api/v1/offline/devices/phone",
        json!({"device_name": "Phone", "platform": "android"}),
    )
    .await;
    downloads(&h, file_of(&h, id).await, &original).await;
    h.worker.shutdown().await;
}
