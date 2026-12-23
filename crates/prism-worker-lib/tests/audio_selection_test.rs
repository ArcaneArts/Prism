mod common;

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use common::Harness;
use serde_json::{json, Value};
use tokio::time::{sleep, timeout};

fn run(command: &mut Command) -> Vec<u8> {
    let result = command.output().unwrap();
    assert!(
        result.status.success() && result.stderr.is_empty(),
        "{command:?}: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    result.stdout
}

fn movie(path: &Path, alternate: &str, second_default: bool) {
    movie_with_track(
        path,
        alternate,
        second_default,
        "sine=frequency=880:sample_rate=48000:duration=6",
    );
}

const CENTER: &str = "aevalsrc=0|0|0.1*sin(2*PI*880*t)|0|0|0:c=5.1:s=48000:d=6";

fn movie_with_track(path: &Path, alternate: &str, second_default: bool, source: &str) {
    run(Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-f", "lavfi", "-i"])
        .arg("testsrc2=size=192x108:rate=24:duration=6")
        .args([
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000:duration=6",
        ])
        .args(["-f", "lavfi", "-i", source])
        .args(["-map", "0:v", "-map", "1:a", "-map", "2:a"])
        .args(["-c:v", "libx264", "-preset", "ultrafast", "-g", "24"])
        .args(["-c:a:0", "aac", "-c:a:1", alternate, "-strict", "-2"])
        .args([
            "-metadata:s:a:0",
            "language=eng",
            "-metadata:s:a:1",
            "language=fra",
        ])
        .args(["-metadata:s:a:1", "title=Commentary"])
        .args([
            "-disposition:a:0",
            if second_default { "0" } else { "default" },
        ])
        .args([
            "-disposition:a:1",
            if second_default { "default" } else { "0" },
        ])
        .arg(path));
}

async fn probed(worker: &Harness, filename: &str) -> (Value, Value) {
    timeout(Duration::from_secs(30), async {
        loop {
            let items: Vec<Value> = worker
                .get(&format!("/api/v1/libraries/{}/items", worker.library.id))
                .await;
            for item in items {
                let id = item["id"].as_str().unwrap();
                let detail: Value = worker.get(&format!("/api/v1/items/{id}")).await;
                for file in detail["files"].as_array().unwrap() {
                    if file["filename"] == filename && file["video_codec"] == "h264" {
                        return (item["id"].clone(), file.clone());
                    }
                }
            }
            sleep(Duration::from_millis(75)).await;
        }
    })
    .await
    .expect("worker never probed the movie")
}

fn request(item: &Value, file: &Value, audio: Option<i32>) -> Value {
    json!({
        "item_id": item, "media_file_id": file["id"], "audio_stream_index": audio,
        "capabilities": {"video_codecs": ["h264"], "audio_codecs": ["aac"],
            "containers": ["mp4"], "supports_s3_direct_decrypt": true}
    })
}

async fn download_segment(http: &reqwest::Client, base: &str, token: Option<&str>, output: &Path) {
    let mut bytes = Vec::new();
    for name in ["init.mp4", "seg_00000.m4s"] {
        let mut request = http.get(format!("{base}/{name}"));
        if let Some(token) = token {
            request = request.bearer_auth(token);
        }
        let part = request
            .send()
            .await
            .map_err(reqwest::Error::without_url)
            .unwrap();
        assert!(part.status().is_success(), "{}", part.status());
        bytes.extend_from_slice(
            &part
                .bytes()
                .await
                .map_err(reqwest::Error::without_url)
                .unwrap(),
        );
    }
    std::fs::write(output, bytes).unwrap();
}

async fn first_segment(
    worker: &Harness,
    body: Value,
    output: &Path,
    expected_start_ms: i64,
) -> String {
    let session = worker.post("/api/v1/playback/session", body).await;
    assert_eq!(session["delivery"], "worker_hls");
    assert!(session["duration_ms"].as_i64().unwrap().abs_diff(6000) < 50);
    let start_ms = session["stream_start_ms"].as_i64().unwrap();
    assert!(
        start_ms.abs_diff(expected_start_ms) <= 25,
        "HLS started at {start_ms}, expected {expected_start_ms}"
    );
    let base = format!(
        "{}/api/v1/transcode/{}",
        worker.base,
        session["session_id"].as_str().unwrap()
    );
    download_segment(&worker.http, &base, Some(&worker.token), output).await;
    worker
        .http
        .delete(base)
        .bearer_auth(&worker.token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    session["decision_reason"].as_str().unwrap().to_owned()
}

fn check_audio(path: &Path, expected_hz: usize) {
    check_streams(path, expected_hz, "h264\naac");
}

fn check_channels(path: &Path, channels: usize) {
    let actual = run(Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            "a:0",
            "-show_entries",
            "stream=channels",
            "-of",
            "csv=p=0",
        ])
        .arg(path));
    assert_eq!(
        String::from_utf8(actual).unwrap().trim(),
        channels.to_string()
    );
}

fn check_streams(path: &Path, expected_hz: usize, expected_codecs: &str) {
    let codecs = run(Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-show_entries",
            "stream=codec_name",
            "-of",
            "csv=p=0",
        ])
        .arg(path));
    assert_eq!(String::from_utf8(codecs).unwrap().trim(), expected_codecs);
    let pcm = run(Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-xerror", "-i"])
        .arg(path)
        .args([
            "-map", "0:a:0", "-ss", "0.25", "-t", "1", "-ac", "1", "-ar", "48000", "-f", "s16le",
            "-",
        ]));
    assert_eq!(pcm.len(), 96_000);
    let samples: Vec<_> = pcm
        .chunks_exact(2)
        .map(|pair| i16::from_le_bytes([pair[0], pair[1]]))
        .collect();
    let hz = samples
        .windows(2)
        .filter(|pair| pair[0] <= 0 && pair[1] > 0)
        .count();
    assert!(
        hz.abs_diff(expected_hz) <= 2,
        "decoded {hz} Hz, expected {expected_hz} Hz"
    );
}

fn first_packet(path: &Path, stream: &str) -> String {
    let packets = run(Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            stream,
            "-show_entries",
            "packet=data_hash",
        ])
        .args(["-show_data_hash", "sha256", "-of", "json"])
        .arg(path));
    let data: Value = serde_json::from_slice(&packets).unwrap();
    let hash = data["packets"][0]["data_hash"].as_str().unwrap();
    assert!(hash.starts_with("SHA256:"));
    hash.to_owned()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn selected_soundtrack_survives_remux_audio_conversion_and_video_encoding() {
    let media = tempfile::tempdir().unwrap();
    let scratch = tempfile::tempdir().unwrap();
    let output = scratch.path().join("first.mp4");
    let mixed = "Mixed Tracks (2022).mkv";
    let compatible = "Two Languages (2023).mp4";
    let lossless = "Surround Sound (2024).mkv";
    movie(&media.path().join(mixed), "flac", false);
    movie(&media.path().join(compatible), "aac", false);
    movie(&media.path().join(lossless), "truehd", false);
    let worker = Harness::start(media.path(), None).await;
    worker.scan().await;
    let (item, file) = probed(&worker, mixed).await;
    assert_eq!(
        file["audio_streams"],
        json!([
            {"index": 1, "codec":"aac", "channels":1, "language":"eng", "title":null, "is_default":true},
            {"index": 2, "codec":"flac", "channels":1, "language":"fra", "title":"Commentary", "is_default":false}
        ])
    );
    let alternate = request(&item, &file, Some(2));
    let reason = first_segment(&worker, alternate.clone(), &output, 0).await;
    check_audio(&output, 880);
    assert!(reason.contains("flac"), "{reason}");
    assert_eq!(
        first_packet(&output, "v:0"),
        first_packet(&media.path().join(mixed), "v:0")
    );

    let mut fallback = alternate.clone();
    fallback["capabilities"]["audio_codecs"] = json!(["opus"]);
    let reason = first_segment(&worker, fallback.clone(), &output, 0).await;
    assert!(reason.contains("Opus"), "{reason}");
    check_streams(&output, 880, "h264\nopus");
    assert_eq!(
        first_packet(&output, "v:0"),
        first_packet(&media.path().join(mixed), "v:0")
    );
    fallback["capabilities"]["video_codecs"] = json!(["vp9"]);
    let reason = first_segment(&worker, fallback, &output, 0).await;
    assert!(reason.contains("VP9, Opus"), "{reason}");
    check_streams(&output, 880, "vp9\nopus");

    let reason = first_segment(&worker, request(&item, &file, None), &output, 0).await;
    assert!(reason.contains("remux"), "{reason}");
    check_audio(&output, 440);

    let mut seek = alternate.clone();
    seek["start_position_ms"] = json!(2_750);
    first_segment(&worker, seek, &output, 2_000).await;
    check_audio(&output, 880);
    let starts = run(Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-show_entries",
            "stream=start_time",
            "-of",
            "csv=p=0",
        ])
        .arg(&output));
    let starts: Vec<f64> = std::str::from_utf8(&starts)
        .unwrap()
        .lines()
        .map(|line| line.parse().unwrap())
        .collect();
    assert_eq!(starts.len(), 2);
    assert!(
        (starts[0] - starts[1]).abs() < 0.05,
        "video/audio start: {starts:?}"
    );

    let mut limited = alternate;
    limited["capabilities"]["max_bitrate_bps"] = json!(160_000);
    limited["start_position_ms"] = json!(2_000);
    let reason = first_segment(&worker, limited, &output, 2_000).await;
    assert!(reason.contains("bitrate cap"), "{reason}");
    check_audio(&output, 880);

    for invalid in [-1, 0, 3] {
        let response = worker
            .http
            .post(format!("{}/api/v1/playback/session", worker.base))
            .bearer_auth(&worker.token)
            .json(&request(&item, &file, Some(invalid)))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 400, "invalid audio stream {invalid}");
    }

    let (item, file) = probed(&worker, lossless).await;
    let mut native = request(&item, &file, Some(2));
    native["capabilities"]["audio_codecs"] = json!(["aac", "truehd"]);
    native["capabilities"]["containers"] = json!(["mkv"]);
    let mut selectable = native.clone();
    selectable["capabilities"]["supports_audio_track_selection"] = json!(true);
    let direct = worker
        .post("/api/v1/playback/session", selectable.clone())
        .await;
    assert_eq!(direct["delivery"], "worker_stream");
    selectable["capabilities"]["max_bitrate_bps"] = json!(160_000);
    first_segment(&worker, selectable, &output, 0).await;
    check_audio(&output, 880);
    let reason = first_segment(&worker, native, &output, 0).await;
    assert!(reason.contains("truehd"), "{reason}");
    check_audio(&output, 880);
    assert_eq!(
        first_packet(&output, "v:0"),
        first_packet(&media.path().join(lossless), "v:0")
    );

    let (item, file) = probed(&worker, compatible).await;
    sqlx::query("UPDATE media_items SET duration_ms = 42000 WHERE id = $1::text::uuid")
        .bind(item.as_str().unwrap())
        .execute(worker.worker.state.db.pool())
        .await
        .unwrap();
    let direct = worker
        .post("/api/v1/playback/session", request(&item, &file, None))
        .await;
    assert_eq!(direct["delivery"], "worker_stream");
    assert_eq!(direct["duration_ms"], 6000);
    let reason = first_segment(&worker, request(&item, &file, Some(2)), &output, 0).await;
    assert!(reason.contains("remux"), "{reason}");
    check_audio(&output, 880);
    assert_eq!(
        first_packet(&output, "v:0"),
        first_packet(&media.path().join(compatible), "v:0")
    );
    assert_eq!(
        first_packet(&output, "a:0"),
        first_packet(&media.path().join(compatible), "a:1")
    );
    let mut seek = request(&item, &file, Some(2));
    seek["start_position_ms"] = json!(2_750);
    first_segment(&worker, seek, &output, 2_000).await;
    check_audio(&output, 880);
    worker.worker.shutdown().await;
}

async fn omit_channel_count(worker: &Harness, file: &Value) {
    let layout: String = sqlx::query_scalar(
        "UPDATE media_files SET probe_data = probe_data #- '{streams,2,channels}'
         WHERE id = $1 RETURNING probe_data #>> '{streams,2,channel_layout}'",
    )
    .bind(serde_json::from_value::<uuid::Uuid>(file["id"].clone()).unwrap())
    .fetch_one(worker.worker.state.db.pool())
    .await
    .unwrap();
    assert!(matches!(layout.as_str(), "5.1" | "5.1(side)"), "{layout}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn channel_limit_downmixes_the_selected_track_without_reencoding_compatible_video() {
    let media = tempfile::tempdir().unwrap();
    let scratch = tempfile::tempdir().unwrap();
    let name = "Cinema Mix (2026).mp4";
    let input = media.path().join(name);
    let output = scratch.path().join("first.mp4");
    movie_with_track(&input, "aac", false, CENTER);
    let worker = Harness::start(media.path(), None).await;
    worker.scan().await;
    let (item, file) = probed(&worker, name).await;
    assert_eq!(file["audio_streams"][1]["channels"], 6);
    let mut body = request(&item, &file, None);
    body["capabilities"]["max_audio_channels"] = json!(0);
    let invalid = worker
        .http
        .post(format!("{}/api/v1/playback/session", worker.base))
        .bearer_auth(&worker.token)
        .json(&body)
        .send()
        .await
        .unwrap();
    assert_eq!(invalid.status(), 400);
    body["capabilities"]["max_audio_channels"] = json!(2);
    let direct = worker.post("/api/v1/playback/session", body.clone()).await;
    assert_eq!(direct["delivery"], "worker_stream");
    body["audio_stream_index"] = json!(2);
    body["start_position_ms"] = json!(2750);
    let mut selectable = body.clone();
    selectable["capabilities"]["supports_audio_track_selection"] = json!(true);
    first_segment(&worker, selectable, &output, 2000).await;
    check_channels(&output, 2);
    check_audio(&output, 880);
    let reason = first_segment(&worker, body.clone(), &output, 2000).await;
    check_channels(&output, 2);
    check_audio(&output, 880);
    assert!(
        reason.contains("6 channels") && reason.contains("stereo"),
        "{reason}"
    );
    let video_hash = first_packet(&output, "v:0");
    omit_channel_count(&worker, &file).await;
    first_segment(&worker, body.clone(), &output, 2000).await;
    check_channels(&output, 2);
    check_audio(&output, 880);
    assert_eq!(video_hash, first_packet(&output, "v:0"));
    let (_, refreshed) = probed(&worker, name).await;
    assert_eq!(refreshed["audio_streams"][1]["channels"], 6);
    body["capabilities"]["max_audio_channels"] = json!(6);
    let reason = first_segment(&worker, body.clone(), &output, 2000).await;
    assert!(reason.contains("remux"), "{reason}");
    check_channels(&output, 6);
    assert_eq!(video_hash, first_packet(&output, "v:0"));
    body["capabilities"]["max_audio_channels"] = json!(1);
    body["capabilities"]["audio_codecs"] = json!(["opus"]);
    first_segment(&worker, body.clone(), &output, 2000).await;
    check_channels(&output, 1);
    check_streams(&output, 880, "h264\nopus");
    body["capabilities"]["max_bitrate_bps"] = json!(160_000);
    let reason = first_segment(&worker, body, &output, 2750).await;
    assert!(
        reason.contains("bitrate cap") && reason.contains("mono"),
        "{reason}"
    );
    check_channels(&output, 1);
    check_streams(&output, 880, "h264\nopus");
    worker.worker.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn encrypted_s3_respects_a_later_default_and_maps_an_explicit_alternate() {
    let Ok(endpoint) = std::env::var("PRISM_TEST_MINIO_ENDPOINT") else {
        eprintln!("PRISM_TEST_MINIO_ENDPOINT unset: skipping encrypted S3 audio selection");
        return;
    };
    let media = tempfile::tempdir().unwrap();
    let scratch = tempfile::tempdir().unwrap();
    let name = "Second Soundtrack (2024).mp4";
    let input = scratch.path().join(name);
    let output = scratch.path().join("first.mp4");
    movie_with_track(&input, "aac", true, CENTER);
    let worker = Harness::start(media.path(), None).await;
    let source = common::encrypted_minio_source(&worker, &endpoint, "prism-tracks", "movies").await;
    common::upload_encrypted(
        &worker,
        &source["id"],
        name,
        &std::fs::read(&input).unwrap(),
    )
    .await;
    let (item, file) = probed(&worker, name).await;
    assert_eq!(file["audio_streams"][0]["is_default"], false);
    assert_eq!(file["audio_streams"][1]["is_default"], true);
    let mut automatic = request(&item, &file, None);
    let direct = worker
        .post("/api/v1/playback/session", automatic.clone())
        .await;
    assert_eq!(direct["delivery"], "s3_direct");
    assert!(direct["decryption"].is_object());
    let mut stereo = automatic.clone();
    stereo["capabilities"]["max_audio_channels"] = json!(2);
    first_segment(&worker, stereo.clone(), &output, 0).await;
    check_channels(&output, 2);
    check_audio(&output, 880);
    assert_eq!(first_packet(&input, "v:0"), first_packet(&output, "v:0"));
    omit_channel_count(&worker, &file).await;
    first_segment(&worker, stereo.clone(), &output, 0).await;
    check_channels(&output, 2);
    check_audio(&output, 880);
    assert_eq!(first_packet(&input, "v:0"), first_packet(&output, "v:0"));
    sqlx::query(
        "UPDATE media_files SET channels = NULL, probe_data = probe_data #- '{streams,2,channel_layout}'
         WHERE id = $1",
    )
    .bind(serde_json::from_value::<uuid::Uuid>(file["id"].clone()).unwrap())
    .execute(worker.worker.state.db.pool())
    .await
    .unwrap();
    let unknown = worker.post("/api/v1/playback/session", stereo).await;
    assert_eq!(unknown["delivery"], "s3_direct");
    assert!(unknown["decryption"].is_object());
    automatic["capabilities"]["containers"] = json!(["webm"]);
    first_segment(&worker, automatic, &output, 0).await;
    check_channels(&output, 6);
    check_audio(&output, 880);
    first_segment(&worker, request(&item, &file, Some(1)), &output, 0).await;
    check_audio(&output, 440);
    let mut selectable = request(&item, &file, Some(1));
    selectable["capabilities"]["supports_audio_track_selection"] = json!(true);
    let alternate = worker.post("/api/v1/playback/session", selectable).await;
    assert_eq!(alternate["delivery"], "s3_direct");
    assert!(alternate["decryption"].is_object());
    let cast = worker
        .post(
            "/api/v1/cast/links",
            json!({
                "item_id": item, "media_file_id": file["id"], "audio_stream_index": 1,
                "receiver": "chromecast", "custom_receiver": true
            }),
        )
        .await;
    assert_eq!(cast["direct"], false);
    let base = cast["url"]
        .as_str()
        .unwrap()
        .strip_suffix("/index.m3u8")
        .unwrap();
    download_segment(&worker.http, base, None, &output).await;
    check_audio(&output, 440);
    worker
        .http
        .delete(format!(
            "{}/api/v1/cast/links/{}",
            worker.base,
            cast["id"].as_str().unwrap()
        ))
        .bearer_auth(&worker.token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    worker.worker.shutdown().await;
}
