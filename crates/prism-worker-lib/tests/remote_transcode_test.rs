mod common;

use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Body;
use axum::http::{HeaderMap, Uri};
use axum::response::Response;
use axum::routing::get;
use common::Harness;
use prism_core::{CipherSuite, DetectedKind, RelPath};
use prism_crypto::{PrismCryptFileKey, PRISM_CRYPT_DEFAULT_CHUNK_SIZE};
use prism_db::repos::{catalog, storage};
use prism_storage::{EncryptedS3Driver, StorageDriver};
use prism_worker_lib::state::ResolvedDriver;
use serde_json::{json, Value};
use uuid::Uuid;

#[derive(Default, Clone)]
struct Reads(Arc<Mutex<Vec<(u64, u64)>>>);

impl Reads {
    fn bytes(&self) -> u64 {
        self.0.lock().unwrap().iter().map(|entry| entry.1).sum()
    }

    async fn proxy(&self, endpoint: String) -> (String, tokio::task::JoinHandle<()>) {
        let reads = self.clone();
        let client = reqwest::Client::new();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let app = axum::Router::new().fallback(get(move |headers: HeaderMap, uri: Uri| {
            let client = client.clone();
            let reads = reads.clone();
            let url = format!("{endpoint}{uri}");
            async move {
                let start = headers["range"]
                    .to_str()
                    .unwrap()
                    .strip_prefix("bytes=")
                    .unwrap()
                    .split_once('-')
                    .unwrap()
                    .0
                    .parse::<u64>()
                    .unwrap();
                let response = client.get(url).headers(headers).send().await.unwrap();
                let mut builder = Response::builder().status(response.status());
                *builder.headers_mut().unwrap() = response.headers().clone();
                let body = response.bytes().await.unwrap();
                reads.0.lock().unwrap().push((start, body.len() as u64));
                tokio::time::sleep(Duration::from_millis(15)).await;
                builder.body(Body::from(body)).unwrap()
            }
        }));
        let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (format!("http://{address}"), task)
    }
}

async fn seed(harness: &Harness, source: &Value, bytes: &[u8]) -> Uuid {
    let state = &harness.worker.state;
    let pool = state.db.pool();
    let source = storage::get_source(pool, serde_json::from_value(source["id"].clone()).unwrap())
        .await
        .unwrap()
        .unwrap();
    sqlx::query("INSERT INTO library_sources (library_id, source_id) VALUES ($1, $2)")
        .bind(harness.library.id)
        .bind(source.id)
        .execute(pool)
        .await
        .unwrap();
    let ResolvedDriver::S3(driver) = state.resolve_source_driver(&source).await.unwrap() else {
        panic!("S3 source required")
    };
    let name = "film.mkv";
    let path = RelPath::parse(name).unwrap();
    let key = PrismCryptFileKey::generate(PRISM_CRYPT_DEFAULT_CHUNK_SIZE).unwrap();
    let meta = if source.encrypt_s3 {
        EncryptedS3Driver::new(driver)
            .put_encrypted_bytes(&path, &key, bytes)
            .await
            .unwrap()
    } else {
        driver
            .put_bytes(&path, bytes.to_vec().into())
            .await
            .unwrap()
    };
    let (object, _) = catalog::upsert_discovered_object(
        pool,
        source.id,
        name,
        name,
        name,
        bytes.len() as i64,
        source.encrypt_s3.then_some(meta.size_bytes as i64),
        meta.etag_or_mtime.as_deref(),
        DetectedKind::Video,
    )
    .await
    .unwrap();
    if source.encrypt_s3 {
        catalog::insert_file_encryption_key(
            pool,
            object.id,
            CipherSuite::Aes256GcmV1,
            key.chunk_size as i32,
            &key.salt,
            &state.kek.wrap(&key.key).unwrap(),
        )
        .await
        .unwrap();
    }
    let (item, file) = catalog::ensure_pending_item_for_object(pool, harness.library.id, &object)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE media_files SET container = 'matroska', video_codec = 'h264' WHERE id = $1",
    )
    .bind(file)
    .execute(pool)
    .await
    .unwrap();
    item
}

async fn open(harness: &Harness, item: Uuid, container: &str, seek: u64) -> Value {
    harness
        .post(
            "/api/v1/playback/session",
            json!({
                "item_id": item, "start_position_ms": seek,
                "capabilities": {"containers": [container], "audio_codecs": ["aac"],
                    "video_codecs": ["h264"], "supports_s3_direct_decrypt": true}
            }),
        )
        .await
}

fn first_frame(path: &std::path::Path, seconds: u64) -> Vec<u8> {
    let decoded = Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-xerror", "-ss"])
        .arg(seconds.to_string())
        .arg("-i")
        .arg(path)
        .args(["-frames:v", "1", "-f", "rawvideo", "-"])
        .output()
        .unwrap();
    assert!(
        decoded.status.success(),
        "{}",
        String::from_utf8_lossy(&decoded.stderr)
    );
    assert_eq!(decoded.stdout.len(), 480 * 270 * 3 / 2);
    decoded.stdout
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn raw_and_encrypted_hls_seek_without_staging_or_downloading_the_movie() {
    let Ok(endpoint) = std::env::var("PRISM_TEST_MINIO_ENDPOINT") else {
        eprintln!("PRISM_TEST_MINIO_ENDPOINT unset: skipping remote transcode test");
        return;
    };
    let media = tempfile::tempdir().unwrap();
    let fixtures = tempfile::tempdir().unwrap();
    let movie = fixtures.path().join("source.mkv");
    assert!(Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-nostdin",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=480x270:rate=12:duration=96",
            "-c:v",
            "libx264",
            "-threads",
            "2",
            "-preset",
            "ultrafast",
            "-qp",
            "0",
            "-g",
            "12"
        ])
        .arg(&movie)
        .status()
        .unwrap()
        .success());
    let bytes = std::fs::read(&movie).unwrap();
    let size = bytes.len() as u64;
    let harness = Harness::start(media.path(), None).await;
    let encrypted =
        common::unattached_minio_source(&harness, &endpoint, "prism-range", "private").await;
    let connection = &encrypted["storage_connection_id"];
    let raw = harness.post("/api/v1/admin/sources", json!({
        "name": "Raw S3", "driver_kind": "s3", "storage_connection_id": connection,
        "encrypt_s3": false, "root_path_or_prefix": "raw", "access_mode": "read_write", "watch_enabled": false
    })).await;
    let raw_id = seed(&harness, &raw, &bytes).await;
    let encrypted_id = seed(&harness, &encrypted, &bytes).await;
    let reads = Reads::default();
    let (proxy, task) = reads.proxy(endpoint.clone()).await;
    sqlx::query("UPDATE storage_connections SET endpoint_url = $1, presign_public_endpoint_url = $2 WHERE id = $3")
        .bind(proxy).bind(&endpoint).bind(serde_json::from_value::<Uuid>(connection.clone()).unwrap())
        .execute(harness.worker.state.db.pool()).await.unwrap();
    let scratch = &harness.worker.state.transcode_dir;
    for (label, item) in [("raw", raw_id), ("encrypted", encrypted_id)] {
        reads.0.lock().unwrap().clear();
        let direct = open(&harness, item, "mkv", 0).await;
        assert_eq!(direct["delivery"], "s3_direct");
        let direct_url = direct["stream_url"].as_str().unwrap();
        assert!(direct_url.starts_with(&endpoint));
        let chunk = harness
            .http
            .get(direct_url)
            .header("Range", "bytes=0-255")
            .send()
            .await
            .unwrap();
        assert_eq!(chunk.status(), 206);
        let chunk = chunk.bytes().await.unwrap();
        assert_eq!(chunk.len(), 256);
        if item == encrypted_id {
            assert_eq!(&chunk[..8], b"PRSMENC1");
        } else {
            assert_eq!(&chunk[..], &bytes[..256]);
        }
        assert_eq!(reads.bytes(), 0);
        for (seconds, cast) in [(0, false), (90, false), (0, true)] {
            reads.0.lock().unwrap().clear();
            let (id, url, stop) = if cast {
                let link = harness
                    .post(
                        "/api/v1/cast/links",
                        json!({"item_id": item, "receiver": "chromecast"}),
                    )
                    .await;
                let id = link["id"].as_str().unwrap().to_owned();
                (
                    id.clone(),
                    link["url"].as_str().unwrap().to_owned(),
                    format!("/api/v1/cast/links/{id}"),
                )
            } else {
                let session = open(&harness, item, "mp4", seconds * 1000).await;
                assert_eq!(session["delivery"], "worker_hls");
                let id = session["session_id"].as_str().unwrap().to_owned();
                (
                    id.clone(),
                    format!(
                        "{}{}",
                        harness.base,
                        session["stream_url"].as_str().unwrap()
                    ),
                    format!("/api/v1/transcode/{id}"),
                )
            };
            let url = reqwest::Url::parse(&url).unwrap();
            let playlist = harness
                .http
                .get(url.clone())
                .bearer_auth(&harness.token)
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .text()
                .await
                .unwrap();
            assert!(playlist.contains("#EXTINF:"));
            let fetched = reads.bytes();
            eprintln!("{label}, seek={seconds}, cast={cast}: {fetched}/{size} bytes through first playlist");
            assert!(fetched > 0 && fetched < size / 2);
            assert!(std::fs::read_dir(scratch).unwrap().all(|entry| entry
                .unwrap()
                .file_type()
                .unwrap()
                .is_dir()));
            let directory = scratch.join(id);
            let segment = playlist
                .lines()
                .find(|name| name.ends_with(".m4s"))
                .unwrap();
            let mut first = Vec::new();
            for asset in ["init.mp4", segment] {
                let data = harness
                    .http
                    .get(url.join(asset).unwrap())
                    .bearer_auth(&harness.token)
                    .send()
                    .await
                    .unwrap()
                    .error_for_status()
                    .unwrap()
                    .bytes()
                    .await
                    .unwrap();
                first.extend_from_slice(&data);
            }
            let output = fixtures.path().join("first.mp4");
            std::fs::write(&output, first).unwrap();
            harness
                .http
                .delete(format!("{}{stop}", harness.base))
                .bearer_auth(&harness.token)
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap();
            assert!(!directory.exists());
            let after_stop = reads.bytes();
            assert!(
                first_frame(&output, 0) == first_frame(&movie, seconds),
                "wrong first frame at {seconds}"
            );
            let settled = reads.bytes();
            assert!(settled <= after_stop + 1024 * 1024);
            tokio::time::sleep(Duration::from_millis(100)).await;
            assert_eq!(
                reads.bytes(),
                settled,
                "upstream continued reading after stop"
            );
            let requests = reads.0.lock().unwrap();
            assert!(requests.iter().all(|entry| entry.1 <= 1024 * 1024));
            if item == encrypted_id {
                assert_eq!(
                    requests.iter().filter(|entry| **entry == (0, 64)).count(),
                    1
                );
            }
            if seconds > 0 {
                assert!(requests.iter().any(|entry| entry.0 > size * 3 / 4));
            }
        }
    }
    task.abort();
    let _ = task.await;
    harness.worker.shutdown().await;
}
