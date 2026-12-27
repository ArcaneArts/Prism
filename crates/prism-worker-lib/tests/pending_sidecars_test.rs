//! Metadata files next to media (an audiobook folder's `metadata.json`, yt-dlp's `.info.json`) are
//! sidecars, not unknown files waiting in Pending. A file an older version filed as unknown is
//! reclassified on the next scan.

mod common;

use common::Harness;
use serde_json::Value;

fn pending_names(list: &Value) -> Vec<String> {
    list.as_array()
        .unwrap()
        .iter()
        .map(|p| p["filename"].as_str().unwrap().to_string())
        .collect()
}

#[tokio::test]
async fn pending_is_playable_by_filename_with_probing_paused() {
    let media = tempfile::tempdir().unwrap();
    let harness = Harness::start(media.path(), None).await;
    harness
        .worker
        .state
        .jobs_paused
        .store(true, std::sync::atomic::Ordering::Relaxed);
    let path = media.path().join("Unsorted.mp3");
    common::write_mp3(&path, &[]);
    let original = std::fs::read(&path).unwrap();
    harness.scan().await;
    let pending: Vec<prism_protocol::PendingObjectDto> = harness.get("/api/v1/pending").await;
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].filename, "Unsorted.mp3");
    assert_eq!(
        pending[0].processing_state,
        prism_core::ProcessingState::Discovered
    );
    let session = harness
        .post(
            "/api/v1/playback/session",
            serde_json::json!({
                "item_id": pending[0].item_id.expect("immediate item ID"),
                "capabilities": {
                    "video_codecs": [], "audio_codecs": ["mp3"], "containers": ["mp3"],
                    "supports_s3_direct_decrypt": false
                }
            }),
        )
        .await;
    let url = session["stream_url"].as_str().unwrap();
    let response = harness
        .http
        .get(format!("{}{url}", harness.base))
        .bearer_auth(&harness.token)
        .header("Range", "bytes=0-255")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::PARTIAL_CONTENT);
    assert_eq!(response.bytes().await.unwrap().as_ref(), &original[..256]);
    assert_eq!(std::fs::read(path).unwrap(), original);
    harness.worker.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn metadata_json_is_a_sidecar_not_pending() {
    let media = tempfile::tempdir().unwrap();
    let book = media.path().join("Audiobooks/Frank Herbert/Dune");
    std::fs::create_dir_all(&book).unwrap();
    std::fs::write(
        book.join("metadata.json"),
        r#"{"title":"Dune","authors":["Frank Herbert"]}"#,
    )
    .unwrap();
    std::fs::write(book.join("notes.xyz"), b"not media").unwrap();
    let clips = media.path().join("Clips");
    std::fs::create_dir_all(&clips).unwrap();
    std::fs::write(clips.join("Launch.info.json"), b"{}").unwrap();

    let h = Harness::start(media.path(), None).await;
    h.wait_for_initial_scan().await;
    let pool = h.worker.state.db.pool().clone();
    let kind = |name: &'static str| {
        let pool = pool.clone();
        async move {
            sqlx::query_scalar::<_, String>(
                "SELECT detected_kind FROM source_objects WHERE filename = $1",
            )
            .bind(name)
            .fetch_one(&pool)
            .await
            .unwrap()
        }
    };
    assert_eq!(kind("metadata.json").await, "sidecar");
    assert_eq!(kind("Launch.info.json").await, "sidecar");

    // Unknown files still show, so nothing is hidden; the metadata files don't.
    let pending: Value = h.get("/api/v1/pending").await;
    let names = pending_names(&pending);
    assert!(names.contains(&"notes.xyz".to_string()), "{names:?}");
    assert!(!names.iter().any(|n| n.ends_with(".json")), "{names:?}");

    // As an older version stored it: unknown, counted as pending.
    sqlx::query(
        "UPDATE source_objects SET detected_kind = 'unknown' WHERE filename = 'metadata.json'",
    )
    .execute(&pool)
    .await
    .unwrap();
    let pending: Value = h.get("/api/v1/pending").await;
    assert!(pending_names(&pending).contains(&"metadata.json".to_string()));
    h.scan().await;
    assert_eq!(kind("metadata.json").await, "sidecar");
    let pending: Value = h.get("/api/v1/pending").await;
    assert!(!pending_names(&pending).contains(&"metadata.json".to_string()));
    h.worker.shutdown().await;
}
