//! Whole-file reads from slow storage. A reader gives up after ten silent seconds, so the reply must
//! start before the file has been read, and one download must not hold the file in memory.

mod common;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use bytes::Bytes;
use common::Harness;
use prism_core::{CipherSuite, DetectedKind, RelPath};
use prism_crypto::{encrypt_all, PrismCryptFileKey, PRISM_CRYPT_DEFAULT_CHUNK_SIZE};
use prism_db::repos::{catalog, storage};
use prism_storage::StorageDriver;
use prism_worker_lib::state::ResolvedDriver;
use serde_json::{json, Value};
use tokio::sync::watch;
use uuid::Uuid;

const MIB: usize = 1024 * 1024;
/// How long the readers in the apps wait in silence.
const SILENCE: Duration = Duration::from_secs(10);
/// One test measures this process's memory, so they take turns.
static TURN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn noise(size: usize) -> Vec<u8> {
    let mut hash = blake3::Hasher::new();
    hash.update(b"slow book");
    let mut bytes = vec![0; size];
    hash.finalize_xof().fill(&mut bytes);
    bytes
}

/// One S3 object that is delivered only up to `ready`, like a disk that is still working.
#[derive(Clone)]
struct SlowObject {
    bytes: Bytes,
    ready: Arc<watch::Sender<usize>>,
    /// Requests still being answered, and requests ever made.
    open: Arc<AtomicUsize>,
    made: Arc<AtomicUsize>,
}

struct Answering(Arc<AtomicUsize>);

impl Drop for Answering {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

impl SlowObject {
    async fn serve(bytes: Vec<u8>, ready: usize) -> (Self, String) {
        let object = Self {
            bytes: bytes.into(),
            ready: Arc::new(watch::channel(ready).0),
            open: Default::default(),
            made: Default::default(),
        };
        let served = object.clone();
        let app = axum::Router::new().fallback(get(move |headers: HeaderMap| {
            let object = served.clone();
            async move { object.answer(&headers) }
        }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (object, endpoint)
    }

    fn answer(&self, headers: &HeaderMap) -> Response {
        let Some((start, last)) = headers
            .get(header::RANGE)
            .and_then(|value| value.to_str().ok()?.strip_prefix("bytes=")?.split_once('-'))
        else {
            return StatusCode::NOT_FOUND.into_response();
        };
        let (start, end) = (
            start.parse::<usize>().unwrap(),
            (last.parse::<usize>().unwrap() + 1).min(self.bytes.len()),
        );
        self.made.fetch_add(1, Ordering::SeqCst);
        self.open.fetch_add(1, Ordering::SeqCst);
        let answering = Answering(self.open.clone());
        let state = (self.bytes.clone(), self.ready.subscribe(), start, answering);
        let body =
            futures::stream::unfold(state, move |(bytes, mut ready, at, answering)| async move {
                if at == end {
                    return None;
                }
                let until = *ready.wait_for(|ready| *ready > at).await.ok()?;
                let next = (at + 64 * 1024).min(end).min(until);
                let piece = Ok::<_, std::io::Error>(bytes.slice(at..next));
                Some((piece, (bytes, ready, next, answering)))
            });
        (
            StatusCode::PARTIAL_CONTENT,
            [
                (
                    header::CONTENT_RANGE,
                    format!("bytes {start}-{}/{}", end - 1, self.bytes.len()),
                ),
                (header::CONTENT_LENGTH, (end - start).to_string()),
            ],
            Body::from_stream(body),
        )
            .into_response()
    }
}

/// Files `name` in the harness library and returns its media file.
async fn file_book(
    h: &Harness,
    source: &Value,
    name: &str,
    size: usize,
    encrypted: Option<(&PrismCryptFileKey, usize)>,
) -> Uuid {
    let state = &h.worker.state;
    let pool = state.db.pool();
    let source_id: Uuid = serde_json::from_value(source["id"].clone()).unwrap();
    let source = storage::get_source(pool, source_id).await.unwrap().unwrap();
    sqlx::query("INSERT INTO library_sources (library_id, source_id) VALUES ($1, $2) ON CONFLICT DO NOTHING")
        .bind(h.library.id)
        .bind(source.id)
        .execute(pool)
        .await
        .unwrap();
    let etag = match state.resolve_source_driver(&source).await.unwrap() {
        ResolvedDriver::Local(driver) => {
            let meta = driver.stat(&RelPath::parse(name).unwrap()).await.unwrap();
            meta.etag_or_mtime
        }
        ResolvedDriver::S3(_) => Some("slow".into()),
    };
    let (object, _) = catalog::upsert_discovered_object(
        pool,
        source.id,
        name,
        name,
        name,
        size as i64,
        encrypted.map(|(_, size)| size as i64),
        etag.as_deref(),
        DetectedKind::Ebook,
    )
    .await
    .unwrap();
    if let Some((key, _)) = encrypted {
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
    let (_, file, _) = catalog::ensure_pending_item_for_object(pool, h.library.id, &object)
        .await
        .unwrap();
    file
}

async fn s3_source(h: &Harness, endpoint: &str, encrypted: bool) -> Value {
    let connection = h
        .post(
            "/api/v1/admin/storage-connections",
            json!({"name": "Slow", "endpoint_url": endpoint, "region": "us-east-1",
                   "bucket": format!("slow-{encrypted}"), "access_key_id": "a", "secret_access_key": "s",
                   "path_style": true, "presign_public_endpoint_url": null}),
        )
        .await;
    h.post(
        "/api/v1/admin/sources",
        json!({"name": "Slow", "driver_kind": "s3", "storage_connection_id": connection["id"],
               "encrypt_s3": encrypted, "s3_filename_mode": null, "root_path_or_prefix": "books",
               "access_mode": "read_write", "watch_enabled": false}),
    )
    .await
}

fn read(h: &Harness, file: Uuid) -> reqwest::RequestBuilder {
    h.http
        .get(format!("{}/api/v1/stream/{file}", h.base))
        .bearer_auth(&h.token)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_slow_book_starts_before_storage_has_read_it() {
    let _turn = TURN.lock().await;
    let media = tempfile::tempdir().unwrap();
    let h = Harness::start(media.path(), None).await;
    let book = noise(6 * MIB + 321);
    for encrypted in [false, true] {
        let key = PrismCryptFileKey::generate(PRISM_CRYPT_DEFAULT_CHUNK_SIZE).unwrap();
        let stored = if encrypted {
            encrypt_all(&key, &book).unwrap()
        } else {
            book.clone()
        };
        let stored_size = stored.len();
        let (object, endpoint) = SlowObject::serve(stored, 3 * MIB).await;
        let source = s3_source(&h, &endpoint, encrypted).await;
        let file = file_book(
            &h,
            &source,
            "Slow Book.epub",
            book.len(),
            encrypted.then_some((&key, stored_size)),
        )
        .await;

        let started = tokio::time::timeout(SILENCE, read(&h, file).send()).await;
        let mut reply = started
            .unwrap_or_else(|_| panic!("no reply in ten seconds (encrypted: {encrypted})"))
            .unwrap();
        assert_eq!(reply.status(), 200);
        assert_eq!(reply.headers()["content-type"], "application/epub+zip");
        assert_eq!(reply.headers()["accept-ranges"], "bytes");
        assert_eq!(reply.content_length(), Some(book.len() as u64));
        let mut got = Vec::new();
        while got.len() < 2 * MIB {
            let chunk = tokio::time::timeout(SILENCE, reply.chunk()).await;
            got.extend(
                chunk
                    .expect("silent while storage had more")
                    .unwrap()
                    .unwrap(),
            );
        }
        assert!(got.len() < 3 * MIB, "storage has only delivered 3 MiB");
        // Stay silent past the SDK's five-second default while the reader keeps
        // pulling. A seven-second pause is still inside the app's ten-second budget.
        let resume = async {
            tokio::time::sleep(Duration::from_secs(7)).await;
            object.ready.send_replace(usize::MAX);
        };
        let finish = async {
            while let Some(chunk) = tokio::time::timeout(SILENCE, reply.chunk())
                .await
                .expect("reader gave up waiting for storage")
                .expect("worker cut the download short")
            {
                got.extend(chunk);
            }
        };
        tokio::join!(resume, finish);
        assert!(got == book, "the book changed on its way");

        // Ranges answer as before, across the pieces the worker reads.
        let (from, to) = (MIB - 5, 4 * MIB + 7);
        let part = read(&h, file)
            .header("Range", format!("bytes={from}-{}", to - 1))
            .send()
            .await
            .unwrap();
        assert_eq!(part.status(), 206);
        assert_eq!(
            part.headers()["content-range"],
            format!("bytes {from}-{}/{}", to - 1, book.len()).as_str()
        );
        assert_eq!(part.content_length(), Some((to - from) as u64));
        assert!(part.bytes().await.unwrap() == book[from..to]);

        // Leaving stops the read from storage, also in the middle of one.
        object.ready.send_replace(3 * MIB);
        let mut reply = tokio::time::timeout(SILENCE, read(&h, file).send())
            .await
            .unwrap()
            .unwrap();
        let mut size = 0;
        while size < 2 * MIB {
            size += reply.chunk().await.unwrap().unwrap().len();
        }
        let busy = async |wanted: bool| {
            let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
            while (object.open.load(Ordering::SeqCst) > 0) != wanted {
                assert!(
                    tokio::time::Instant::now() < deadline,
                    "storage busy: {}",
                    !wanted
                );
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        busy(true).await;
        drop(reply);
        busy(false).await;
        let made = object.made.load(Ordering::SeqCst);
        object.ready.send_replace(usize::MAX);
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(object.made.load(Ordering::SeqCst), made);

        // An object that can't be read is still an error reply, not a download that breaks off.
        if encrypted {
            sqlx::query("UPDATE file_encryption_keys SET file_salt = $1")
                .bind(vec![7u8; 32])
                .execute(h.worker.state.db.pool())
                .await
                .unwrap();
            let refused = read(&h, file).send().await.unwrap();
            assert!(refused.status().is_server_error(), "{}", refused.status());
        }
    }
    h.worker.shutdown().await;
}

/// Resident memory of this process, which the worker runs in.
fn memory() -> usize {
    let pid = std::process::id().to_string();
    let out = std::process::Command::new("ps")
        .args(["-o", "rss=", "-p", &pid])
        .output()
        .unwrap();
    let kib: usize = String::from_utf8(out.stdout)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    kib * 1024
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn downloads_do_not_hold_the_file_in_memory() {
    let _turn = TURN.lock().await;
    let media = tempfile::tempdir().unwrap();
    let h = Harness::start(media.path(), None).await;
    let size = 50 * MIB;
    let digest = {
        let book = noise(size);
        std::fs::write(media.path().join("Big Book.epub"), &book).unwrap();
        blake3::hash(&book)
    };
    let source = serde_json::to_value(&h.source).unwrap();
    let file = file_book(&h, &source, "Big Book.epub", size, None).await;

    let before = memory();
    let mut readers = Vec::new();
    for _ in 0..6 {
        let mut reply = read(&h, file).send().await.unwrap();
        assert_eq!(reply.content_length(), Some(size as u64));
        let first = reply.chunk().await.unwrap().unwrap();
        readers.push((reply, first));
    }
    let grown = memory().saturating_sub(before);
    println!(
        "six open downloads of 50 MiB grew memory by {} KiB",
        grown / 1024
    );
    assert!(grown < size, "grew by {} MiB", grown / MIB);

    let (mut reply, first) = readers.pop().unwrap();
    drop(readers);
    let mut hash = blake3::Hasher::new();
    hash.update(&first);
    while let Some(chunk) = reply.chunk().await.unwrap() {
        hash.update(&chunk);
    }
    assert_eq!(hash.finalize(), digest);

    // A file that is gone is a clear error, as before.
    std::fs::remove_file(media.path().join("Big Book.epub")).unwrap();
    assert_eq!(read(&h, file).send().await.unwrap().status(), 404);
    h.worker.shutdown().await;
}
