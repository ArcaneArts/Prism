mod common;

use std::process::Command;
use std::time::Duration;

use common::Harness;
use prism_protocol::{CastLinkResponse, OfflinePlanResponse, PlaybackSessionResponse};
use reqwest::{StatusCode, Url};
use serde_json::{json, Value};
use tokio::time::{sleep, timeout};
use uuid::Uuid;

const PLAN: &str = "/api/v1/offline/plan?device_id=tablet";
const SUBTITLE: &str = "WEBVTT\n\n00:00.000 --> 00:00.900\nIn orbit.\n";

async fn movie(worker: &Harness, library: Uuid) -> (Uuid, Uuid) {
    timeout(Duration::from_secs(30), async {
        loop {
            let rows: Vec<(Uuid, Uuid)> = sqlx::query_as(
                "SELECT mi.id, mf.id FROM media_items mi JOIN media_files mf ON mf.item_id = mi.id
                 WHERE mi.library_id = $1 AND mi.item_kind = 'movie' AND mf.role = 'primary'
                   AND mf.video_codec = 'h264'",
            )
            .bind(library)
            .fetch_all(worker.worker.state.db.pool())
            .await
            .unwrap();
            if !rows.is_empty() {
                assert_eq!(rows.len(), 1);
                return rows[0];
            }
            sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("the shared movie was not filed")
}

async fn plan_movies(worker: &Harness, items: [Uuid; 2]) {
    let playlist = worker
        .post(
            "/api/v1/playlists",
            json!({"name":"Travel", "kind":"manual"}),
        )
        .await;
    let target = playlist["playlist"]["id"].as_str().unwrap();
    worker
        .post(
            &format!("/api/v1/playlists/{target}/items"),
            json!({"item_ids":items}),
        )
        .await;
    worker
        .put(
            "/api/v1/offline/devices/tablet",
            json!({"device_name":"Tablet", "platform":"desktop"}),
        )
        .await;
    worker
        .post(
            "/api/v1/offline/devices/tablet/rules",
            json!({"kind":"playlist", "target_id":target, "item_count":2}),
        )
        .await;
}

async fn open(worker: &Harness, item: Uuid, container: &str) -> PlaybackSessionResponse {
    serde_json::from_value(
        worker
            .post(
                "/api/v1/playback/session",
                json!({
                    "item_id":item, "capabilities":{"video_codecs":["h264"], "audio_codecs":["aac"],
                    "containers":[container], "supports_s3_direct_decrypt":false}
                }),
            )
            .await,
    )
    .unwrap()
}

async fn range(worker: &Harness, path: &str) -> (StatusCode, Vec<u8>) {
    let response = worker
        .http
        .get(format!("{}{path}", worker.base))
        .bearer_auth(&worker.token)
        .header("Range", "bytes=4-67")
        .send()
        .await
        .unwrap();
    (response.status(), response.bytes().await.unwrap().to_vec())
}

async fn assert_assets(
    worker: &Harness,
    playlist: &str,
    subtitle: &str,
    cast: bool,
    expected: StatusCode,
) {
    let base = Url::parse(&worker.base).unwrap();
    let manifest = base.join(playlist).unwrap();
    assert!(manifest.path().ends_with("/index.m3u8"));
    for (asset, url) in [
        ("playlist", manifest.clone()),
        ("init", manifest.join("init.mp4").unwrap()),
        ("segment", manifest.join("seg_00000.m4s").unwrap()),
        ("subtitle", base.join(subtitle).unwrap()),
    ] {
        let request = worker.http.get(url);
        let request = if cast {
            request
        } else {
            request.bearer_auth(&worker.token)
        };
        let response = request
            .send()
            .await
            .map_err(reqwest::Error::without_url)
            .unwrap();
        assert_eq!(response.status(), expected, "{asset}, cast={cast}");
        if expected == StatusCode::OK {
            let data = response
                .bytes()
                .await
                .map_err(reqwest::Error::without_url)
                .unwrap();
            assert!(!data.is_empty());
            if asset == "subtitle" {
                assert_eq!(data, SUBTITLE);
            }
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn detaching_one_library_stops_existing_links_without_losing_the_shared_movie() {
    let media = tempfile::tempdir().unwrap();
    let worker = Harness::start(media.path(), None).await;
    let other = worker
        .post(
            "/api/v1/admin/libraries",
            json!({
                "name":"Other", "content_type":"mixed", "sources":worker.library.sources
            }),
        )
        .await;
    let other_id = serde_json::from_value(other["id"].clone()).unwrap();
    let fixture = tempfile::tempdir().unwrap();
    let name = "Orbit Run (2024).mkv";
    let source = fixture.path().join(name);
    assert!(Command::new("ffmpeg")
        .args([
            "-nostdin",
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=160x90:rate=24:duration=3",
            "-f",
            "lavfi",
            "-i",
            "sine=duration=3",
            "-c:v",
            "libx264",
            "-c:a",
            "aac"
        ])
        .arg(&source)
        .status()
        .unwrap()
        .success());
    let original = std::fs::read(&source).unwrap();
    let sidecar = media.path().join("Orbit Run (2024).en.vtt");
    std::fs::write(&sidecar, SUBTITLE).unwrap();
    std::fs::rename(source, media.path().join(name)).unwrap();
    worker.scan().await;
    let (first, file) = movie(&worker, worker.library.id).await;
    let (second, sibling) = movie(&worker, other_id).await;
    assert_ne!(first, second);
    assert_ne!(file, sibling);
    plan_movies(&worker, [first, second]).await;
    let before: OfflinePlanResponse = worker.get(PLAN).await;
    assert_eq!(before.files.len(), 2);
    assert_eq!(before.files[0].media_file_id, file);
    assert_eq!(before.files[1].media_file_id, sibling);
    worker
        .put(
            &format!("/api/v1/progress/{first}"),
            json!({"position_ms":1000, "percent_complete":0.33}),
        )
        .await;
    let first_url = open(&worker, first, "mkv").await.stream_url;
    let other_url = open(&worker, second, "mkv").await.stream_url;
    let expected = (StatusCode::PARTIAL_CONTENT, original[4..68].to_vec());
    assert_eq!(range(&worker, &first_url).await, expected);
    assert_eq!(range(&worker, &other_url).await, expected);
    let player = open(&worker, first, "mp4").await;
    let receiver: CastLinkResponse = serde_json::from_value(
        worker
            .post(
                "/api/v1/cast/links",
                json!({"item_id":first, "receiver":"chromecast"}),
            )
            .await,
    )
    .unwrap();
    let player_assets = |expected| {
        assert_assets(
            &worker,
            &player.stream_url,
            &player.subtitles[0].url,
            false,
            expected,
        )
    };
    let receiver_assets = |expected| {
        assert_assets(
            &worker,
            &receiver.url,
            &receiver.subtitles[0].url,
            true,
            expected,
        )
    };
    player_assets(StatusCode::OK).await;
    receiver_assets(StatusCode::OK).await;

    let sources = format!("/api/v1/admin/libraries/{}/sources", worker.library.id);
    worker.put(&sources, json!({"sources":[]})).await;
    assert_eq!(range(&worker, &first_url).await.0, StatusCode::NOT_FOUND);
    player_assets(StatusCode::NOT_FOUND).await;
    receiver_assets(StatusCode::UNAUTHORIZED).await;
    let path = format!("/api/v1/items/{first}");
    let detail: Value = worker.get(&path).await;
    assert!(detail["files"].as_array().unwrap().is_empty());
    let plan: OfflinePlanResponse = worker.get(PLAN).await;
    assert_eq!(plan.files.len(), 1);
    assert_eq!(plan.files[0].media_file_id, sibling);
    assert_eq!(plan.skipped.len(), 1);
    assert_eq!(plan.skipped[0].item_id, first);
    assert_eq!(plan.skipped[0].reason, "no_file");
    assert_eq!(range(&worker, &other_url).await, expected);
    assert_eq!(open(&worker, second, "mkv").await.media_file_id, sibling);

    worker
        .put(&sources, json!({"sources":worker.library.sources}))
        .await;
    worker.scan().await;
    worker.scan().await;
    assert_eq!(movie(&worker, worker.library.id).await, (first, file));
    assert_eq!(movie(&worker, other_id).await, (second, sibling));
    let counts: (i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM source_objects), (SELECT count(*) FROM media_files)",
    )
    .fetch_one(worker.worker.state.db.pool())
    .await
    .unwrap();
    assert_eq!(counts, (2, 4));
    let restored: Value = worker.get(&path).await;
    assert_eq!(restored["summary"]["progress"]["position_ms"], 1000);
    assert_eq!(restored["files"].as_array().unwrap().len(), 2);
    let fresh = open(&worker, first, "mkv").await;
    assert_eq!(fresh.media_file_id, file);
    assert_eq!(range(&worker, &fresh.stream_url).await, expected);
    assert_eq!(std::fs::read(media.path().join(name)).unwrap(), original);
    assert_eq!(std::fs::read_to_string(sidecar).unwrap(), SUBTITLE);
    worker.worker.shutdown().await;
}
