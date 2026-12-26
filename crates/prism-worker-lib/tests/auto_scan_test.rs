//! New files show up without anyone pressing Scan. The S3 part needs `PRISM_TEST_MINIO_ENDPOINT`.

mod common;

use std::io::Write;
use std::path::Path;
use std::time::Duration;

use common::Harness;
use prism_core::{RelPath, WorkerRuntimeConfig};
use prism_db::repos::storage;
use prism_worker_lib::PrismWorkerHandle;
use reqwest::StatusCode;
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

async fn patch(worker: &Harness, source: Uuid, body: serde_json::Value) -> StatusCode {
    worker
        .http
        .patch(format!("{}/api/v1/admin/sources/{source}", worker.base))
        .bearer_auth(&worker.token)
        .json(&body)
        .send()
        .await
        .unwrap()
        .status()
}

/// The lengths of the songs filed so far, in whole seconds.
async fn songs(pool: &PgPool) -> Vec<(String, i64)> {
    sqlx::query_as(
        "SELECT so.filename, COALESCE(round(item.duration_ms / 1000.0), 0)::bigint
         FROM source_objects so JOIN media_files file ON file.source_object_id = so.id
         JOIN media_items item ON item.id = file.item_id
         WHERE so.detected_kind = 'audio' ORDER BY so.filename",
    )
    .fetch_all(pool)
    .await
    .unwrap()
}

async fn wait_for(pool: &PgPool, expected: &[(&str, i64)]) {
    let mut found = Vec::new();
    for _ in 0..600 {
        found = songs(pool).await;
        if found
            .iter()
            .map(|(name, seconds)| (name.as_str(), *seconds))
            .eq(expected.iter().copied())
        {
            return;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    panic!("expected {expected:?}, found {found:?}");
}

async fn scans(pool: &PgPool) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM jobs WHERE job_type = 'scan_source'")
        .fetch_one(pool)
        .await
        .unwrap()
}

fn song(path: &Path, seconds: u32) {
    let done = std::process::Command::new("ffmpeg")
        .args(["-nostdin", "-loglevel", "error", "-y", "-f", "lavfi", "-i"])
        .arg("anullsrc=r=44100:cl=mono")
        .args(["-t", &seconds.to_string(), "-b:a", "128k"])
        .arg(path)
        .status()
        .unwrap();
    assert!(done.success());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_folder_is_scanned_when_it_changes_returns_or_the_worker_starts() {
    let root = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let drive = root.path().join("drive");
    std::fs::create_dir(&drive).unwrap();
    let harness = Harness::start(&drive, None).await;
    let source = harness.source.id;
    let pool = harness.worker.state.db.pool().clone();

    // Adding the folder to a library scanned it. Off, nothing more happens by itself.
    wait_scanned(&pool, source).await;
    let first = scans(&pool).await;
    song(&drive.join("a.mp3"), 2);
    tokio::time::sleep(Duration::from_secs(12)).await;
    assert_eq!((songs(&pool).await.len(), scans(&pool).await), (0, first));
    for interval in [59, 604_801] {
        let body = json!({"scanning": {"automatic": true, "interval_secs": interval}});
        assert_eq!(patch(&harness, source, body).await, 400);
    }
    assert_eq!(
        patch(&harness, source, json!({"scanning": {"automatic": true}})).await,
        200
    );
    // Give the watcher time to start. It then reports the next change.
    tokio::time::sleep(Duration::from_secs(12)).await;

    // A slow copy is scanned once, when it is whole. Files it never shows are no reason to scan.
    let whole = work.path().join("b.mp3");
    song(&whole, 20);
    let bytes = std::fs::read(&whole).unwrap();
    let before = scans(&pool).await;
    std::fs::write(drive.join("b.mp3.part"), b"unrelated").unwrap();
    let mut copy = std::fs::File::create(drive.join("b.mp3")).unwrap();
    for part in bytes.chunks(bytes.len() / 6) {
        copy.write_all(part).unwrap();
        copy.sync_all().unwrap();
        assert_eq!(scans(&pool).await, before, "scanned an unfinished copy");
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
    drop(copy);
    wait_for(&pool, &[("a.mp3", 2), ("b.mp3", 20)]).await;
    assert_eq!(scans(&pool).await, before + 1);

    // A drive that was away is not a failed job, and is scanned once it is back.
    let away = root.path().join("away");
    std::fs::rename(&drive, &away).unwrap();
    song(&away.join("c.mp3"), 3);
    tokio::time::sleep(Duration::from_secs(45)).await;
    let failed: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM jobs WHERE job_type = 'scan_source' AND (state = 'failed' OR attempts > 1)",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(failed, 0);
    std::fs::rename(&away, &drive).unwrap();
    wait_for(&pool, &[("a.mp3", 2), ("b.mp3", 20), ("c.mp3", 3)]).await;
    let row = storage::get_source(&pool, source).await.unwrap().unwrap();
    assert_eq!((row.status.as_str(), row.last_error), ("online", None));

    // What arrived while the worker was off.
    let config = WorkerRuntimeConfig {
        bind_addr: "127.0.0.1:0".parse().unwrap(),
        ..(*harness.worker.state.config).clone()
    };
    harness.worker.shutdown().await;
    song(&drive.join("d.mp3"), 4);
    let again = PrismWorkerHandle::start(config, None).await.unwrap();
    let pool = again.state.db.pool().clone();
    wait_for(
        &pool,
        &[("a.mp3", 2), ("b.mp3", 20), ("c.mp3", 3), ("d.mp3", 4)],
    )
    .await;
    again.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_bucket_is_scanned_on_its_interval() {
    let Ok(endpoint) = std::env::var("PRISM_TEST_MINIO_ENDPOINT") else {
        eprintln!("PRISM_TEST_MINIO_ENDPOINT unset: skipping automatic S3 scans");
        return;
    };
    let media = tempfile::tempdir().unwrap();
    let harness = Harness::start(media.path(), None).await;
    let state = &harness.worker.state;
    let pool = state.db.pool();
    let encrypted =
        common::unattached_minio_source(&harness, &endpoint, "prism-auto-scan", "private").await;
    let created = harness
        .post(
            "/api/v1/admin/sources",
            json!({
                "name": "Music", "driver_kind": "s3", "encrypt_s3": false, "root_path_or_prefix": "music",
                "storage_connection_id": encrypted["storage_connection_id"], "access_mode": "read_only"
            }),
        )
        .await;
    assert_eq!(created["watch_enabled"], true);
    let source: Uuid = serde_json::from_value(created["id"].clone()).unwrap();
    common::attach_upload_source(
        &harness.http,
        &harness.base,
        &harness.token,
        &harness.library,
        source,
    )
    .await;
    wait_scanned(pool, source).await;
    let row = storage::get_source(pool, source).await.unwrap().unwrap();
    let location = state.resolve_source_driver(&row).await.unwrap();
    let file = media.path().join("new.mp3");
    song(&file, 2);
    let path = RelPath::parse("new.mp3").unwrap();
    let bytes = std::fs::read(&file).unwrap();
    location
        .as_driver()
        .put_bytes(&path, bytes.into())
        .await
        .unwrap();
    // Shorter than Admin allows, to see the second scan soon.
    storage::set_source_scanning(pool, source, true, Some(5))
        .await
        .unwrap();
    wait_for(pool, &[("new.mp3", 2)]).await;
    harness.worker.shutdown().await;
}

async fn wait_scanned(pool: &PgPool, source: Uuid) {
    for _ in 0..600 {
        let row = storage::get_source(pool, source).await.unwrap().unwrap();
        if row.last_scanned_at.is_some() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    panic!("adding the storage to a library did not scan it");
}
