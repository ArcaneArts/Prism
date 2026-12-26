mod common;

use std::path::Path;
use std::sync::atomic::Ordering;
use std::time::Duration;

use common::Harness;
use prism_core::{PrismError, RelPath};
use prism_db::repos::{catalog, jobs, storage};
use prism_protocol::UploadSessionResponse;
use prism_storage::{StorageDriver, UploadHandle};
use prism_worker_lib::{state::ResolvedDriver, PrismWorkerHandle};
use reqwest::StatusCode;
use serde_json::json;
use uuid::Uuid;

async fn begin(worker: &Harness, source: Uuid, name: &str) -> catalog::UploadSessionRow {
    let upload: UploadSessionResponse = serde_json::from_value(
        worker
            .post(
                "/api/v1/uploads",
                json!({
                    "target_library_id": worker.library.id, "target_source_id": source,
                    "relative_path": name, "plaintext_size_bytes": 8,
                }),
            )
            .await,
    )
    .unwrap();
    session(worker, upload.upload_id).await
}

async fn session(worker: &Harness, upload: Uuid) -> catalog::UploadSessionRow {
    catalog::get_upload_session(worker.worker.state.db.pool(), upload)
        .await
        .unwrap()
        .unwrap()
}

async fn expire(worker: &Harness, upload: Uuid) {
    sqlx::query("UPDATE upload_sessions SET expires_at = NOW() - INTERVAL '1 hour' WHERE id = $1")
        .bind(upload)
        .execute(worker.worker.state.db.pool())
        .await
        .unwrap();
}

/// Leaves an upload an hour, as if it had started most of a day ago.
async fn nearly_expired(worker: &Harness, upload: Uuid) -> chrono::DateTime<chrono::Utc> {
    sqlx::query_scalar(
        "UPDATE upload_sessions SET expires_at = NOW() + INTERVAL '1 hour' WHERE id = $1 RETURNING expires_at",
    )
    .bind(upload)
    .fetch_one(worker.worker.state.db.pool())
    .await
    .unwrap()
}

async fn restart(mut worker: Harness) -> Harness {
    let config = (*worker.worker.state.config).clone();
    worker.worker.shutdown().await;
    worker.worker = PrismWorkerHandle::start(config, None).await.unwrap();
    worker.base = format!("http://{}", worker.worker.local_addr);
    worker
}

async fn wait_for_cleanup(worker: &Harness, upload: Uuid) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
    loop {
        let row = session(worker, upload).await;
        if row.state == "aborted" {
            return;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "expired upload still {}",
            row.state
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

async fn cancel(worker: &Harness, upload: Uuid) -> StatusCode {
    worker
        .http
        .delete(format!("{}/api/v1/uploads/{upload}", worker.base))
        .bearer_auth(&worker.token)
        .send()
        .await
        .unwrap()
        .status()
}

async fn local_source(worker: &Harness, folder: &Path) -> Uuid {
    let source = worker
        .post(
            "/api/v1/admin/sources",
            json!({
                "name": "Upload", "driver_kind": "local_fs", "root_path_or_prefix": folder,
                "access_mode": "read_write", "watch_enabled": false
            }),
        )
        .await;
    let source: Uuid = serde_json::from_value(source["id"].clone()).unwrap();
    common::attach_upload_source(
        &worker.http,
        &worker.base,
        &worker.token,
        &worker.library,
        source,
    )
    .await;
    source
}

fn remove_source(worker: &Harness, source: Uuid) -> reqwest::RequestBuilder {
    worker
        .http
        .delete(format!(
            "{}/api/v1/admin/sources/{source}?forget_encryption_keys=true",
            worker.base
        ))
        .bearer_auth(&worker.token)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn source_removal_and_upload_reservation_cannot_orphan_a_stage() {
    let folder = tempfile::tempdir().unwrap();
    let worker = Harness::start(folder.path(), None).await;
    let state = &worker.worker.state;
    state.jobs_paused.store(true, Ordering::Relaxed);
    let pool = state.db.pool();
    let source = local_source(&worker, folder.path()).await;
    let staging = folder.path().join(".prism-tmp");
    for remove_first in [false, true] {
        let mut barrier = pool.begin().await.unwrap();
        sqlx::query("SELECT id FROM sources WHERE id = $1 FOR UPDATE")
            .bind(source)
            .fetch_one(&mut *barrier)
            .await
            .unwrap();
        let create = worker
            .http
            .post(format!("{}/api/v1/uploads", worker.base))
            .bearer_auth(&worker.token)
            .json(&json!({
                "target_library_id": worker.library.id, "target_source_id": source,
                "relative_path": "race.mp4", "plaintext_size_bytes": 8,
            }));
        let remove = remove_source(&worker, source);
        if remove_first {
            let (deleted, rejected) = common::race_requests(pool, barrier, remove, create).await;
            assert_eq!(deleted.status(), StatusCode::OK);
            assert_eq!(rejected.status(), StatusCode::NOT_FOUND);
        } else {
            let (created, rejected) = common::race_requests(pool, barrier, create, remove).await;
            assert_eq!(created.status(), StatusCode::CREATED);
            assert_eq!(rejected.status(), StatusCode::CONFLICT);
            assert!(rejected.text().await.unwrap().contains("cancel"));
            let upload = created.json::<UploadSessionResponse>().await.unwrap();
            let row = session(&worker, upload.upload_id).await;
            assert!(Path::new(row.staging_handle.as_ref().unwrap()).is_file());
            assert_eq!(cancel(&worker, row.id).await, StatusCode::NO_CONTENT);
        }
        assert_eq!(std::fs::read_dir(&staging).unwrap().count(), 0);
    }
    worker.worker.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn restart_removes_only_the_expired_local_stage() {
    let folder = tempfile::tempdir().unwrap();
    let worker = Harness::start(folder.path(), None).await;
    let source = local_source(&worker, folder.path()).await;
    let abandoned = begin(&worker, source, "original.mp4").await;
    worker
        .http
        .patch(format!("{}/api/v1/uploads/{}", worker.base, abandoned.id))
        .bearer_auth(&worker.token)
        .header("Upload-Offset", 0)
        .body("part")
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let stage = Path::new(abandoned.staging_handle.as_ref().unwrap());
    assert_eq!(std::fs::read(stage).unwrap(), b"part");
    let remove = remove_source(&worker, source).send().await.unwrap();
    assert_eq!(remove.status(), StatusCode::CONFLICT);
    let conflict: serde_json::Value = remove.json().await.unwrap();
    // The saved chunk moved the expiry forward.
    let expires_at = session(&worker, abandoned.id).await.expires_at;
    assert!(expires_at > abandoned.expires_at);
    assert_eq!(
        conflict["blocking_upload"],
        json!({
            "upload_id": abandoned.id, "relative_path": "original.mp4", "username": "admin",
            "source_name": "Upload", "expires_at": expires_at
        })
    );
    assert!(!conflict
        .to_string()
        .contains(folder.path().to_str().unwrap()));
    assert_eq!(std::fs::read(stage).unwrap(), b"part");
    assert_eq!(
        remove_source(&worker, worker.source.id)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    let other = stage.with_file_name(format!("{}.part", Uuid::new_v4()));
    std::fs::write(&other, b"unrelated").unwrap();
    let active = begin(&worker, source, "active.mp4").await;
    let original = folder.path().join("original.mp4");
    std::fs::write(&original, b"original").unwrap();
    expire(&worker, abandoned.id).await;
    let worker = restart(worker).await;
    wait_for_cleanup(&worker, abandoned.id).await;
    assert!(!stage.exists());
    assert_eq!(std::fs::read(&original).unwrap(), b"original");
    assert_eq!(std::fs::read(&other).unwrap(), b"unrelated");
    assert_eq!(session(&worker, active.id).await.state, "pending");
    assert!(Path::new(active.staging_handle.as_ref().unwrap()).is_file());
    assert_eq!(cancel(&worker, abandoned.id).await, StatusCode::NO_CONTENT);
    assert_eq!(cancel(&worker, active.id).await, StatusCode::NO_CONTENT);
    let remove = remove_source(&worker, source).send().await.unwrap();
    assert_eq!(remove.status(), StatusCode::OK);
    assert_eq!(std::fs::read(&original).unwrap(), b"original");
    assert_eq!(std::fs::read(&other).unwrap(), b"unrelated");
    worker.worker.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn only_saved_bytes_keep_a_slow_upload_open() {
    let folder = tempfile::tempdir().unwrap();
    let worker = Harness::start(folder.path(), None).await;
    let source = local_source(&worker, folder.path()).await;
    let slow = begin(&worker, source, "slow.mp4").await;
    let expires = nearly_expired(&worker, slow.id).await;
    let url = format!("{}/api/v1/uploads/{}", worker.base, slow.id);
    let checked = worker
        .http
        .head(&url)
        .bearer_auth(&worker.token)
        .send()
        .await
        .unwrap();
    assert_eq!(checked.status(), StatusCode::NO_CONTENT);
    let send = |offset: u64, body: &'static str| {
        worker
            .http
            .patch(&url)
            .bearer_auth(&worker.token)
            .header("Upload-Offset", offset)
            .body(body)
            .send()
    };
    assert_eq!(
        send(4, "part").await.unwrap().status(),
        StatusCode::CONFLICT
    );
    assert_eq!(session(&worker, slow.id).await.expires_at, expires);
    assert_eq!(
        send(0, "part").await.unwrap().status(),
        StatusCode::NO_CONTENT
    );
    let renewed = session(&worker, slow.id).await.expires_at;
    assert!(renewed > chrono::Utc::now() + chrono::Duration::hours(23));
    expire(&worker, slow.id).await;
    assert_eq!(
        send(4, "tail").await.unwrap().status(),
        StatusCode::CONFLICT
    );
    let worker = restart(worker).await;
    wait_for_cleanup(&worker, slow.id).await;
    assert!(!Path::new(slow.staging_handle.as_ref().unwrap()).exists());
    worker.worker.shutdown().await;
}

async fn wait_for_job(worker: &Harness, upload: Uuid, expected: &str, attempts: i32) -> Uuid {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
    loop {
        let rows: Vec<(Uuid, String, i32, bool)> = sqlx::query_as(
            "SELECT id, state, attempts, run_after > NOW() FROM jobs
             WHERE job_type = 'cleanup_uploads' AND payload->>'upload_id' = $1",
        )
        .bind(upload.to_string())
        .fetch_all(worker.worker.state.db.pool())
        .await
        .unwrap();
        assert_eq!(rows.len(), 1);
        let (id, state, count, delayed) = &rows[0];
        if state == expected && *count == attempts {
            if expected == "queued" && attempts > 0 {
                assert!(*delayed);
            }
            return *id;
        }
        assert!(tokio::time::Instant::now() < deadline, "jobs: {rows:?}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn delayed_cleanup_rechecks_expiry_and_retries_only_the_failed_session() {
    let folder = tempfile::tempdir().unwrap();
    let worker = Harness::start(folder.path(), None).await;
    let state = &worker.worker.state;
    state.jobs_paused.store(true, Ordering::Relaxed);
    let pool = state.db.pool();
    let source = local_source(&worker, folder.path()).await;
    let renewed = begin(&worker, source, "renewed.mp4").await;
    let expired = begin(&worker, source, "expired.mp4").await;
    let stage = Path::new(expired.staging_handle.as_ref().unwrap());
    expire(&worker, renewed.id).await;
    expire(&worker, expired.id).await;
    assert_eq!(jobs::enqueue_expired_uploads(pool).await.unwrap(), 2);
    assert_eq!(jobs::enqueue_expired_uploads(pool).await.unwrap(), 0);
    let job = wait_for_job(&worker, expired.id, "queued", 0).await;
    sqlx::query("UPDATE upload_sessions SET expires_at = NOW() + INTERVAL '1 day' WHERE id = $1")
        .bind(renewed.id)
        .execute(pool)
        .await
        .unwrap();
    let offline = folder.path().join("offline");
    let staging = stage.parent().unwrap();
    std::fs::rename(staging, &offline).unwrap();
    state.jobs_paused.store(false, Ordering::Relaxed);
    wait_for_job(&worker, renewed.id, "succeeded", 1).await;
    for attempts in 1..=3 {
        assert_eq!(
            wait_for_job(&worker, expired.id, "queued", attempts).await,
            job
        );
        assert_eq!(jobs::enqueue_expired_uploads(pool).await.unwrap(), 0);
        sqlx::query("UPDATE jobs SET run_after = NOW() WHERE id = $1")
            .bind(job)
            .execute(pool)
            .await
            .unwrap();
    }
    wait_for_job(&worker, expired.id, "failed", 4).await;
    assert_eq!(jobs::enqueue_expired_uploads(pool).await.unwrap(), 0);
    assert_eq!(session(&worker, expired.id).await.state, "pending");
    std::fs::rename(offline, staging).unwrap();
    assert!(stage.is_file());
    worker
        .http
        .post(format!("{}/api/v1/admin/jobs/{job}/retry", worker.base))
        .bearer_auth(&worker.token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    wait_for_job(&worker, expired.id, "succeeded", 1).await;
    assert_eq!(session(&worker, expired.id).await.state, "aborted");
    assert!(!stage.exists());
    assert_eq!(session(&worker, renewed.id).await.state, "pending");
    assert!(Path::new(renewed.staging_handle.as_ref().unwrap()).is_file());
    let (first, second) = tokio::join!(cancel(&worker, renewed.id), cancel(&worker, renewed.id));
    assert_eq!(first, StatusCode::NO_CONTENT);
    assert_eq!(second, StatusCode::NO_CONTENT);
    worker.worker.shutdown().await;
}

fn handle(session: &catalog::UploadSessionRow) -> UploadHandle {
    UploadHandle {
        upload_id: session.id.to_string(),
        relative_path: RelPath::parse(&session.storage_key).unwrap(),
        backend_handle: session.staging_handle.clone().unwrap(),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn minio_abort_failures_can_retry_and_expiry_reclaims_parts() {
    let Ok(endpoint) = std::env::var("PRISM_TEST_MINIO_ENDPOINT") else {
        return;
    };
    let folder = tempfile::tempdir().unwrap();
    let worker = Harness::start(folder.path(), None).await;
    let source = common::encrypted_minio_source(&worker, &endpoint, "prism-expiry", "files").await;
    let source: Uuid = serde_json::from_value(source["id"].clone()).unwrap();
    let state = &worker.worker.state;
    let row = storage::get_source(state.db.pool(), source)
        .await
        .unwrap()
        .unwrap();
    let ResolvedDriver::S3(driver) = state.resolve_source_driver(&row).await.unwrap() else {
        unreachable!()
    };
    let cancelled = begin(&worker, source, "retry.mp4").await;
    let bucket = |name: String| {
        sqlx::query("UPDATE storage_connections SET bucket = $1 WHERE id = $2")
            .bind(name)
            .bind(row.storage_connection_id)
            .execute(state.db.pool())
    };
    bucket(format!("missing-{}", Uuid::new_v4())).await.unwrap();
    assert_eq!(
        cancel(&worker, cancelled.id).await,
        StatusCode::INTERNAL_SERVER_ERROR
    );
    assert_eq!(session(&worker, cancelled.id).await.state, "pending");
    bucket(driver.bucket().to_owned()).await.unwrap();
    assert_eq!(cancel(&worker, cancelled.id).await, StatusCode::NO_CONTENT);
    assert!(matches!(
        driver.list_upload_parts(&handle(&cancelled)).await,
        Err(PrismError::Conflict(_))
    ));
    let already_gone = begin(&worker, source, "gone.mp4").await;
    driver.abort_upload(&handle(&already_gone)).await.unwrap();
    assert_eq!(
        cancel(&worker, already_gone.id).await,
        StatusCode::NO_CONTENT
    );
    let expired = begin(&worker, source, "expired.mp4").await;
    let pending = handle(&expired);
    driver
        .write_upload_part(&pending, 1, 0, "uncommitted".into())
        .await
        .unwrap();
    assert_eq!(driver.list_upload_parts(&pending).await.unwrap().len(), 1);
    expire(&worker, expired.id).await;
    let remove = remove_source(&worker, source).send().await.unwrap();
    assert_eq!(remove.status(), StatusCode::CONFLICT);
    let conflict: prism_protocol::ApiErrorResponse = remove.json().await.unwrap();
    let blocker = conflict.blocking_upload.unwrap();
    assert_eq!(blocker.upload_id, expired.id);
    assert!(blocker.expires_at < chrono::Utc::now());
    assert_eq!(driver.list_upload_parts(&pending).await.unwrap().len(), 1);
    let worker = restart(worker).await;
    wait_for_cleanup(&worker, expired.id).await;
    assert!(matches!(
        driver.list_upload_parts(&pending).await,
        Err(PrismError::Conflict(_))
    ));
    assert!(driver
        .list_prefix(&RelPath::root())
        .await
        .unwrap()
        .is_empty());
    let remove = remove_source(&worker, source).send().await.unwrap();
    assert_eq!(remove.status(), StatusCode::OK);
    worker.worker.shutdown().await;
}
