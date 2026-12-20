mod common;

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use common::Harness;
use prism_core::RelPath;
use prism_crypto::{encrypt_all, PrismCryptFileKey};
use prism_db::repos::{catalog, storage};
use prism_protocol::{PresignUploadPartResponse, UploadSessionResponse};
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
        .unwrap()
        .error_for_status()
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
    let encryption = session.encryption.unwrap();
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
    let ciphertext = encrypt_all(&key, &original).unwrap();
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
