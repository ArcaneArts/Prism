//! Audio and books uploaded to an encrypted S3 source are filed from their contents (tags and
//! document metadata), the same as local files: the worker reads a decrypted temp copy and removes
//! it afterwards. Video on S3 is probed from a decrypted copy of its two ends (a large file never
//! comes down whole). Needs `PRISM_TEST_MINIO_ENDPOINT`.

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

    // The tagged MP3 is silent. A completed measurement with no usable gain
    // must not schedule repeated downloads of the same encrypted audio.
    let job = wait_for(
        &h,
        "/api/v1/admin/jobs",
        "the first loudness result",
        |jobs| {
            jobs.as_array()?
                .iter()
                .find(|j| {
                    j["job_type"] == "analyze_loudness"
                        && (j["state"] == "succeeded" || j["error_message"].is_string())
                })
                .cloned()
        },
    )
    .await;
    assert_eq!(job["state"], "succeeded", "{job}");
    assert_eq!(job["attempts"], 1, "{job}");
    let loudness: Value = h
        .get(&format!(
            "/api/v1/items/{}/loudness",
            track["id"].as_str().unwrap()
        ))
        .await;
    assert_eq!(loudness["method"], "r128", "{loudness}");
    assert!(loudness["integrated_lufs"].is_null(), "{loudness}");
    assert!(loudness["track_gain_db"].is_null(), "{loudness}");

    let sweep = h
        .post("/api/v1/admin/loudness/analyze", serde_json::json!({}))
        .await;
    assert_eq!(sweep["enqueued"], 0, "{sweep}");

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

    // A 40 MB film whose MP4 index sits at the end: probed from its first and last 16 MiB.
    let film = dir.path().join("big.mp4");
    let status = std::process::Command::new("ffmpeg")
        .args(["-loglevel", "error", "-y", "-f", "lavfi"])
        .args(["-i", "color=c=gray:s=640x360:r=24,noise=alls=100:allf=t"])
        .args([
            "-t",
            "6",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-qp",
            "0",
        ])
        .args(["-pix_fmt", "yuv420p"])
        .arg(&film)
        .status()
        .expect("run ffmpeg");
    assert!(status.success());
    let film_bytes = std::fs::read(&film).unwrap();
    assert!(
        film_bytes.len() > 33 * 1024 * 1024,
        "the film must be larger than both probed ends: {} bytes",
        film_bytes.len()
    );
    common::upload_encrypted(
        &h,
        &src["id"],
        "Movies/Noise Study (2024)/Noise Study (2024).mp4",
        &film_bytes,
    )
    .await;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(90);
    let probed = loop {
        let row: Option<(Option<i64>, Option<String>, Option<i32>)> = sqlx::query_as(
            "SELECT mi.duration_ms, mf.video_codec, mf.width FROM media_files mf
             JOIN media_items mi ON mi.id = mf.item_id
             JOIN source_objects so ON so.id = mf.source_object_id
             WHERE so.filename = 'Noise Study (2024).mp4'",
        )
        .fetch_optional(h.worker.state.db.pool())
        .await
        .unwrap();
        if let Some(r) = row.clone().filter(|r| r.0.is_some() && r.1.is_some()) {
            break serde_json::json!([r.0, r.1, r.2]);
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "the S3 film was never probed: {row:?}"
        );
        tokio::time::sleep(Duration::from_millis(250)).await;
    };
    let duration = probed[0].as_i64().unwrap();
    assert!(
        (5_500..=6_500).contains(&duration),
        "duration from the probe: {probed}"
    );
    assert_eq!(probed[1], "h264", "{probed}");
    assert_eq!(probed[2], 640, "{probed}");

    let (fingerprint, hash): (String, String) = sqlx::query_as(
        "SELECT content_fingerprint, media_hashes->>'opensubtitles' FROM source_objects
         WHERE filename = 'Noise Study (2024).mp4'",
    )
    .fetch_one(h.worker.state.db.pool())
    .await
    .unwrap();
    let size = film_bytes.len() as u64;
    let head = &film_bytes[..65_536];
    let tail = &film_bytes[film_bytes.len() - 65_536..];
    assert_eq!(
        hash,
        prism_media::compute_opensubtitles_hash(size, head, tail)
    );
    assert_eq!(
        fingerprint,
        prism_storage::compute_fast_fingerprint_bytes(size, head, &[], tail)
    );

    // Nothing decrypted is left behind once identification is done.
    let tmp = h.worker.state.config.data_dir.join("tmp").join("analysis");
    let left: Vec<_> = std::fs::read_dir(&tmp)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert!(
        left.is_empty(),
        "temp copies left in {}: {left:?}",
        tmp.display()
    );
    h.worker.shutdown().await;
}
