mod common;

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use common::Harness;
use prism_core::RelPath;
use prism_crypto::{encrypt_all, PrismCryptFileKey};
use prism_db::repos::{catalog, storage};
use prism_protocol::{PresignUploadPartResponse, S3DecryptionParamsDto, UploadSessionResponse};
use prism_worker_lib::analysis;
use reqwest::{Response, StatusCode};
use serde_json::{json, Value};
use uuid::Uuid;

const PART_SIZE: usize = 5 * 1024 * 1024;

async fn begin(worker: &Harness, source: Uuid, size: usize) -> UploadSessionResponse {
    let session = worker
        .post(
            "/api/v1/uploads",
            json!({"target_library_id": worker.library.id, "target_source_id": source,
                   "relative_path": "multipart.mp4", "plaintext_size_bytes": size}),
        )
        .await;
    serde_json::from_value(session).unwrap()
}

async fn direct_part(worker: &Harness, upload: Uuid, number: u32, data: &[u8]) -> Value {
    let signed: PresignUploadPartResponse = worker
        .get(&format!("/api/v1/uploads/{upload}/parts/{number}/presign"))
        .await;
    let response = worker
        .http
        .put(signed.url)
        .body(data.to_vec())
        .send()
        .await
        .and_then(Response::error_for_status)
        .map_err(reqwest::Error::without_url)
        .unwrap();
    json!({"part_number": number, "etag": response.headers()["etag"].to_str().unwrap()})
}

async fn finish(worker: &Harness, upload: Uuid, parts: Value) -> Response {
    worker
        .http
        .post(format!("{}/api/v1/uploads/{upload}/complete", worker.base))
        .bearer_auth(&worker.token)
        .json(&json!({"parts": parts}))
        .send()
        .await
        .unwrap()
}

fn encrypt(encryption: &S3DecryptionParamsDto, original: &[u8]) -> Vec<u8> {
    let key = PrismCryptFileKey::from_parts(
        STANDARD
            .decode(&encryption.file_key_b64)
            .unwrap()
            .try_into()
            .unwrap(),
        STANDARD
            .decode(&encryption.file_salt_b64)
            .unwrap()
            .try_into()
            .unwrap(),
        encryption.chunk_size_bytes,
    )
    .unwrap();
    encrypt_all(&key, original).unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn encrypted_direct_upload_requires_exact_parts_and_can_retry_after_restart() {
    let Ok(endpoint) = std::env::var("PRISM_TEST_MINIO_ENDPOINT") else {
        return;
    };
    let folder = tempfile::tempdir().unwrap();
    let mut worker = Harness::start(folder.path(), None).await;
    let source =
        common::encrypted_minio_source(&worker, &endpoint, "prism-direct-parts", "files").await;
    let source: Uuid = serde_json::from_value(source["id"].clone()).unwrap();
    let original = vec![71; PART_SIZE + 512];
    let session = begin(&worker, source, original.len()).await;
    let upload = session.upload_id;
    let ciphertext = encrypt(session.encryption.as_ref().unwrap(), &original);
    let (prefix, tail) = ciphertext.split_at(PART_SIZE);
    let first = direct_part(&worker, upload, 1, prefix).await;
    let partial = finish(&worker, upload, json!([first])).await;
    assert_eq!(
        partial.status(),
        StatusCode::CONFLICT,
        "partial upload: {}",
        partial.text().await.unwrap()
    );
    let config = (*worker.worker.state.config).clone();
    worker.worker.shutdown().await;
    worker.worker = prism_worker_lib::PrismWorkerHandle::start(config, None)
        .await
        .unwrap();
    worker.base = format!("http://{}", worker.worker.local_addr);
    let state = &worker.worker.state;
    state
        .jobs_paused
        .store(true, std::sync::atomic::Ordering::Relaxed);
    let oversized = direct_part(&worker, upload, 2, &[tail, b"extra"].concat()).await;
    assert_eq!(
        finish(&worker, upload, json!([first, oversized]))
            .await
            .status(),
        StatusCode::CONFLICT
    );
    let second = direct_part(&worker, upload, 2, tail).await;
    let mixed = worker
        .http
        .patch(format!("{}/api/v1/uploads/{upload}", worker.base))
        .bearer_auth(&worker.token)
        .header("Upload-Offset", 0)
        .body(vec![9; PART_SIZE])
        .send()
        .await
        .unwrap();
    assert_eq!(mixed.status(), StatusCode::CONFLICT);
    for invalid in [
        json!([first]),
        json!([second]),
        json!([first, oversized]),
        json!([first, first]),
        json!([]),
    ] {
        let rejected = finish(&worker, upload, invalid.clone()).await;
        assert_eq!(rejected.status(), StatusCode::CONFLICT, "{invalid}");
    }
    let source_row = storage::get_source(state.db.pool(), source)
        .await
        .unwrap()
        .unwrap();
    let driver = state.resolve_source_driver(&source_row).await.unwrap();
    assert!(driver
        .as_driver()
        .list_prefix(&RelPath::root())
        .await
        .unwrap()
        .is_empty());
    let objects: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM source_objects WHERE source_id = $1")
            .bind(source)
            .fetch_one(state.db.pool())
            .await
            .unwrap();
    assert_eq!(objects, 0);
    let result = finish(&worker, upload, json!([second, first])).await;
    assert_eq!(result.status(), StatusCode::CREATED);
    let result: Value = result.json().await.unwrap();
    let replay = finish(&worker, upload, json!([first, second])).await;
    assert_eq!(replay.status(), StatusCode::CREATED);
    assert_eq!(replay.json::<Value>().await.unwrap(), result);
    assert_eq!(
        finish(&worker, upload, json!([first, oversized]))
            .await
            .status(),
        StatusCode::CONFLICT
    );
    let object = serde_json::from_value(result["source_object_id"].clone()).unwrap();
    let file = catalog::get_media_file_for_source_object(state.db.pool(), object)
        .await
        .unwrap()
        .unwrap();
    let saved = analysis::read_file_range(state, &file, &driver, 0..original.len() as u64)
        .await
        .unwrap();
    assert!(saved.as_ref() == original);
    let session = catalog::get_upload_session(state.db.pool(), upload)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(session.received_bytes, ciphertext.len() as i64);
    worker.worker.shutdown().await;
}

#[derive(Clone, Copy, PartialEq)]
enum Recovery {
    Retry,
    Expire,
    Cancel,
    Replaced,
}

async fn interrupted_publication(recovery: Recovery, encrypted: bool) {
    let Ok(endpoint) = std::env::var("PRISM_TEST_MINIO_ENDPOINT") else {
        eprintln!("PRISM_TEST_MINIO_ENDPOINT unset: skipping publication recovery");
        return;
    };
    let folder = tempfile::tempdir().unwrap();
    let mut worker = Harness::start(folder.path(), None).await;
    let source = common::encrypted_minio_source(&worker, &endpoint, "prism-publish", "files").await;
    let source: Uuid = serde_json::from_value(source["id"].clone()).unwrap();
    let state = &worker.worker.state;
    let pool = state.db.pool();
    state
        .jobs_paused
        .store(true, std::sync::atomic::Ordering::Relaxed);
    sqlx::query("UPDATE sources SET encrypt_s3 = $2, s3_filename_mode = 'object_id' WHERE id = $1")
        .bind(source)
        .bind(encrypted)
        .execute(pool)
        .await
        .unwrap();
    let original = b"a synthetic movie for recovery";
    let session = begin(&worker, source, original.len()).await;
    let upload = session.upload_id;
    let stored = if encrypted {
        encrypt(session.encryption.as_ref().unwrap(), original)
    } else {
        original.to_vec()
    };
    let receipt = direct_part(&worker, upload, 1, &stored).await;
    sqlx::query("ALTER TABLE source_objects ADD CONSTRAINT stop_after_publish CHECK (etag_or_mtime IS NULL)")
        .execute(pool).await.unwrap();
    assert_eq!(
        finish(&worker, upload, json!([receipt])).await.status(),
        StatusCode::INTERNAL_SERVER_ERROR
    );
    sqlx::query("ALTER TABLE source_objects DROP CONSTRAINT stop_after_publish")
        .execute(pool)
        .await
        .unwrap();
    let row = storage::get_source(pool, source).await.unwrap().unwrap();
    let driver = state.resolve_source_driver(&row).await.unwrap();
    let bucket = driver.as_driver();
    let listed = bucket.list_prefix(&RelPath::root()).await.unwrap();
    assert_eq!(listed.len(), 1);
    let path = &listed[0].relative_path;
    assert_eq!(
        bucket
            .read_range(path, 0..stored.len() as u64)
            .await
            .unwrap()
            .as_ref(),
        stored
    );
    if recovery == Recovery::Expire {
        sqlx::query(
            "UPDATE upload_sessions SET expires_at = NOW() - INTERVAL '1 hour' WHERE id = $1",
        )
        .bind(upload)
        .execute(pool)
        .await
        .unwrap();
        let second = begin(&worker, source, original.len()).await;
        assert_eq!(second.relative_path, "multipart (2).mp4");
        let cancelled = worker
            .http
            .delete(format!(
                "{}/api/v1/uploads/{}",
                worker.base, second.upload_id
            ))
            .bearer_auth(&worker.token)
            .send()
            .await
            .unwrap();
        assert_eq!(cancelled.status(), StatusCode::NO_CONTENT);
    }
    worker
        .post(&format!("/api/v1/admin/sources/{source}/scan"), json!({}))
        .await;
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM source_objects WHERE source_id = $1")
        .bind(source)
        .fetch_one(pool)
        .await
        .unwrap();
    assert_eq!(count, 0, "scan claimed the interrupted upload");
    let config = (*state.config).clone();
    worker.worker.shutdown().await;
    worker.worker = prism_worker_lib::PrismWorkerHandle::start(config, None)
        .await
        .unwrap();
    worker.base = format!("http://{}", worker.worker.local_addr);
    let state = &worker.worker.state;
    let pool = state.db.pool();
    if recovery == Recovery::Replaced {
        bucket.delete(path).await.unwrap();
        let other = bucket.begin_upload(path).await.unwrap();
        let bytes = vec![91; stored.len()];
        let part = bucket
            .write_upload_part(&other, 1, 0, bytes.clone().into())
            .await
            .unwrap();
        bucket.complete_upload(&other, vec![part]).await.unwrap();
        assert_eq!(
            finish(&worker, upload, json!([receipt])).await.status(),
            StatusCode::CONFLICT
        );
        let keys: i64 = sqlx::query_scalar("SELECT count(*) FROM file_encryption_keys")
            .fetch_one(pool)
            .await
            .unwrap();
        assert_eq!(keys, 0);
        assert_eq!(
            bucket
                .read_range(path, 0..bytes.len() as u64)
                .await
                .unwrap()
                .as_ref(),
            bytes
        );
        worker.worker.shutdown().await;
        return;
    }
    if recovery == Recovery::Expire {
        assert_eq!(
            finish(&worker, upload, json!([receipt])).await.status(),
            StatusCode::CONFLICT
        );
        tokio::time::timeout(std::time::Duration::from_secs(15), async {
            loop {
                let session = catalog::get_upload_session(pool, upload)
                    .await
                    .unwrap()
                    .unwrap();
                assert_ne!(
                    session.state, "aborted",
                    "cleanup orphaned the published bytes"
                );
                if session.state == "completed"
                    && sqlx::query_scalar::<_, bool>("SELECT EXISTS (SELECT 1 FROM media_files)")
                        .fetch_one(pool)
                        .await
                        .unwrap()
                {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
        })
        .await
        .expect("cleanup did not restore the published upload");
    } else {
        if recovery == Recovery::Cancel {
            let remove = worker
                .http
                .delete(format!(
                    "{}/api/v1/admin/sources/{source}?forget_encryption_keys=true",
                    worker.base
                ))
                .bearer_auth(&worker.token)
                .send()
                .await
                .unwrap();
            assert_eq!(remove.status(), StatusCode::CONFLICT);
            let conflict: Value = remove.json().await.unwrap();
            assert!(conflict["message"].as_str().unwrap().contains("upload"));
            // The link for the part moved the expiry forward.
            let current = catalog::get_upload_session(pool, upload)
                .await
                .unwrap()
                .unwrap();
            assert!(current.expires_at > session.expires_at);
            assert_eq!(
                conflict["blocking_upload"],
                json!({
                    "upload_id": upload, "relative_path": "multipart.mp4", "username": "admin",
                    "source_name": "Encrypted S3", "expires_at": current.expires_at
                })
            );
            assert!(!conflict.to_string().contains(path.as_str()));
            let cancelled = worker
                .http
                .delete(format!("{}/api/v1/uploads/{upload}", worker.base))
                .bearer_auth(&worker.token)
                .send()
                .await
                .unwrap();
            assert_eq!(cancelled.status(), StatusCode::CONFLICT);
        }
        let links = format!("/api/v1/admin/libraries/{}/sources", worker.library.id);
        worker
            .put(&links, json!({"sources":worker.library.sources}))
            .await;
        assert_eq!(
            finish(&worker, upload, json!([receipt])).await.status(),
            StatusCode::FORBIDDEN
        );
        common::attach_upload_source(
            &worker.http,
            &worker.base,
            &worker.token,
            &worker.library,
            source,
        )
        .await;
        let retry = finish(&worker, upload, json!([receipt])).await;
        assert_eq!(
            retry.status(),
            StatusCode::CREATED,
            "{}",
            retry.text().await.unwrap()
        );
    }
    let session = catalog::get_upload_session(pool, upload)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(session.state, "completed");
    assert_eq!(session.received_bytes, stored.len() as i64);
    let files: Vec<Uuid> = sqlx::query_scalar("SELECT id FROM attached_media_files WHERE source_id = $1 AND relative_path = 'multipart.mp4'")
        .bind(source).fetch_all(pool).await.unwrap();
    assert_eq!(files.len(), 1);
    let bytes = worker
        .http
        .get(format!("{}/api/v1/stream/{}", worker.base, files[0]))
        .bearer_auth(&worker.token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .bytes()
        .await
        .unwrap();
    assert_eq!(bytes.as_ref(), original);
    let again = bucket.list_prefix(&RelPath::root()).await.unwrap();
    assert_eq!(again.len(), 1);
    assert_eq!(again[0].etag_or_mtime, listed[0].etag_or_mtime);
    worker.worker.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn interrupted_encrypted_publication_recovers_on_retry() {
    interrupted_publication(Recovery::Retry, true).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn interrupted_raw_publication_recovers_on_retry() {
    interrupted_publication(Recovery::Retry, false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn interrupted_publication_keeps_its_key_on_expiry() {
    interrupted_publication(Recovery::Expire, true).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn interrupted_publication_cannot_be_cancelled_after_s3_completes() {
    interrupted_publication(Recovery::Cancel, true).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn interrupted_publication_does_not_claim_another_upload_of_the_same_size() {
    interrupted_publication(Recovery::Replaced, true).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn raw_proxy_limits_part_numbers_and_finishes_from_confirmed_bytes() {
    let Ok(endpoint) = std::env::var("PRISM_TEST_MINIO_ENDPOINT") else {
        return;
    };
    let folder = tempfile::tempdir().unwrap();
    let worker = Harness::start(folder.path(), None).await;
    let source =
        common::encrypted_minio_source(&worker, &endpoint, "prism-proxy-parts", "files").await;
    let source: Uuid = serde_json::from_value(source["id"].clone()).unwrap();
    let state = &worker.worker.state;
    state
        .jobs_paused
        .store(true, std::sync::atomic::Ordering::Relaxed);
    sqlx::query("UPDATE sources SET encrypt_s3 = FALSE WHERE id = $1")
        .bind(source)
        .execute(state.db.pool())
        .await
        .unwrap();
    let session = begin(&worker, source, PART_SIZE + 4).await;
    let upload = session.upload_id;
    let url = format!("{}/api/v1/uploads/{upload}", worker.base);
    for part in [0, 3, 10_001, u32::MAX] {
        let response = worker
            .http
            .get(format!("{url}/parts/{part}/presign"))
            .bearer_auth(&worker.token)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "part {part}");
    }
    let patch = |offset: usize, bytes: Vec<u8>| {
        worker
            .http
            .patch(&url)
            .bearer_auth(&worker.token)
            .header("Upload-Offset", offset)
            .body(bytes)
            .send()
    };
    assert_eq!(
        patch(0, vec![0; 4]).await.unwrap().status(),
        StatusCode::BAD_REQUEST
    );
    let first = vec![19; PART_SIZE];
    let accepted = patch(0, first.clone()).await.unwrap();
    assert_eq!(accepted.status(), StatusCode::NO_CONTENT);
    let mixed = worker
        .http
        .get(format!("{url}/parts/1/presign"))
        .bearer_auth(&worker.token)
        .send()
        .await
        .unwrap();
    assert_eq!(mixed.status(), StatusCode::CONFLICT);
    assert_eq!(
        finish(&worker, upload, Value::Null).await.status(),
        StatusCode::CONFLICT
    );
    assert_eq!(
        patch(PART_SIZE, b"tail".to_vec()).await.unwrap().status(),
        StatusCode::NO_CONTENT
    );
    let done = finish(&worker, upload, Value::Null).await;
    assert_eq!(done.status(), StatusCode::CREATED);
    let source_row = storage::get_source(state.db.pool(), source)
        .await
        .unwrap()
        .unwrap();
    let driver = state.resolve_source_driver(&source_row).await.unwrap();
    let saved = driver
        .as_driver()
        .read_range(
            &RelPath::parse("multipart.mp4").unwrap(),
            0..(PART_SIZE + 4) as u64,
        )
        .await
        .unwrap();
    assert!(saved.starts_with(&first));
    assert_eq!(&saved[PART_SIZE..], b"tail");
    let empty = begin(&worker, source, 0).await;
    assert_eq!(
        finish(&worker, empty.upload_id, Value::Null).await.status(),
        StatusCode::CONFLICT
    );
    let part = direct_part(&worker, empty.upload_id, 1, &[]).await;
    assert_eq!(
        finish(&worker, empty.upload_id, json!([part]))
            .await
            .status(),
        StatusCode::CREATED
    );
    let empty_meta = driver
        .as_driver()
        .stat(&RelPath::parse(empty.relative_path).unwrap())
        .await
        .unwrap();
    assert_eq!(empty_meta.size_bytes, 0);
    worker.worker.shutdown().await;
}

async fn storage_endpoint(worker: &Harness, source: Uuid, endpoint: &str) {
    sqlx::query(
        "UPDATE storage_connections SET endpoint_url = $1
         WHERE id = (SELECT storage_connection_id FROM sources WHERE id = $2)",
    )
    .bind(endpoint)
    .bind(source)
    .execute(worker.worker.state.db.pool())
    .await
    .unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn direct_upload_outlasts_a_storage_outage_and_its_first_day() {
    let Ok(endpoint) = std::env::var("PRISM_TEST_MINIO_ENDPOINT") else {
        return;
    };
    let folder = tempfile::tempdir().unwrap();
    let worker = Harness::start(folder.path(), None).await;
    let source = common::encrypted_minio_source(&worker, &endpoint, "prism-outage", "files").await;
    let source: Uuid = serde_json::from_value(source["id"].clone()).unwrap();
    let pool = worker.worker.state.db.pool();
    let original = vec![23; PART_SIZE + 512];
    let session = begin(&worker, source, original.len()).await;
    let upload = session.upload_id;
    let ciphertext = encrypt(session.encryption.as_ref().unwrap(), &original);
    let (prefix, tail) = ciphertext.split_at(PART_SIZE);
    let mut receipts = Vec::new();
    for (number, part) in [(1, prefix), (2, tail)] {
        sqlx::query(
            "UPDATE upload_sessions SET expires_at = NOW() + INTERVAL '1 hour' WHERE id = $1",
        )
        .bind(upload)
        .execute(pool)
        .await
        .unwrap();
        receipts.push(direct_part(&worker, upload, number, part).await);
        let row = catalog::get_upload_session(pool, upload)
            .await
            .unwrap()
            .unwrap();
        assert!(
            row.expires_at > chrono::Utc::now() + chrono::Duration::hours(23),
            "part {number} left {}",
            row.expires_at
        );
    }

    // Nothing listens on the discard port, like MinIO while it restarts.
    storage_endpoint(&worker, source, "http://127.0.0.1:9").await;
    let interrupted = finish(&worker, upload, json!(receipts)).await;
    assert_eq!(interrupted.status(), StatusCode::SERVICE_UNAVAILABLE);
    let error: Value = interrupted.json().await.unwrap();
    assert_eq!(error["code"], "storage_unavailable");
    let refused = worker
        .http
        .post(format!("{}/api/v1/uploads", worker.base))
        .bearer_auth(&worker.token)
        .json(
            &json!({"target_library_id": worker.library.id, "target_source_id": source,
                     "relative_path": "next.mp4", "plaintext_size_bytes": 4}),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(refused.status(), StatusCode::SERVICE_UNAVAILABLE);

    storage_endpoint(&worker, source, &endpoint).await;
    let saved = finish(&worker, upload, json!(receipts)).await;
    assert_eq!(saved.status(), StatusCode::CREATED);
    worker.worker.shutdown().await;
}
