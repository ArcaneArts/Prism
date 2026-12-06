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
    h.scan().await;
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
