//! Audio and books uploaded to an encrypted S3 source are filed from their contents (tags and
//! document metadata), the same as local files: the worker reads a decrypted temp copy and removes
//! it afterwards. Needs `PRISM_TEST_MINIO_ENDPOINT`.

mod common;

use std::time::Duration;

use common::Harness;
use serde_json::Value;

async fn wait_for(
    h: &Harness,
    path: &str,
    what: &str,
    pick: impl Fn(&Value) -> Option<Value>,
) -> Value {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
    loop {
        let v: Value = h.get(path).await;
        if let Some(found) = pick(&v) {
            return found;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "{what} never showed up: {v}"
        );
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn encrypted_s3_audio_and_books_are_filed_from_their_contents() {
    let Ok(minio) = std::env::var("PRISM_TEST_MINIO_ENDPOINT") else {
        eprintln!("PRISM_TEST_MINIO_ENDPOINT unset: skipping the encrypted S3 ingest test");
        return;
    };
    let media = tempfile::tempdir().unwrap();
    let h = Harness::start(media.path(), None).await;
    let src = common::encrypted_minio_source(&h, &minio, "prism-ingest", "imports").await;

    let dir = tempfile::tempdir().unwrap();
    let mp3 = dir.path().join("01 - track.mp3");
    common::write_mp3(
        &mp3,
        &[
            ("title", "Orbiting Home"),
            ("artist", "Solar Winds"),
            ("album", "Apogee"),
            ("track", "1"),
        ],
    );
    // The file name says nothing: only the tags can name it.
    common::upload_encrypted(
        &h,
        &src["id"],
        "Music/01 - track.mp3",
        &std::fs::read(&mp3).unwrap(),
    )
    .await;
    let track = wait_for(
        &h,
        "/api/v1/listen/items?kind=track",
        "the encrypted track",
        |v| {
            v.as_array()?
                .iter()
                .find(|t| t["title"] == "Orbiting Home")
                .cloned()
        },
    )
    .await;
    assert_eq!(track["author_or_artist"], "Solar Winds", "{track}");
    let detail: Value = h
        .get(&format!("/api/v1/items/{}", track["id"].as_str().unwrap()))
        .await;
    assert_eq!(detail["files"][0]["is_encrypted_s3"], true);

    let pdf = dir.path().join("scan0001.pdf");
    common::write_pdf(
        &pdf,
        &[(24, "Cipher Night")],
        &[("Title", "Cipher Night"), ("Author", "Ada Vance")],
    );
    common::upload_encrypted(
        &h,
        &src["id"],
        "Books/scan0001.pdf",
        &std::fs::read(&pdf).unwrap(),
    )
    .await;
    let book = wait_for(&h, "/api/v1/read/home", "the encrypted book", |v| {
        v["all_books"]
            .as_array()?
            .iter()
            .find(|b| b["title"] == "Cipher Night")
            .cloned()
    })
    .await;
    assert_eq!(book["author_or_artist"], "Ada Vance", "{book}");

    // Nothing decrypted is left behind once identification is done.
    let tmp = h.worker.state.config.data_dir.join("tmp").join("analysis");
    let left: Vec<_> = std::fs::read_dir(&tmp)
        .map(|d| d.filter_map(|e| e.ok()).map(|e| e.file_name()).collect())
        .unwrap_or_default();
    assert!(
        left.is_empty(),
        "temp copies left in {}: {left:?}",
        tmp.display()
    );
    h.worker.shutdown().await;
}
