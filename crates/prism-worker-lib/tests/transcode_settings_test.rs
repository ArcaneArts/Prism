mod common;
#[path = "transcode_settings/populated_upgrade.rs"]
mod populated_upgrade;

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use common::Harness;
use prism_core::DetectedKind;
use prism_db::repos::catalog;
use prism_worker_lib::PrismWorkerHandle;
use reqwest::{Method, StatusCode};
use serde_json::{json, Value};
use tokio::time::{sleep, timeout};
use uuid::Uuid;

const SETTINGS: &str = "/api/v1/admin/settings/transcode";

fn settings(jobs: u32, seconds: u32) -> Value {
    json!({"max_concurrent_transcodes":jobs, "hls_segment_duration_secs":seconds,
        "idle_timeout_minutes":15, "temp_cache_max_mb":4096, "max_output_mib":0, "hw_accel_preference":"auto",
        "encoder_preferences":["auto", "software", "prefer_videotoolbox", "prefer_nvenc", "prefer_qsv", "prefer_vaapi", "prefer_amf"]})
}

async fn restart(mut worker: Harness) -> Harness {
    let config = (*worker.worker.state.config).clone();
    worker.worker.shutdown().await;
    worker.worker = PrismWorkerHandle::start(config, None).await.unwrap();
    worker.base = format!("http://{}", worker.worker.local_addr);
    worker
}

async fn fixture(worker: &Harness, path: &Path) -> Uuid {
    let pool = worker.worker.state.db.pool();
    let name = path.file_name().unwrap().to_str().unwrap();
    let (object, _) = catalog::upsert_discovered_object(
        pool,
        worker.source.id,
        name,
        name,
        name,
        path.metadata().unwrap().len() as i64,
        None,
        None,
        DetectedKind::Video,
    )
    .await
    .unwrap();
    let (item, file, _) = catalog::ensure_pending_item_for_object(pool, worker.library.id, &object)
        .await
        .unwrap();
    sqlx::query("UPDATE media_files SET container = 'mp4', video_codec = 'mpeg4', audio_codec = 'aac' WHERE id = $1")
        .bind(file).execute(pool).await.unwrap();
    item
}

async fn movie(worker: &Harness, dir: &Path) -> Uuid {
    let path = dir.join("film.mp4");
    write_movie(&path);
    fixture(worker, &path).await
}

fn write_movie(path: &Path) {
    assert!(Command::new("ffmpeg")
        .args([
            "-nostdin",
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=160x90:rate=24:duration=12",
            "-f",
            "lavfi",
            "-i",
            "sine=duration=12",
            "-c:v",
            "mpeg4",
            "-c:a",
            "aac"
        ])
        .arg(path)
        .status()
        .unwrap()
        .success());
}

fn play(worker: &Harness, item: Uuid, codec: &str) -> reqwest::RequestBuilder {
    worker
        .http
        .post(format!("{}/api/v1/playback/session", worker.base))
        .bearer_auth(&worker.token)
        .json(&json!({
            "item_id":item, "capabilities": {"containers":["mp4"], "video_codecs":[codec],
            "audio_codecs":["aac"], "supports_s3_direct_decrypt":false}
        }))
}

fn cast(worker: &Harness, item: Uuid) -> reqwest::RequestBuilder {
    worker
        .http
        .post(format!("{}/api/v1/cast/links", worker.base))
        .bearer_auth(&worker.token)
        .json(&json!({"item_id":item,"receiver":"chromecast"}))
}

async fn check_output(worker: &Harness, request: reqwest::RequestBuilder, seconds: u32) -> Value {
    verify_hls(&worker.http, &worker.base, &worker.token, request, seconds).await
}

async fn verify_hls(
    http: &reqwest::Client,
    base: &str,
    token: &str,
    request: reqwest::RequestBuilder,
    seconds: u32,
) -> Value {
    let response = request.send().await.unwrap().error_for_status().unwrap();
    let result: Value = response.json().await.unwrap();
    let (url, signed) = match result["stream_url"].as_str() {
        Some(path) => (format!("{base}{path}"), false),
        None => (result["url"].as_str().unwrap().to_owned(), true),
    };
    let url = url::Url::parse(&url).unwrap();
    assert!(url.path().ends_with("/index.m3u8"));
    let fetch = |name: &str| {
        let request = http.get(url.join(name).unwrap());
        if signed {
            request
        } else {
            request.bearer_auth(token)
        }
    };
    let playlist = timeout(Duration::from_secs(120), async {
        loop {
            let manifest = fetch("index.m3u8")
                .send()
                .await
                .unwrap()
                .error_for_status()
                .map_err(reqwest::Error::without_url)
                .unwrap()
                .text()
                .await
                .unwrap();
            if manifest.contains("#EXT-X-ENDLIST") {
                break manifest;
            }
            sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    let lengths: Vec<f64> = playlist
        .lines()
        .filter_map(|line| line.strip_prefix("#EXTINF:"))
        .map(|entry| entry.split_once(',').unwrap().0.parse().unwrap())
        .collect();
    eprintln!(
        "{} output: {lengths:?}",
        if signed { "Cast" } else { "player" }
    );
    assert_eq!(lengths, vec![seconds as f64; (12 / seconds) as usize]);
    assert!(playlist.contains("#EXT-X-INDEPENDENT-SEGMENTS"));
    let scratch = tempfile::tempdir().unwrap();
    for name in
        std::iter::once("init.mp4").chain(playlist.lines().filter(|name| name.ends_with(".m4s")))
    {
        let bytes = fetch(name)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .map_err(reqwest::Error::without_url)
            .unwrap()
            .bytes()
            .await
            .unwrap();
        std::fs::write(scratch.path().join(name), bytes).unwrap();
    }
    let index = scratch.path().join("index.m3u8");
    std::fs::write(&index, playlist).unwrap();
    assert!(Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-xerror", "-i"])
        .arg(index)
        .args(["-map", "0:v", "-map", "0:a", "-f", "null", "-"])
        .status()
        .unwrap()
        .success());
    result
}

async fn with_saved_settings(dir: &Path) -> Harness {
    let worker = Harness::start(dir, None).await;
    sqlx::query("UPDATE worker_config SET transcode_settings = $1 WHERE id = 1")
        .bind(
            json!({"hls_segment_duration_secs":2, "max_concurrent_transcodes":1, "reserved":true}),
        )
        .execute(worker.worker.state.db.pool())
        .await
        .unwrap();
    restart(worker).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn saved_settings_apply_to_player_and_cast_after_restart() {
    let dir = tempfile::tempdir().unwrap();
    let worker = with_saved_settings(dir.path()).await;
    let item = movie(&worker, dir.path()).await;
    check_output(&worker, play(&worker, item, "h264"), 2).await;
    check_output(&worker, cast(&worker, item), 2).await;
    assert_eq!(worker.get::<Value>(SETTINGS).await, settings(1, 2));
    let reset: Value = worker
        .http
        .delete(format!("{}{SETTINGS}", worker.base))
        .bearer_auth(&worker.token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(reset, settings(2, 4));
    let stored: Value =
        sqlx::query_scalar("SELECT transcode_settings FROM worker_config WHERE id = 1")
            .fetch_one(worker.worker.state.db.pool())
            .await
            .unwrap();
    assert_eq!(stored, json!({"reserved":true}));
    check_output(&worker, play(&worker, item, "h264"), 4).await;
    let mut next = settings(1, 6);
    next["hw_accel_preference"] = json!("software");
    next["max_output_mib"] = json!(16);
    assert_eq!(worker.put(SETTINGS, next.clone()).await, next);
    check_output(&worker, cast(&worker, item), 6).await;
    let worker = restart(worker).await;
    assert_eq!(worker.get::<Value>(SETTINGS).await, next);
    let player = check_output(&worker, play(&worker, item, "h264"), 6).await;
    let reason = player["decision_reason"].as_str().unwrap();
    assert!(reason.contains("software (libx264)"), "{reason}");
    worker.worker.shutdown().await;
}

#[tokio::test]
async fn older_admin_clients_preserve_optional_transcode_settings() {
    let dir = tempfile::tempdir().unwrap();
    let worker = with_saved_settings(dir.path()).await;
    let mut changed = settings(1, 2);
    changed["idle_timeout_minutes"] = json!(1);
    changed["temp_cache_max_mb"] = json!(1);
    changed["max_output_mib"] = json!(8);
    changed["hw_accel_preference"] = json!("software");
    assert_eq!(worker.put(SETTINGS, changed.clone()).await, changed);
    changed["hw_accel_preference"] = json!("prefer_qsv");
    let mut echoed = changed.clone();
    echoed["encoder_preferences"] = json!(["auto"]);
    assert_eq!(worker.put(SETTINGS, echoed).await, changed);
    let stored: Value =
        sqlx::query_scalar("SELECT transcode_settings FROM worker_config WHERE id = 1")
            .fetch_one(worker.worker.state.db.pool())
            .await
            .unwrap();
    assert_eq!(stored["hw_accel_preference"], "prefer_qsv");
    assert!(stored.get("encoder_preferences").is_none());
    let worker = restart(worker).await;
    assert_eq!(worker.get::<Value>(SETTINGS).await, changed);
    let legacy = json!({"max_concurrent_transcodes":2, "hls_segment_duration_secs":6});
    changed["max_concurrent_transcodes"] = json!(2);
    changed["hls_segment_duration_secs"] = json!(6);
    assert_eq!(worker.put(SETTINGS, legacy).await, changed);
    let mut previous = changed.clone();
    previous["temp_cache_max_mb"] = Value::Null;
    previous["max_output_mib"] = Value::Null;
    previous["hw_accel_preference"] = Value::Null;
    assert_eq!(worker.put(SETTINGS, previous).await, changed);
    assert_eq!(worker.get::<Value>(SETTINGS).await, changed);
    worker.worker.shutdown().await;
}

#[tokio::test]
async fn settings_reject_bad_values_members_and_secondary_profiles() {
    let dir = tempfile::tempdir().unwrap();
    let worker = Harness::start(dir.path(), None).await;
    let url = format!("{}{SETTINGS}", worker.base);
    assert_eq!(worker.get::<Value>(SETTINGS).await, settings(2, 4));
    for invalid in [
        settings(0, 4),
        settings(33, 4),
        settings(1, 1),
        settings(1, 9),
        json!({"max_concurrent_transcodes":1, "hls_segment_duration_secs":4, "idle_timeout_minutes":0}),
        json!({"max_concurrent_transcodes":1, "hls_segment_duration_secs":4, "idle_timeout_minutes":121}),
        json!({"max_concurrent_transcodes":1, "hls_segment_duration_secs":4, "idle_timeout_minutes":1.5}),
        json!({"max_concurrent_transcodes":1, "hls_segment_duration_secs":4, "temp_cache_max_mb":0}),
        json!({"max_concurrent_transcodes":1, "hls_segment_duration_secs":4, "temp_cache_max_mb":1048577}),
        json!({"max_concurrent_transcodes":1, "hls_segment_duration_secs":4, "temp_cache_max_mb":1.5}),
        json!({"max_concurrent_transcodes":1, "hls_segment_duration_secs":4, "max_output_mib":-1}),
        json!({"max_concurrent_transcodes":1, "hls_segment_duration_secs":4, "max_output_mib":1048577}),
        json!({"max_concurrent_transcodes":1, "hls_segment_duration_secs":4, "max_output_mib":1.5}),
        json!({"max_concurrent_transcodes":1}),
        json!({"max_concurrent_transcodes":1.5, "hls_segment_duration_secs":4}),
        json!({"max_concurrent_transcodes":1, "hls_segment_duration_secs":4, "encoder":"auto"}),
        json!({"max_concurrent_transcodes":1, "hls_segment_duration_secs":4, "hw_accel_preference":"unknown"}),
        json!({"max_concurrent_transcodes":1, "hls_segment_duration_secs":4, "hw_accel_preference":"nvenc"}),
        json!({"max_concurrent_transcodes":1, "hls_segment_duration_secs":4, "hw_accel_preference":true}),
    ] {
        let status = worker
            .http
            .put(&url)
            .bearer_auth(&worker.token)
            .json(&invalid)
            .send()
            .await
            .unwrap()
            .status();
        assert!(matches!(
            status,
            StatusCode::BAD_REQUEST | StatusCode::UNPROCESSABLE_ENTITY
        ));
    }
    assert_eq!(worker.get::<Value>(SETTINGS).await, settings(2, 4));
    let mut maximum = settings(32, 8);
    maximum["idle_timeout_minutes"] = json!(120);
    maximum["temp_cache_max_mb"] = json!(1_048_576);
    maximum["max_output_mib"] = json!(1_048_576);
    maximum["hw_accel_preference"] = json!("software");
    assert_eq!(worker.put(SETTINGS, maximum.clone()).await, maximum);
    worker
        .post(
            "/api/v1/admin/users",
            json!({"username":"viewer", "display_name":"Viewer",
        "password":"viewer-password", "is_admin":false}),
        )
        .await;
    let member = worker
        .post(
            "/api/v1/auth/login",
            json!({"username":"viewer", "password":"viewer-password",
        "device_name":"Viewer", "device_id":"viewer", "platform":"web"}),
        )
        .await;
    let kids = worker
        .post(
            "/api/v1/me/profiles",
            json!({"name":"Kids", "is_kids":true, "max_content_rating":"PG"}),
        )
        .await;
    worker
        .post(
            "/api/v1/me/profiles/select",
            json!({"profile_id":kids["id"]}),
        )
        .await;
    for token in [member["access_token"].as_str().unwrap(), &worker.token] {
        for method in [Method::GET, Method::PUT, Method::DELETE] {
            let response = worker
                .http
                .request(method, &url)
                .bearer_auth(token)
                .json(&settings(1, 2))
                .send()
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::FORBIDDEN);
        }
    }
    let saved = prism_db::repos::worker::transcode_settings(worker.worker.state.db.pool())
        .await
        .unwrap();
    assert_eq!(saved.max_output_mib, 1_048_576);
    assert_eq!(
        saved.hw_accel_preference,
        prism_core::EncoderPreference::Software
    );
    assert_eq!(
        (
            saved.max_concurrent_transcodes,
            saved.hls_segment_duration_secs,
            saved.idle_timeout_minutes,
            saved.temp_cache_max_mb
        ),
        (32, 8, 120, 1_048_576)
    );
    worker.worker.shutdown().await;
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn player_and_cast_share_running_capacity_but_direct_play_is_free() {
    let dir = tempfile::tempdir().unwrap();
    let worker = with_saved_settings(dir.path()).await;
    let item = movie(&worker, dir.path()).await;
    let pipe = dir.path().join("waiting.mp4");
    assert!(Command::new("mkfifo")
        .arg(&pipe)
        .status()
        .unwrap()
        .success());
    let waiting = fixture(&worker, &pipe).await;
    let pending = tokio::spawn(play(&worker, waiting, "h264").send());
    let manager = &worker.worker.state.transcoder;
    let session = timeout(Duration::from_secs(10), async {
        loop {
            if let Some((id, _)) = manager.active_sessions().await.first() {
                break *id;
            }
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let direct: Value = play(&worker, item, "mpeg4")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(direct["delivery"], "worker_stream");
    let response = cast(&worker, item).send().await.unwrap();
    assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(
        response.json::<Value>().await.unwrap()["code"],
        "rate_limited"
    );
    assert_eq!(std::fs::read_dir(manager.base_dir()).unwrap().count(), 1);
    assert_eq!(worker.put(SETTINGS, settings(2, 3)).await, settings(2, 3));
    check_output(&worker, cast(&worker, item), 3).await;
    assert_eq!(worker.put(SETTINGS, settings(1, 2)).await, settings(1, 2));
    let response = play(&worker, item, "h264").send().await.unwrap();
    assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
    assert!(!pending.is_finished());
    manager.stop_session(session).await;
    assert!(pending.await.unwrap().unwrap().status().is_server_error());
    check_output(&worker, cast(&worker, item), 2).await;
    worker.worker.shutdown().await;
}
