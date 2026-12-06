//! Sidecar subtitles: `.srt` / `.vtt` files next to a video are filed as that item's subtitle
//! tracks by the scanner (and by an upload), labelled from their names, served as WebVTT to the
//! player and cast links, and decrypted when they sit on encrypted S3. The encrypted S3 part needs
//! `PRISM_TEST_MINIO_ENDPOINT`.

mod common;

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use common::Harness;
use serde_json::{Value, json};

const SRT_EN: &str = "1\n00:00:00,000 --> 00:00:00,900\nThe vault is open.\n";
const SRT_FR: &str = "1\n00:00:00,000 --> 00:00:00,900\nLe coffre est ouvert.\n";
const VTT_EN: &str = "WEBVTT\n\n00:00.000 --> 00:00.900\nHeptapods arrive.\n";

fn make_clip(path: &Path) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let ok = Command::new("ffmpeg")
        .args([
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc=size=160x90:rate=10:duration=1",
        ])
        .args(["-f", "lavfi", "-i", "sine=frequency=440:duration=1"])
        .args([
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-shortest",
            "-movflags",
            "+faststart",
        ])
        .arg(path)
        .status()
        .expect("ffmpeg")
        .success();
    assert!(ok, "ffmpeg failed to make the test clip");
}

/// The item whose title mentions `title`, once it carries `subs` subtitle files.
async fn wait_subtitles(h: &Harness, title: &str, subs: usize) -> (String, Value) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(90);
    loop {
        let items: Vec<Value> = h
            .get(&format!("/api/v1/libraries/{}/items", h.library.id))
            .await;
        if let Some(it) = items
            .iter()
            .find(|i| i["title"].as_str().is_some_and(|t| t.contains(title)))
        {
            let id = it["id"].as_str().unwrap().to_string();
            let d: Value = h.get(&format!("/api/v1/items/{id}")).await;
            let n = d["files"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|f| f["role"] == "subtitle")
                .count();
            if n == subs {
                return (id, d);
            }
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "{title} never got {subs} subtitles"
        );
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

async fn session(h: &Harness, item: &str) -> Value {
    h.post(
        "/api/v1/playback/session",
        json!({
            "item_id": item, "media_file_id": null, "start_position_ms": null,
            "audio_stream_index": null, "subtitle_stream_index": null,
            "capabilities": {
                "video_codecs": ["h264"], "audio_codecs": ["aac"], "containers": ["mp4"],
                "supports_s3_direct_decrypt": true, "max_bitrate_bps": null
            }
        }),
    )
    .await
}

async fn fetch_text(h: &Harness, url: &str) -> String {
    let resp = h
        .http
        .get(format!("{}{url}", h.base))
        .bearer_auth(&h.token)
        .send()
        .await
        .unwrap();
    assert!(resp.status().is_success(), "GET {url}: {}", resp.status());
    resp.text().await.unwrap()
}

fn labels(s: &Value) -> Vec<String> {
    let mut v: Vec<String> = s["subtitles"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["label"].as_str().unwrap().to_string())
        .collect();
    v.sort();
    v
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn scanned_sidecars_become_subtitle_tracks() {
    let media = tempfile::tempdir().unwrap();
    let heat = media.path().join("Movies/Heat (1995)");
    make_clip(&heat.join("Heat (1995).mp4"));
    std::fs::write(heat.join("Heat (1995).en.srt"), SRT_EN).unwrap();
    std::fs::write(heat.join("Heat (1995).fr.forced.srt"), SRT_FR).unwrap();
    std::fs::write(heat.join("Heat (1995).sup"), b"PG").unwrap();
    let arrival = media.path().join("Movies/Arrival (2016)");
    make_clip(&arrival.join("Arrival.2016.1080p.mp4"));
    std::fs::create_dir_all(arrival.join("Subs")).unwrap();
    std::fs::write(arrival.join("Subs/English.vtt"), VTT_EN).unwrap();

    let h = Harness::start(media.path(), None).await;
    h.scan().await;
    let (heat_id, detail) = wait_subtitles(&h, "Heat", 2).await;
    // Subtitles come after the playable file, so "the first file" is still the video.
    assert_eq!(detail["files"][0]["role"], "primary");

    let s = session(&h, &heat_id).await;
    assert_eq!(labels(&s), ["English", "French (Forced)"]);
    let en = s["subtitles"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["label"] == "English")
        .unwrap();
    assert_eq!(en["language"], "en");
    assert_eq!(en["is_forced"], false);
    let vtt = fetch_text(&h, en["url"].as_str().unwrap()).await;
    assert!(
        vtt.starts_with("WEBVTT")
            && vtt.contains("00:00:00.000 --> 00:00:00.900")
            && vtt.contains("The vault is open."),
        "{vtt}"
    );

    // A rescan doesn't file them twice, and the image-based .sup never shows up.
    h.scan().await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let (_, again) = wait_subtitles(&h, "Heat", 2).await;
    assert!(!again["files"].to_string().contains(".sup"));

    // A Subs folder under a single video.
    let (arrival_id, _) = wait_subtitles(&h, "Arrival", 1).await;
    let s = session(&h, &arrival_id).await;
    assert_eq!(labels(&s), ["English"]);
    assert!(
        fetch_text(&h, s["subtitles"][0]["url"].as_str().unwrap())
            .await
            .contains("Heptapods arrive.")
    );

    // Cast links carry the same tracks with the same labels.
    let link = h
        .post("/api/v1/cast/links", json!({"item_id": heat_id, "media_file_id": null, "receiver": "chromecast", "custom_receiver": false}))
        .await;
    assert_eq!(labels(&link), ["English", "French (Forced)"]);
    h.worker.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_uploaded_sidecar_on_encrypted_s3_is_decrypted_for_the_player() {
    let Ok(minio) = std::env::var("PRISM_TEST_MINIO_ENDPOINT") else {
        eprintln!("PRISM_TEST_MINIO_ENDPOINT unset: skipping the encrypted S3 sidecar test");
        return;
    };
    let media = tempfile::tempdir().unwrap();
    let h = Harness::start(media.path(), None).await;
    let src = common::encrypted_minio_source(&h, &minio, "prism-subs", "movies").await;

    let clip_dir = tempfile::tempdir().unwrap();
    let clip_path = clip_dir.path().join("Nebula Drift (2024).mp4");
    make_clip(&clip_path);
    common::upload_encrypted(
        &h,
        &src["id"],
        "Nebula Drift (2024).mp4",
        &std::fs::read(&clip_path).unwrap(),
    )
    .await;
    common::upload_encrypted(
        &h,
        &src["id"],
        "Nebula Drift (2024).eng.sdh.srt",
        SRT_EN.as_bytes(),
    )
    .await;

    let (item, detail) = wait_subtitles(&h, "Nebula Drift", 1).await;
    let sub = detail["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["role"] == "subtitle")
        .unwrap();
    assert_eq!(sub["is_encrypted_s3"], true);
    // The subtitle didn't become an item of its own.
    let items: Vec<Value> = h
        .get(&format!("/api/v1/libraries/{}/items", h.library.id))
        .await;
    assert!(
        !items
            .iter()
            .any(|i| i["title"].as_str().is_some_and(|t| t.ends_with(".srt"))),
        "{items:?}"
    );

    let s = session(&h, &item).await;
    assert_eq!(labels(&s), ["English (SDH)"]);
    let vtt = fetch_text(&h, s["subtitles"][0]["url"].as_str().unwrap()).await;
    assert!(
        vtt.starts_with("WEBVTT") && vtt.contains("The vault is open."),
        "not decrypted: {vtt:?}"
    );
    h.worker.shutdown().await;
}
