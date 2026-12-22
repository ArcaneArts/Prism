//! Phase 6 Cycle 2: progress, ratings and per-item preferences belong to the profile (the main
//! profile is one too), and a progress write made earlier on its device than the one the worker
//! holds cannot rewind it.

mod common;

use std::path::Path;
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use common::Harness;
use prism_protocol::{
    AuthResponse, MediaItemDetailDto, MediaItemSummaryDto, ProgressDto, WatchHomeResponse,
};
use serde_json::{json, Value};
use uuid::Uuid;

fn make_video(path: &Path) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let out = std::process::Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y"])
        .args(["-f", "lavfi", "-i", "testsrc2=size=160x90:rate=10:duration=1"])
        .args(["-c:v", "libvpx-vp9", "-deadline", "realtime", "-cpu-used", "8"])
        .arg(path)
        .output()
        .unwrap();
    assert!(out.status.success(), "ffmpeg: {}", String::from_utf8_lossy(&out.stderr));
}

async fn call(h: &Harness, method: reqwest::Method, token: &str, path: &str, body: Option<Value>) -> Value {
    let mut req = h.http.request(method.clone(), format!("{}{path}", h.base)).bearer_auth(token);
    if let Some(body) = body {
        req = req.json(&body);
    }
    let res = req.send().await.unwrap();
    let status = res.status();
    let text = res.text().await.unwrap();
    assert!(status.is_success(), "{method} {path}: {status} {text}");
    serde_json::from_str(&text).unwrap_or(Value::Null)
}

async fn progress(h: &Harness, token: &str, item: Uuid, position_ms: i64, at: Option<DateTime<Utc>>) -> ProgressDto {
    let body = json!({"position_ms": position_ms, "percent_complete": 0.3, "playback_rate": null,
                      "completed": null, "selected_audio_stream": null, "selected_subtitle_stream": null,
                      "client_updated_at": at});
    serde_json::from_value(call(h, reqwest::Method::PUT, token, &format!("/api/v1/progress/{item}"), Some(body)).await)
        .unwrap()
}

async fn held(h: &Harness, token: &str, item: Uuid) -> Option<ProgressDto> {
    let detail: MediaItemDetailDto =
        serde_json::from_value(call(h, reqwest::Method::GET, token, &format!("/api/v1/items/{item}"), None).await)
            .unwrap();
    detail.summary.progress
}

async fn continue_watching(h: &Harness, token: &str) -> Vec<String> {
    let home: WatchHomeResponse =
        serde_json::from_value(call(h, reqwest::Method::GET, token, "/api/v1/watch/home", None).await).unwrap();
    home.continue_watching.into_iter().map(|i| i.title).collect()
}

#[tokio::test]
async fn state_is_per_profile_and_the_newest_write_wins() {
    let media = tempfile::tempdir().unwrap();
    for name in ["Alpha (2001)", "Beta (2002)"] {
        make_video(&media.path().join(format!("Movies/{name}/{name}.webm")));
    }
    let h = Harness::start(media.path(), None).await;
    h.scan().await;
    let started = Instant::now();
    let movies = loop {
        let m: Vec<MediaItemSummaryDto> =
            h.get(&format!("/api/v1/libraries/{}/items?kind=movie", h.library.id)).await;
        if m.len() == 2 {
            break m;
        }
        assert!(started.elapsed() < Duration::from_secs(90), "two movies");
        tokio::time::sleep(Duration::from_millis(250)).await;
    };
    let id = |title: &str| movies.iter().find(|m| m.title == title).unwrap().id;
    let (alpha, beta) = (id("Alpha"), id("Beta"));

    // A kids profile (the test movies are unrated, and it allows unrated) on a second session.
    let kids: Value = h
        .post(
            "/api/v1/me/profiles",
            json!({"name": "Kids", "avatar": null, "is_kids": true, "max_content_rating": "PG",
                   "allow_unrated": true, "max_bitrate_bps": null, "pin": null}),
        )
        .await;
    let kids_id: Uuid = kids["id"].as_str().unwrap().parse().unwrap();
    let login: AuthResponse = h
        .http
        .post(format!("{}/api/v1/auth/login", h.base))
        .json(&json!({"username": "admin", "password": "admin-password", "device_id": "tablet",
                      "device_name": "tablet", "platform": "web"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let kid = login.access_token;
    call(&h, reqwest::Method::POST, &kid, "/api/v1/me/profiles/select",
         Some(json!({"profile_id": kids_id, "pin": null}))).await;
    let main = h.token.clone();

    for (token, wrong_key) in [(&kid, login.user.id), (&main, kids_id), (&main, Uuid::new_v4())] {
        let rejected = h.http.put(format!("{}/api/v1/progress/{alpha}", h.base))
            .bearer_auth(token)
            .json(&json!({"position_ms": 14000, "percent_complete": 0.35, "expected_profile_key": wrong_key}))
            .send().await.unwrap();
        assert_eq!(rejected.status(), reqwest::StatusCode::CONFLICT);
        assert_eq!(rejected.json::<Value>().await.unwrap()["code"], "progress_owner_changed");
    }
    assert!(held(&h, &main, alpha).await.is_none());
    assert!(held(&h, &kid, alpha).await.is_none());

    // Progress: each profile's Continue Watching has only its own.
    progress(&h, &main, alpha, 30_000, None).await;
    progress(&h, &kid, beta, 40_000, None).await;
    assert_eq!(continue_watching(&h, &main).await, ["Alpha"]);
    assert_eq!(continue_watching(&h, &kid).await, ["Beta"]);
    assert!(held(&h, &kid, alpha).await.is_none(), "the kids profile never sees the main profile's progress");
    assert_eq!(held(&h, &main, alpha).await.unwrap().position_ms, 30_000);

    // Ratings.
    let rating = |item: Uuid| format!("/api/v1/items/{item}/rating");
    call(&h, reqwest::Method::PUT, &main, &rating(alpha), Some(json!({"rating": 5, "favorite": true}))).await;
    let kid_rating = call(&h, reqwest::Method::GET, &kid, &rating(alpha), None).await;
    assert_eq!((kid_rating["rating"].clone(), kid_rating["favorite"].clone()), (Value::Null, json!(false)));
    call(&h, reqwest::Method::PUT, &kid, &rating(alpha), Some(json!({"rating": 2, "favorite": null}))).await;
    let main_rating = call(&h, reqwest::Method::GET, &main, &rating(alpha), None).await;
    assert_eq!((main_rating["rating"].clone(), main_rating["favorite"].clone()), (json!(5), json!(true)));

    // Per-item preferences (speed, skip silence).
    let prefs = format!("/api/v1/items/{alpha}/prefs");
    call(&h, reqwest::Method::PUT, &main, &prefs, Some(json!({"playback_rate": 1.5, "skip_silence": true}))).await;
    let kid_prefs = call(&h, reqwest::Method::GET, &kid, &prefs, None).await;
    assert_eq!((kid_prefs["playback_rate"].clone(), kid_prefs["skip_silence"].clone()), (Value::Null, json!(false)));
    assert_eq!(call(&h, reqwest::Method::GET, &main, &prefs, None).await["playback_rate"], json!(1.5));

    // Newest wins, by the time on the device. (The writes above had no device time, so they count
    // as made when they arrived.)
    let newer = Utc::now();
    let older = newer - chrono::Duration::minutes(10);
    let kept = progress(&h, &main, alpha, 50_000, Some(newer)).await;
    assert!(!kept.stale);
    assert_eq!(kept.client_updated_at.unwrap().timestamp_millis(), newer.timestamp_millis());
    // The car syncs a position it recorded earlier, offline: the worker keeps the newer one and
    // says so.
    let late = progress(&h, &main, alpha, 20_000, Some(older)).await;
    assert!(late.stale, "an older write is reported stale");
    assert_eq!(late.position_ms, 50_000, "and answered with the newer position");
    assert_eq!(held(&h, &main, alpha).await.unwrap().position_ms, 50_000);
    // A write without a device time counts as now.
    assert!(!progress(&h, &main, alpha, 60_000, None).await.stale);
    // A device clock a day ahead counts as now, so it can't block the writes that follow.
    let ahead = progress(&h, &main, alpha, 70_000, Some(Utc::now() + chrono::Duration::days(1))).await;
    assert!(!ahead.stale);
    assert!(ahead.client_updated_at.unwrap() <= Utc::now() + chrono::Duration::seconds(5));
    tokio::time::sleep(Duration::from_millis(20)).await;
    let after = progress(&h, &main, alpha, 80_000, None).await;
    assert!(!after.stale);
    assert_eq!(held(&h, &main, alpha).await.unwrap().position_ms, 80_000);
    // None of that touched the kids profile.
    assert_eq!(held(&h, &kid, beta).await.unwrap().position_ms, 40_000);

    // Deleting the profile deletes its state.
    call(&h, reqwest::Method::DELETE, &main, &format!("/api/v1/me/profiles/{kids_id}"), None).await;
    let (left,): (i64,) = sqlx::query_as(
        "SELECT (SELECT COUNT(*) FROM playback_progress WHERE profile_id = $1)
              + (SELECT COUNT(*) FROM user_item_ratings WHERE profile_id = $1)",
    )
    .bind(kids_id)
    .fetch_one(h.worker.state.db.pool())
    .await
    .unwrap();
    assert_eq!(left, 0);
    h.worker.shutdown().await;
}
