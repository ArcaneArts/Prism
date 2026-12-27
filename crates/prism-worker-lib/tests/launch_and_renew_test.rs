//! Resume on launch (`/api/v1/me/launch-state`: per profile and device, newest write wins, a new
//! device gets the newest state) and playback link renewal
//! (`POST /api/v1/playback/session/{id}/renew`: a fresh S3 link for the user and profile that
//! opened the session, refused once it's someone else's, gone, revoked or no longer allowed).
//! The S3 part needs `PRISM_TEST_MINIO_ENDPOINT`.

mod common;
#[path = "launch_and_renew/players.rs"]
mod players;

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use chrono::{DateTime, Utc};
use common::Harness;
use prism_crypto::{decrypt_all, PrismCryptFileKey};
use prism_protocol::{AuthResponse, PlaybackSessionResponse, RenewedPlaybackDto};
use reqwest::{Method, StatusCode};
use serde_json::{json, Value};
use tower::ServiceExt;

async fn call(
    h: &Harness,
    method: Method,
    token: &str,
    path: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut req = h
        .http
        .request(method, format!("{}{path}", h.base))
        .bearer_auth(token);
    if let Some(body) = body {
        req = req.json(&body);
    }
    let res = req.send().await.unwrap();
    let status = res.status();
    let text = res.text().await.unwrap();
    (status, serde_json::from_str(&text).unwrap_or(Value::Null))
}

async fn login(h: &Harness, username: &str, password: &str, device: &str) -> String {
    sign_in(h, username, password, device).await.access_token
}

async fn sign_in(worker: &Harness, username: &str, password: &str, device: &str) -> AuthResponse {
    worker
        .http
        .post(format!("{}/api/v1/auth/login", worker.base))
        .json(
            &json!({"username": username, "password": password, "device_id": device,
                      "device_name": device, "platform": "web"}),
        )
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap()
}

/// A second sign-in of the admin, on the kids profile `allow_unrated` decides about.
async fn kids_session(h: &Harness, allow_unrated: bool) -> (String, Value) {
    let kids: Value = h
        .post(
            "/api/v1/me/profiles",
            json!({"name": "Kids", "avatar": null, "is_kids": true, "max_content_rating": "PG",
                   "allow_unrated": allow_unrated, "max_bitrate_bps": null, "pin": null}),
        )
        .await;
    let token = login(h, "admin", "admin-password", "tablet").await;
    let (status, body) = call(
        h,
        Method::POST,
        &token,
        "/api/v1/me/profiles/select",
        Some(json!({"profile_id": kids["id"], "pin": null})),
    )
    .await;
    assert!(status.is_success(), "{status} {body}");
    (token, kids)
}

fn put_body(device: &str, platform: &str, mode: &str, at: DateTime<Utc>) -> Value {
    json!({"device_id": device, "platform": platform, "client_updated_at": at,
           "state": {"v": 1, "mode": mode, "section": "home", "pages": [], "open": null}})
}

async fn launch(h: &Harness, token: &str, device: &str, platform: &str) -> Value {
    let (status, body) = call(
        h,
        Method::GET,
        token,
        &format!("/api/v1/me/launch-state?device_id={device}&platform={platform}"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn launch_state_per_profile_and_device() {
    let media = tempfile::tempdir().unwrap();
    let h = Harness::start(media.path(), None).await;
    let main = h.token.clone();
    let now = Utc::now();
    let put = |token: String, body: Value| {
        let h = &h;
        async move {
            call(
                h,
                Method::PUT,
                &token,
                "/api/v1/me/launch-state",
                Some(body),
            )
            .await
        }
    };

    assert_eq!(
        launch(&h, &main, "laptop", "web").await,
        Value::Null,
        "nothing saved yet"
    );
    let (status, _) = put(main.clone(), put_body("laptop", "web", "listen", now)).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let got = launch(&h, &main, "laptop", "web").await;
    assert_eq!(
        (got["device_id"].as_str(), got["state"]["mode"].as_str()),
        (Some("laptop"), Some("listen"))
    );

    // An older write from the same device is ignored; a newer one replaces it.
    put(
        main.clone(),
        put_body("laptop", "web", "watch", now - chrono::Duration::minutes(5)),
    )
    .await;
    assert_eq!(
        launch(&h, &main, "laptop", "web").await["state"]["mode"],
        "listen"
    );
    put(
        main.clone(),
        put_body("laptop", "web", "read", now + chrono::Duration::seconds(1)),
    )
    .await;
    assert_eq!(
        launch(&h, &main, "laptop", "web").await["state"]["mode"],
        "read"
    );

    // A phone saves later. A fresh browser gets the newest state from its own platform (the
    // laptop's); a fresh phone gets the phone's; each device keeps its own.
    put(
        main.clone(),
        put_body("phone", "ios", "watch", now + chrono::Duration::seconds(2)),
    )
    .await;
    let fresh_browser = launch(&h, &main, "new-browser", "web").await;
    assert_eq!(
        (
            fresh_browser["device_id"].as_str(),
            fresh_browser["state"]["mode"].as_str()
        ),
        (Some("laptop"), Some("read"))
    );
    let fresh_tablet = launch(&h, &main, "new-tablet", "android").await;
    assert_eq!(
        fresh_tablet["device_id"], "phone",
        "no android state: the newest anywhere"
    );
    assert_eq!(
        launch(&h, &main, "laptop", "web").await["state"]["mode"],
        "read"
    );

    // A device clock ahead of the worker's counts as now, so it can't lock out the next write.
    put(
        main.clone(),
        put_body("clock", "web", "watch", now + chrono::Duration::days(30)),
    )
    .await;
    put(
        main.clone(),
        put_body(
            "clock",
            "web",
            "listen",
            Utc::now() + chrono::Duration::seconds(5),
        ),
    )
    .await;
    assert_eq!(
        launch(&h, &main, "clock", "web").await["state"]["mode"],
        "listen"
    );

    // Another profile on the same device has its own.
    let (kid, _) = kids_session(&h, true).await;
    assert_eq!(
        launch(&h, &kid, "laptop", "web").await,
        Value::Null,
        "the kids profile never sees the main profile's state"
    );
    put(kid.clone(), put_body("laptop", "web", "watch", now)).await;
    assert_eq!(
        launch(&h, &kid, "laptop", "web").await["state"]["mode"],
        "watch"
    );
    assert_eq!(
        launch(&h, &main, "laptop", "web").await["state"]["mode"],
        "read"
    );

    // Refused: not an object, too big, no device.
    let mut bad = put_body("laptop", "web", "watch", Utc::now());
    bad["state"] = json!([1, 2, 3]);
    assert_eq!(put(main.clone(), bad).await.0, StatusCode::BAD_REQUEST);
    let mut big = put_body("laptop", "web", "watch", Utc::now());
    big["state"]["pages"] = json!(vec!["x".repeat(1000); 70]);
    let (status, body) = put(main.clone(), big).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(
        put(main.clone(), put_body("", "web", "watch", Utc::now()))
            .await
            .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        launch(&h, &main, "laptop", "web").await["state"]["mode"],
        "read"
    );
    h.worker.shutdown().await;
}

fn make_clip(path: &Path) {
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

async fn wait_filed(h: &Harness, title: &str) -> String {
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
            if d["files"][0]["id"].is_string() {
                return id;
            }
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "{title} was never filed"
        );
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

async fn open_session(h: &Harness, token: &str, item: &str) -> (StatusCode, Value) {
    open_with_container(h, token, item, "mp4").await
}

async fn open_with_container(
    h: &Harness,
    token: &str,
    item: &str,
    container: &str,
) -> (StatusCode, Value) {
    call(
        h,
        Method::POST,
        token,
        "/api/v1/playback/session",
        Some(playback_request(item, container)),
    )
    .await
}

fn playback_request(item: &str, container: &str) -> Value {
    json!({"item_id": item, "media_file_id": null, "start_position_ms": null,
           "audio_stream_index": null, "subtitle_stream_index": null,
           "capabilities": {"video_codecs": ["h264"], "audio_codecs": ["aac"],
                            "containers": [container], "supports_s3_direct_decrypt": true,
                            "max_bitrate_bps": null}})
}

async fn wait_for_blocked_query(pool: &sqlx::PgPool, blocker: i32, query: &str) {
    while !sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS (SELECT 1 FROM pg_stat_activity
         WHERE $1 = ANY(pg_blocking_pids(pid)) AND query LIKE $2)",
    )
    .bind(blocker)
    .bind(query)
    .fetch_one(pool)
    .await
    .unwrap()
    {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

async fn during_playback_start(
    worker: &Harness,
    lock: &str,
    query: &str,
    playback: impl std::future::Future<Output = (StatusCode, Value)>,
    change: impl std::future::Future<Output = (StatusCode, Value)>,
) -> (StatusCode, Value) {
    let pool = worker.worker.state.db.pool();
    let mut barrier = pool.begin().await.unwrap();
    sqlx::query(lock).execute(&mut *barrier).await.unwrap();
    let blocker: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut *barrier)
        .await
        .unwrap();
    let change_access = async {
        wait_for_blocked_query(pool, blocker, query).await;
        let (status, _) = change.await;
        assert!(status.is_success(), "access change returned {status}");
        barrier.commit().await.unwrap();
    };
    tokio::time::timeout(Duration::from_secs(60), async {
        tokio::join!(playback, change_access).0
    })
    .await
    .expect("playback and access change must overlap")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cancelling_during_playback_start_reaps_ready_hls_before_unlock() {
    let media = tempfile::tempdir().unwrap();
    make_clip(&media.path().join("Local Clip (2020).mp4"));
    let worker = Harness::start(media.path(), None).await;
    worker.scan().await;
    let item = wait_filed(&worker, "Local Clip").await;
    let state = &worker.worker.state;
    let pool = state.db.pool();
    let mut barrier = pool.begin().await.unwrap();
    let blocker = sqlx::query_scalar("SELECT pg_backend_pid() FROM sessions FOR UPDATE")
        .fetch_one(&mut *barrier)
        .await
        .unwrap();
    let request = axum::http::Request::post("/api/v1/playback/session")
        .header("Authorization", format!("Bearer {}", worker.token))
        .header("Content-Type", "application/json")
        .body(axum::body::Body::from(
            playback_request(&item, "mkv").to_string(),
        ))
        .unwrap();
    let open = prism_worker_lib::build_router(state.clone()).oneshot(request);
    tokio::select! {
        _ = open => panic!("playback returned before the pending session change"),
        _ = async {
            wait_for_blocked_query(pool, blocker, "%FOR SHARE%").await;
            let jobs = state.transcoder.active_sessions().await;
            assert_eq!(jobs.len(), 1);
            let output = state.transcode_dir.join(jobs[0].0.to_string());
            assert!(output.join("index.m3u8").is_file());
            assert!(state.live.transcodes().is_empty());
        } => {},
        _ = tokio::time::sleep(Duration::from_secs(60)) => panic!("playback did not reach publication"),
    }
    tokio::time::timeout(Duration::from_secs(10), async {
        while !state.transcoder.active_sessions().await.is_empty()
            || std::fs::read_dir(&state.transcode_dir)
                .unwrap()
                .next()
                .is_some()
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("a cancelled handler should remove unpublished HLS output");
    assert!(state.live.transcodes().is_empty());
    barrier.rollback().await.unwrap();
    worker.worker.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn deleting_a_profile_during_playback_start_leaves_no_stream() {
    let media = tempfile::tempdir().unwrap();
    make_clip(&media.path().join("Local Clip (2020).mp4"));
    let worker = Harness::start(media.path(), None).await;
    worker.scan().await;
    let item = wait_filed(&worker, "Local Clip").await;
    let (kid, profile) = kids_session(&worker, true).await;
    let path = format!("/api/v1/me/profiles/{}", profile["id"].as_str().unwrap());
    let (status, body) = during_playback_start(
        &worker,
        "LOCK TABLE media_files IN ACCESS EXCLUSIVE MODE",
        "%FROM attached_media_files mf%WHERE mf.item_id = $1%",
        open_with_container(&worker, &kid, &item, "mkv"),
        call(&worker, Method::DELETE, &worker.token, &path, None),
    )
    .await;
    let state = &worker.worker.state;
    let jobs = state.transcoder.active_sessions().await.len();
    let live = state.live.transcodes().len();
    let dirs = std::fs::read_dir(&state.transcode_dir).unwrap().count();
    worker.worker.shutdown().await;
    assert_eq!(
        (status, jobs, live, dirs),
        (StatusCode::UNAUTHORIZED, 0, 0, 0)
    );
    assert!(body.get("stream_url").is_none());
}

async fn encrypted_movie(worker: &Harness, minio: &str) -> String {
    let source = common::encrypted_minio_source(worker, minio, "prism-open", "movies").await;
    let fixture = tempfile::tempdir().unwrap();
    let name = "Orbit Run (2024).mp4";
    let path = fixture.path().join(name);
    make_clip(&path);
    common::upload_encrypted(worker, &source["id"], name, &std::fs::read(path).unwrap()).await;
    wait_filed(worker, "Orbit Run").await
}

const KEY_LOCK: &str = "LOCK TABLE file_encryption_keys IN ACCESS EXCLUSIVE MODE";
const KEY_LOOKUP: &str = "%FROM file_encryption_keys%WHERE source_object_id = $1%";

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn offline_download_rechecks_a_planned_file_before_releasing_its_key() {
    let Ok(minio) = std::env::var("PRISM_TEST_MINIO_ENDPOINT") else {
        eprintln!("PRISM_TEST_MINIO_ENDPOINT unset: skipping encrypted offline downloads");
        return;
    };
    let media = tempfile::tempdir().unwrap();
    let worker = Harness::start(media.path(), None).await;
    let source = common::encrypted_minio_source(&worker, &minio, "prism-offline", "music").await;
    let fixtures = tempfile::tempdir().unwrap();
    let path = fixtures.path().join("Transit.mp3");
    common::write_mp3(
        &path,
        &[
            ("artist", "City Sounds"),
            ("title", "Transit"),
            ("album", "Roads"),
        ],
    );
    let original = std::fs::read(path).unwrap();
    common::upload_encrypted(&worker, &source["id"], "Transit.mp3", &original).await;
    let (item, file): (uuid::Uuid, uuid::Uuid) = tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            if let Some(pair) = sqlx::query_as(
                "SELECT mf.item_id, mf.id FROM attached_media_files mf JOIN media_items mi ON mi.id = mf.item_id
                 WHERE mi.item_kind = 'track' AND mf.audio_codec = 'mp3'",
            ).fetch_optional(worker.worker.state.db.pool()).await.unwrap() {
                break pair;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }).await.unwrap();
    let member = worker.post("/api/v1/admin/users", json!({
        "username":"listener", "display_name":"Listener", "password":"listener-password", "is_admin":false
    })).await;
    let permissions = format!(
        "/api/v1/admin/users/{}/permissions",
        member["id"].as_str().unwrap()
    );
    let grant = |download| {
        json!({"permissions":[{"library_id":worker.library.id, "access_level":"read",
        "can_delete":false, "can_download":download}]})
    };
    worker.put(&permissions, grant(true)).await;
    let token = login(&worker, "listener", "listener-password", "companion").await;
    let playlist = worker
        .post(
            "/api/v1/playlists",
            json!({
                "name":"Road", "kind":"manual", "visibility":"public", "item_ids":[item]
            }),
        )
        .await;
    let device = "/api/v1/offline/devices/phone";
    let register = || {
        call(
            &worker,
            Method::PUT,
            &token,
            device,
            Some(json!({"device_name":"Phone", "platform":"android"})),
        )
    };
    assert!(register().await.0.is_success());
    assert!(call(
        &worker,
        Method::POST,
        &token,
        &format!("{device}/rules"),
        Some(json!({"kind":"playlist", "target_id":playlist["playlist"]["id"], "item_count":1}))
    )
    .await
    .0
    .is_success());
    let (status, plan) = call(
        &worker,
        Method::GET,
        &token,
        "/api/v1/offline/plan?device_id=phone",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let planned = &plan["files"][0];
    assert_eq!(planned["media_file_id"], json!(file));
    assert_eq!(planned["item_id"], json!(item));
    let playback = || {
        call(
            &worker,
            Method::POST,
            &token,
            "/api/v1/playback/session",
            Some(json!({
                "item_id":planned["item_id"], "media_file_id":planned["media_file_id"],
                "capabilities":{"video_codecs":[],"audio_codecs":["mp3"],"containers":["mp3"],"supports_s3_direct_decrypt":true}
            })),
        )
    };
    let path = format!("{device}/download");
    let request = json!({"item_id":planned["item_id"], "media_file_id":planned["media_file_id"]});
    let download = || call(&worker, Method::POST, &token, &path, Some(request.clone()));
    let denied = during_playback_start(
        &worker,
        KEY_LOCK,
        KEY_LOOKUP,
        download(),
        call(
            &worker,
            Method::PUT,
            &worker.token,
            &permissions,
            Some(grant(false)),
        ),
    )
    .await;
    let stale = download().await;
    worker.put(&permissions, grant(true)).await;
    let response = worker
        .http
        .post(format!("{}{path}", worker.base))
        .bearer_auth(&token)
        .json(&request)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()["cache-control"], "no-store");
    let link: prism_protocol::OfflineDownloadDto = response.json().await.unwrap();
    assert!(link.expires_at > Utc::now());
    let encrypted = worker
        .http
        .get(link.stream_url)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .bytes()
        .await
        .unwrap();
    assert_eq!(decrypt(&encrypted, &link.decryption), original);
    let user_id = serde_json::from_value(member["id"].clone()).unwrap();
    assert!(worker.worker.state.live.latest_for(user_id, item).is_none());
    assert!(worker
        .worker
        .state
        .transcoder
        .active_sessions()
        .await
        .is_empty());
    let removed = during_playback_start(
        &worker,
        KEY_LOCK,
        KEY_LOOKUP,
        download(),
        call(&worker, Method::DELETE, &token, device, None),
    )
    .await;
    let gone = download().await;
    worker.put(&permissions, grant(false)).await;
    let (status, stream) = playback().await;
    worker.worker.shutdown().await;
    assert_eq!(status, StatusCode::OK);
    assert!(stream["decryption"]["file_key_b64"].is_string());
    for (expected, (status, body)) in [
        (StatusCode::FORBIDDEN, denied),
        (StatusCode::FORBIDDEN, stale),
        (StatusCode::NOT_FOUND, removed),
        (StatusCode::NOT_FOUND, gone),
    ] {
        assert_eq!(status, expected);
        assert!(body.get("stream_url").is_none() && body.get("decryption").is_none());
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn offline_download_is_bound_to_the_devices_profile_and_original_bitrate() {
    let Ok(minio) = std::env::var("PRISM_TEST_MINIO_ENDPOINT") else {
        eprintln!("PRISM_TEST_MINIO_ENDPOINT unset: skipping encrypted offline profile limits");
        return;
    };
    let media = tempfile::tempdir().unwrap();
    let worker = Harness::start(media.path(), None).await;
    let item = encrypted_movie(&worker, &minio).await;
    let detail: Value = worker.get(&format!("/api/v1/items/{item}")).await;
    let file = &detail["files"][0]["id"];
    let (kid, mut profile) = kids_session(&worker, true).await;
    let device = "/api/v1/offline/devices/tablet";
    assert!(call(
        &worker,
        Method::PUT,
        &kid,
        device,
        Some(json!({"device_name":"Tablet", "platform":"ios"}))
    )
    .await
    .0
    .is_success());
    let path = format!("{device}/download");
    let download = |token, file: Value| {
        call(
            &worker,
            Method::POST,
            token,
            &path,
            Some(json!({"item_id":item, "media_file_id":file})),
        )
    };
    assert_eq!(download(&kid, file.clone()).await.0, StatusCode::OK);
    let parent = download(&worker.token, file.clone()).await;
    let wrong = download(&kid, json!(uuid::Uuid::now_v7())).await;
    let settings = format!("/api/v1/me/profiles/{}", profile["id"].as_str().unwrap());
    profile["max_bitrate_bps"] = json!(64_000);
    let capped = during_playback_start(
        &worker,
        KEY_LOCK,
        KEY_LOOKUP,
        download(&kid, file.clone()),
        call(
            &worker,
            Method::PUT,
            &worker.token,
            &settings,
            Some(profile.clone()),
        ),
    )
    .await;
    let retry = download(&kid, file.clone()).await;
    profile["max_bitrate_bps"] = Value::Null;
    profile["allow_unrated"] = json!(false);
    worker.put(&settings, profile).await;
    let hidden = download(&kid, file.clone()).await;
    worker.worker.shutdown().await;
    for (expected, (status, body)) in [
        (StatusCode::NOT_FOUND, parent),
        (StatusCode::NOT_FOUND, wrong),
        (StatusCode::FORBIDDEN, capped),
        (StatusCode::FORBIDDEN, retry),
        (StatusCode::NOT_FOUND, hidden),
    ] {
        assert_eq!(status, expected);
        assert!(body.get("stream_url").is_none() && body.get("decryption").is_none());
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn switching_or_signing_out_during_playback_start_withholds_s3_keys() {
    let Ok(minio) = std::env::var("PRISM_TEST_MINIO_ENDPOINT") else {
        eprintln!("PRISM_TEST_MINIO_ENDPOINT unset: skipping the S3 playback race");
        return;
    };
    let media = tempfile::tempdir().unwrap();
    let worker = Harness::start(media.path(), None).await;
    let item = encrypted_movie(&worker, &minio).await;
    let (kid, profile) = kids_session(&worker, true).await;
    let tablet = login(&worker, "admin", "admin-password", "second-tablet").await;
    let switched = during_playback_start(
        &worker,
        KEY_LOCK,
        KEY_LOOKUP,
        open_session(&worker, &tablet, &item),
        call(
            &worker,
            Method::POST,
            &tablet,
            "/api/v1/me/profiles/select",
            Some(json!({"profile_id": profile["id"]})),
        ),
    )
    .await;
    let (status, opened) = open_session(&worker, &kid, &item).await;
    assert_eq!(status, StatusCode::OK);
    let session = opened["session_id"].as_str().unwrap();
    assert_eq!(renew(&worker, &tablet, session).await.0, StatusCode::OK);
    let live = &worker.worker.state.live;
    let session_id = session.parse().unwrap();
    let last_renewal = live.live_session(session_id).unwrap().renewed_at;
    let revoked = during_playback_start(
        &worker,
        KEY_LOCK,
        KEY_LOOKUP,
        renew(&worker, &tablet, session),
        call(&worker, Method::POST, &tablet, "/api/v1/auth/logout", None),
    )
    .await;
    let renewed = live.live_session(session_id).unwrap().renewed_at;
    assert_eq!(renew(&worker, &kid, session).await.0, StatusCode::OK);
    worker.worker.shutdown().await;
    assert_eq!(
        (switched.0, revoked.0),
        (StatusCode::FORBIDDEN, StatusCode::UNAUTHORIZED)
    );
    for (_, body) in [switched, revoked] {
        assert!(body.get("stream_url").is_none() && body.get("decryption").is_none());
    }
    assert_eq!(last_renewal, renewed);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn policy_changes_during_playback_start_withhold_s3_credentials() {
    let Ok(minio) = std::env::var("PRISM_TEST_MINIO_ENDPOINT") else {
        eprintln!("PRISM_TEST_MINIO_ENDPOINT unset: skipping the S3 policy race");
        return;
    };
    let media = tempfile::tempdir().unwrap();
    let worker = Harness::start(media.path(), None).await;
    let item = encrypted_movie(&worker, &minio).await;
    let member = worker.post("/api/v1/admin/users", json!({
        "username":"viewer", "display_name":"Viewer", "password":"viewer-password", "is_admin":false
    })).await;
    let permissions = format!(
        "/api/v1/admin/users/{}/permissions",
        member["id"].as_str().unwrap()
    );
    let read = json!({"permissions":[{"library_id":worker.library.id, "access_level":"read",
        "can_delete":false, "can_download":false}]});
    worker.put(&permissions, read.clone()).await;
    let viewer = login(&worker, "viewer", "viewer-password", "viewer-screen").await;
    let revoked = during_playback_start(
        &worker,
        KEY_LOCK,
        KEY_LOOKUP,
        open_session(&worker, &viewer, &item),
        call(
            &worker,
            Method::PUT,
            &worker.token,
            &permissions,
            Some(json!({"permissions":[]})),
        ),
    )
    .await;
    let account = format!("/api/v1/admin/users/{}", member["id"].as_str().unwrap());
    let role = |admin| {
        call(
            &worker,
            Method::PATCH,
            &worker.token,
            &account,
            Some(json!({"is_admin":admin})),
        )
    };
    assert!(role(true).await.0.is_success());
    let demoted = during_playback_start(
        &worker,
        KEY_LOCK,
        KEY_LOOKUP,
        open_session(&worker, &viewer, &item),
        role(false),
    )
    .await;
    let live = &worker.worker.state.live;
    let viewer_id = serde_json::from_value(member["id"].clone()).unwrap();
    let item_id = item.parse().unwrap();
    let published = live.latest_for(viewer_id, item_id).is_some();
    worker.put(&permissions, read).await;
    assert_eq!(
        open_session(&worker, &viewer, &item).await.0,
        StatusCode::OK
    );

    let (kid, mut profile) = kids_session(&worker, true).await;
    let path = format!("/api/v1/me/profiles/{}", profile["id"].as_str().unwrap());
    let (status, opened) = open_session(&worker, &kid, &item).await;
    assert_eq!(status, StatusCode::OK);
    let session = opened["session_id"].as_str().unwrap();
    profile["max_bitrate_bps"] = json!(64_000);
    let capped = during_playback_start(
        &worker,
        KEY_LOCK,
        KEY_LOOKUP,
        renew(&worker, &kid, session),
        call(
            &worker,
            Method::PUT,
            &worker.token,
            &path,
            Some(profile.clone()),
        ),
    )
    .await;
    let renewed = live
        .live_session(session.parse().unwrap())
        .unwrap()
        .renewed_at;
    profile["max_bitrate_bps"] = Value::Null;
    worker.put(&path, profile.clone()).await;
    assert_eq!(renew(&worker, &kid, session).await.0, StatusCode::OK);
    let (status, cast) = call(
        &worker,
        Method::POST,
        &kid,
        "/api/v1/cast/links",
        Some(json!({"item_id":item, "receiver":"chromecast", "custom_receiver":true})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(cast["direct"], true);
    let token = cast["url"].as_str().unwrap().rsplit('/').next().unwrap();
    let direct = || async {
        let response = worker
            .http
            .get(format!("{}/api/v1/cast/direct/{token}", worker.base))
            .send()
            .await
            .unwrap();
        (response.status(), response.json::<Value>().await.unwrap())
    };
    profile["allow_unrated"] = json!(false);
    let hidden = during_playback_start(
        &worker,
        KEY_LOCK,
        KEY_LOOKUP,
        direct(),
        call(
            &worker,
            Method::PUT,
            &worker.token,
            &path,
            Some(profile.clone()),
        ),
    )
    .await;
    profile["allow_unrated"] = json!(true);
    worker.put(&path, profile).await;
    let shortened = during_playback_start(&worker, KEY_LOCK, KEY_LOOKUP, direct(), async {
        let updated = sqlx::query(
            "UPDATE cast_links SET expires_at = NOW() + INTERVAL '10 minutes' WHERE id = $1",
        )
        .bind(serde_json::from_value::<uuid::Uuid>(cast["id"].clone()).unwrap())
        .execute(worker.worker.state.db.pool())
        .await
        .unwrap();
        assert_eq!(updated.rows_affected(), 1);
        (StatusCode::OK, Value::Null)
    })
    .await;
    let (status, retried) = direct().await;
    assert_eq!(status, StatusCode::OK);
    let expiry: DateTime<Utc> = serde_json::from_value(retried["expires_at"].clone()).unwrap();
    assert!(expiry <= Utc::now() + chrono::Duration::minutes(10));
    let cast_path = format!("/api/v1/cast/links/{}", cast["id"].as_str().unwrap());
    let closed = during_playback_start(
        &worker,
        KEY_LOCK,
        KEY_LOOKUP,
        direct(),
        call(&worker, Method::DELETE, &kid, &cast_path, None),
    )
    .await;
    let sources = format!("/api/v1/admin/libraries/{}/sources", worker.library.id);
    let detached = during_playback_start(
        &worker,
        KEY_LOCK,
        KEY_LOOKUP,
        renew(&worker, &kid, session),
        call(
            &worker,
            Method::PUT,
            &worker.token,
            &sources,
            Some(json!({"sources":worker.library.sources})),
        ),
    )
    .await;
    worker.worker.shutdown().await;
    assert_eq!(
        [
            revoked.0,
            demoted.0,
            capped.0,
            hidden.0,
            shortened.0,
            closed.0,
            detached.0
        ],
        [
            StatusCode::FORBIDDEN,
            StatusCode::FORBIDDEN,
            StatusCode::FORBIDDEN,
            StatusCode::UNAUTHORIZED,
            StatusCode::UNAUTHORIZED,
            StatusCode::UNAUTHORIZED,
            StatusCode::NOT_FOUND
        ]
    );
    assert!(!published);
    assert!(renewed.is_none());
    for (_, body) in [
        revoked, demoted, capped, hidden, shortened, closed, detached,
    ] {
        assert!(
            body.get("stream_url").is_none()
                && body.get("url").is_none()
                && body.get("decryption").is_none()
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn tightening_limits_during_playback_start_cancels_player_and_cast_jobs() {
    let media = tempfile::tempdir().unwrap();
    make_clip(&media.path().join("Local Clip (2020).mp4"));
    let worker = Harness::start(media.path(), None).await;
    worker.scan().await;
    let item = wait_filed(&worker, "Local Clip").await;
    let (kid, mut profile) = kids_session(&worker, true).await;
    let path = format!("/api/v1/me/profiles/{}", profile["id"].as_str().unwrap());
    let lock = "LOCK TABLE media_files IN ACCESS EXCLUSIVE MODE";
    let query = "%FROM attached_media_files mf%WHERE mf.item_id = $1%";
    profile["max_bitrate_bps"] = json!(72_000);
    let player = during_playback_start(
        &worker,
        lock,
        query,
        open_with_container(&worker, &kid, &item, "mkv"),
        call(
            &worker,
            Method::PUT,
            &worker.token,
            &path,
            Some(profile.clone()),
        ),
    )
    .await;
    profile["max_bitrate_bps"] = json!(64_000);
    let cast = during_playback_start(
        &worker,
        lock,
        query,
        call(
            &worker,
            Method::POST,
            &kid,
            "/api/v1/cast/links",
            Some(json!({"item_id":item,"receiver":"chromecast"})),
        ),
        call(&worker, Method::PUT, &worker.token, &path, Some(profile)),
    )
    .await;
    let state = &worker.worker.state;
    let links: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM cast_links")
        .fetch_one(state.db.pool())
        .await
        .unwrap();
    let jobs = state.transcoder.active_sessions().await.len();
    let live = state.live.transcodes().len();
    let dirs = std::fs::read_dir(&state.transcode_dir).unwrap().count();
    worker.worker.shutdown().await;
    assert_eq!(
        (player.0, cast.0, links, jobs, live, dirs),
        (StatusCode::FORBIDDEN, StatusCode::FORBIDDEN, 0, 0, 0, 0)
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn deleting_a_profile_stops_its_stream_and_cast() {
    let media = tempfile::tempdir().unwrap();
    make_clip(&media.path().join("Local Clip (2020).mp4"));
    let worker = Harness::start(media.path(), None).await;
    worker.scan().await;
    let item = wait_filed(&worker, "Local Clip").await;
    let (kid, mut profile) = kids_session(&worker, true).await;
    let id = profile["id"].as_str().unwrap().to_owned();
    let owner: Value = worker.get("/api/v1/auth/me").await;
    let path = format!(
        "/api/v1/admin/users/{}/profiles/{id}",
        owner["id"].as_str().unwrap()
    );
    profile["max_bitrate_bps"] = json!(64_000);
    worker.put(&path, profile).await;
    let (status, playback) = open_session(&worker, &kid, &item).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(playback["delivery"], "worker_hls");
    let (status, cast) = call(
        &worker,
        Method::POST,
        &kid,
        "/api/v1/cast/links",
        Some(json!({"item_id":item, "receiver":"chromecast"})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let url = cast["url"].as_str().unwrap();
    assert!(url.contains("/cast/hls/"));
    let state = &worker.worker.state;
    let paths = [&playback["session_id"], &cast["id"]]
        .map(|value| state.transcode_dir.join(value.as_str().unwrap()));
    assert!(paths.iter().all(|path| path.is_dir()));
    assert_eq!(reqwest::get(url).await.unwrap().status(), StatusCode::OK);
    assert_eq!(
        call(&worker, Method::DELETE, &worker.token, &path, None)
            .await
            .0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        reqwest::get(url).await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );
    assert!(paths.iter().all(|path| !path.exists()));
    assert!(state.transcoder.active_sessions().await.is_empty());
    assert!(state.live.transcodes().is_empty());
    worker.worker.shutdown().await;
}

async fn read_only_guest(worker: &Harness) -> (String, String, Value) {
    let member = worker
        .post(
            "/api/v1/admin/users",
            json!({"username": "guest", "display_name": "Guest", "password": "guest-password-1",
                   "is_admin": false}),
        )
        .await;
    let permissions = format!(
        "/api/v1/admin/users/{}/permissions",
        member["id"].as_str().unwrap()
    );
    let read = json!({"permissions": [{"library_id": worker.library.id,
        "access_level": "read", "can_delete": false, "can_download": false}]});
    worker.put(&permissions, read.clone()).await;
    let guest = login(worker, "guest", "guest-password-1", "guest-laptop").await;
    (guest, permissions, read)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn trickplay_requires_a_visible_attached_copy_and_cannot_become_a_poster() {
    let media = tempfile::tempdir().unwrap();
    let path = media.path().join("Local Clip (2020).mp4");
    make_clip(&path);
    std::fs::copy(&path, media.path().join("Another Film (2021).mp4")).unwrap();
    let worker = Harness::start(media.path(), None).await;
    worker.scan().await;
    let item = uuid::Uuid::parse_str(&wait_filed(&worker, "Local Clip").await).unwrap();
    let other = uuid::Uuid::parse_str(&wait_filed(&worker, "Another Film").await).unwrap();
    let pool = worker.worker.state.db.pool();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    let (sprite, vtt) = loop {
        let rows: Vec<(uuid::Uuid, uuid::Uuid)> = sqlx::query_as(
            "SELECT trickplay_sprite_artifact_id, trickplay_vtt_artifact_id FROM media_items
             WHERE trickplay_sprite_artifact_id IS NOT NULL AND trickplay_vtt_artifact_id IS NOT NULL",
        )
        .fetch_all(pool)
        .await
        .unwrap();
        if rows.len() == 2 {
            assert_eq!(rows[0], rows[1]);
            break rows[0];
        }
        assert!(tokio::time::Instant::now() < deadline, "missing previews");
        tokio::time::sleep(Duration::from_millis(100)).await;
    };
    let (kid, _) = kids_session(&worker, false).await;
    let (guest, permissions, _) = read_only_guest(&worker).await;
    let expect_previews = async |token: &str, expected: StatusCode| {
        for id in [sprite, vtt] {
            let path = format!("/api/v1/artifacts/{id}");
            assert_eq!(
                call(&worker, Method::GET, token, &path, None).await.0,
                expected
            );
        }
    };
    expect_previews(&guest, StatusCode::OK).await;
    worker.put(&permissions, json!({"permissions": []})).await;
    expect_previews(&guest, StatusCode::NOT_FOUND).await;
    expect_previews(&kid, StatusCode::NOT_FOUND).await;
    sqlx::query("UPDATE media_items SET content_rating = 'G' WHERE id = $1")
        .bind(other)
        .execute(pool)
        .await
        .unwrap();
    expect_previews(&kid, StatusCode::OK).await;
    for (path, body) in [
        (
            format!("/api/v1/items/{item}/metadata"),
            json!({"poster_artifact_id":sprite}),
        ),
        ("/api/v1/me".to_owned(), json!({"avatar_artifact_id":vtt})),
    ] {
        let result = call(&worker, Method::PATCH, &worker.token, &path, Some(body)).await;
        assert_eq!(result.0, StatusCode::BAD_REQUEST);
    }
    sqlx::query("UPDATE media_items SET poster_artifact_id = $1 WHERE id = $2")
        .bind(sprite)
        .bind(item)
        .execute(pool)
        .await
        .unwrap();
    let link = worker
        .post(
            "/api/v1/cast/links",
            json!({"item_id":item,"receiver":"airplay"}),
        )
        .await;
    let poster = worker
        .http
        .get(link["poster_url"].as_str().unwrap())
        .send()
        .await
        .unwrap();
    assert_eq!(poster.status(), StatusCode::NOT_FOUND);
    sqlx::query(
        "UPDATE source_objects SET is_missing = true WHERE id IN
         (SELECT source_object_id FROM media_files WHERE item_id = $1)",
    )
    .bind(other)
    .execute(pool)
    .await
    .unwrap();
    expect_previews(&kid, StatusCode::NOT_FOUND).await;
    sqlx::query(
        "UPDATE source_objects SET is_missing = false, content_fingerprint = 'replaced' WHERE id IN
         (SELECT source_object_id FROM media_files WHERE item_id = $1)",
    )
    .bind(other)
    .execute(pool)
    .await
    .unwrap();
    expect_previews(&kid, StatusCode::NOT_FOUND).await;
    expect_previews(&worker.token, StatusCode::OK).await;
    sqlx::query("DELETE FROM library_sources WHERE library_id = $1")
        .bind(worker.library.id)
        .execute(pool)
        .await
        .unwrap();
    expect_previews(&worker.token, StatusCode::NOT_FOUND).await;
    worker.worker.shutdown().await;
}

async fn unsigned_get(worker: &Harness, path: &str) -> StatusCode {
    let response = worker
        .http
        .get(format!("{}{path}", worker.base))
        .send()
        .await
        .map_err(reqwest::Error::without_url)
        .unwrap();
    if response.status().is_success() {
        assert_eq!(
            response.headers()[reqwest::header::CACHE_CONTROL],
            "no-store"
        );
    }
    response.status()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_worker_that_shuts_down_asks_players_to_come_back() {
    let media = tempfile::tempdir().unwrap();
    make_clip(&media.path().join("Local Clip (2020).mp4"));
    let worker = Harness::start(media.path(), None).await;
    worker.scan().await;
    let item = wait_filed(&worker, "Local Clip").await;
    let (status, body) = open_with_container(&worker, &worker.token, &item, "mkv").await;
    assert_eq!(status, StatusCode::OK);
    let link = body["native_hls_url"].as_str().unwrap().to_owned();
    assert_eq!(unsigned_get(&worker, &link).await, StatusCode::OK);
    // "Not found" would mean that someone stopped the stream.
    worker.worker.state.transcoder.shutdown_all().await;
    assert_eq!(
        unsigned_get(&worker, &link).await,
        StatusCode::SERVICE_UNAVAILABLE
    );
    worker.worker.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn native_hls_links_are_scoped_to_one_conversion_and_sign_in() {
    let media = tempfile::tempdir().unwrap();
    make_clip(&media.path().join("Local Clip (2020).mp4"));
    let worker = Harness::start(media.path(), None).await;
    worker.scan().await;
    let item = wait_filed(&worker, "Local Clip").await;
    let profile = worker
        .post(
            "/api/v1/me/profiles",
            json!({"name": "Kids", "is_kids": true, "max_content_rating": "PG"}),
        )
        .await;
    let tablet = sign_in(&worker, "admin", "admin-password", "shared-tablet").await;
    let open = async |token: &str| {
        let (status, body) = open_with_container(&worker, token, &item, "mkv").await;
        assert_eq!(status, StatusCode::OK);
        serde_json::from_value::<PlaybackSessionResponse>(body).unwrap()
    };
    let first = open(&tablet.access_token).await;
    let second = open(&worker.token).await;
    let link = first.native_hls_url.unwrap();
    let sibling = second.native_hls_url.unwrap();
    let capability = link.split('/').rev().nth(1).unwrap();
    let wrong = link.replace(
        &first.session_id.to_string(),
        &second.session_id.to_string(),
    );
    assert_eq!(
        unsigned_get(&worker, &wrong).await,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        unsigned_get(&worker, &first.stream_url).await,
        StatusCode::UNAUTHORIZED
    );
    let stop = format!("/api/v1/transcode/{}", first.session_id);
    for (method, path) in [
        (Method::GET, "/api/v1/auth/me"),
        (Method::DELETE, stop.as_str()),
    ] {
        assert_eq!(
            call(&worker, method, capability, path, None).await.0,
            StatusCode::UNAUTHORIZED
        );
    }
    assert_eq!(unsigned_get(&worker, &link).await, StatusCode::OK);
    let waits = async |path: &str, accept: &str| {
        let playlist = worker
            .http
            .get(format!("{}{path}", worker.base))
            .header(reqwest::header::ACCEPT, accept)
            .send()
            .await
            .map_err(reqwest::Error::without_url)
            .unwrap()
            .text()
            .await
            .unwrap();
        assert!(playlist.contains("#EXTINF:"), "{playlist}");
        playlist.contains("CAN-BLOCK-RELOAD=YES")
    };
    let hls_js = "application/vnd.apple.mpegurl;reload=wait, */*";
    assert!(waits(&link, hls_js).await);
    assert!(!waits(&link, "*/*").await);
    let live = &worker.worker.state.live;
    let direct = live.live_session(first.session_id).unwrap();
    let mut relayed = direct.clone();
    relayed.via_relay = true;
    live.opened(relayed);
    assert!(!waits(&link, hls_js).await);
    live.opened(direct);
    let refreshed: AuthResponse = worker
        .http
        .post(format!("{}/api/v1/auth/refresh", worker.base))
        .json(&json!({"refresh_token": tablet.refresh_token}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(unsigned_get(&worker, &link).await, StatusCode::OK);
    for target in [profile["id"].clone(), Value::Null] {
        let (status, _) = call(
            &worker,
            Method::POST,
            &refreshed.access_token,
            "/api/v1/me/profiles/select",
            Some(json!({"profile_id": target, "password": "admin-password"})),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(unsigned_get(&worker, &link).await, StatusCode::UNAUTHORIZED);
        assert_eq!(unsigned_get(&worker, &sibling).await, StatusCode::OK);
    }
    assert_eq!(
        call(&worker, Method::GET, &worker.token, &first.stream_url, None)
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    let mut expired = live.live_session(second.session_id).unwrap();
    expired.opened_at -= chrono::Duration::hours(13);
    expired.renewed_at = Some(Utc::now());
    live.opened(expired);
    assert_eq!(
        unsigned_get(&worker, &sibling).await,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        call(
            &worker,
            Method::GET,
            &worker.token,
            &second.stream_url,
            None
        )
        .await
        .0,
        StatusCode::OK
    );
    let active = open(&refreshed.access_token).await.native_hls_url.unwrap();
    assert_eq!(unsigned_get(&worker, &active).await, StatusCode::OK);
    let (status, _) = call(
        &worker,
        Method::POST,
        &refreshed.access_token,
        "/api/v1/auth/logout",
        None,
    )
    .await;
    assert!(status.is_success());
    assert_eq!(
        unsigned_get(&worker, &active).await,
        StatusCode::UNAUTHORIZED
    );
    worker.worker.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn direct_file_links_outlive_a_token_but_not_the_sign_in() {
    let media = tempfile::tempdir().unwrap();
    let clip = media.path().join("Local Clip (2020).mp4");
    make_clip(&clip);
    let worker = Harness::start(media.path(), None).await;
    worker.scan().await;
    let item = wait_filed(&worker, "Local Clip").await;
    let original = std::fs::read(&clip).unwrap();
    let read = async |path: &str| {
        let response = worker
            .http
            .get(format!("{}{path}", worker.base))
            .header(reqwest::header::RANGE, "bytes=16-47")
            .send()
            .await
            .map_err(reqwest::Error::without_url)
            .unwrap();
        let status = response.status();
        if status.is_success() {
            assert_eq!(
                response.headers()[reqwest::header::CACHE_CONTROL],
                "private, no-store"
            );
            assert_eq!(response.bytes().await.unwrap().as_ref(), &original[16..48]);
        } else if path.contains("/native/") {
            // WebKit can append an error body to the file and ask for the next range.
            assert_eq!(
                response.headers()[reqwest::header::CACHE_CONTROL],
                "private, no-store"
            );
            assert!(response.bytes().await.unwrap().is_empty());
        }
        status
    };
    let open = async |token: &str| {
        let (status, body) = open_with_container(&worker, token, &item, "mp4").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["delivery"], "worker_stream");
        serde_json::from_value::<PlaybackSessionResponse>(body).unwrap()
    };

    let tablet = sign_in(&worker, "admin", "admin-password", "file-tablet").await;
    let first = open(&tablet.access_token).await;
    let second = open(&worker.token).await;
    // Older apps check the plain path and keep adding their own token to it.
    assert_eq!(
        first.stream_url,
        format!("/api/v1/stream/{}", first.media_file_id)
    );
    assert_eq!(read(&first.stream_url).await, StatusCode::UNAUTHORIZED);
    let link = first.native_stream_url.unwrap();
    let sibling = second.native_stream_url.unwrap();
    assert_eq!(read(&link).await, StatusCode::PARTIAL_CONTENT);
    let wrong = link.replace(
        &first.session_id.to_string(),
        &second.session_id.to_string(),
    );
    assert_eq!(read(&wrong).await, StatusCode::UNAUTHORIZED);
    let capability = link.rsplit('/').next().unwrap();
    assert_eq!(
        call(&worker, Method::GET, capability, "/api/v1/auth/me", None)
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );

    let refreshed: AuthResponse = worker
        .http
        .post(format!("{}/api/v1/auth/refresh", worker.base))
        .json(&json!({"refresh_token": tablet.refresh_token}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(read(&link).await, StatusCode::PARTIAL_CONTENT);

    let profile = worker
        .post(
            "/api/v1/me/profiles",
            json!({"name": "Kids", "is_kids": true, "max_content_rating": "PG", "allow_unrated": true}),
        )
        .await;
    for target in [profile["id"].clone(), Value::Null] {
        let (status, _) = call(
            &worker,
            Method::POST,
            &refreshed.access_token,
            "/api/v1/me/profiles/select",
            Some(json!({"profile_id": target, "password": "admin-password"})),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(read(&link).await, StatusCode::UNAUTHORIZED);
        assert_eq!(read(&sibling).await, StatusCode::PARTIAL_CONTENT);
    }

    let (guest, permissions, grant) = read_only_guest(&worker).await;
    let shared = open(&guest).await.native_stream_url.unwrap();
    assert_eq!(read(&shared).await, StatusCode::PARTIAL_CONTENT);
    worker.put(&permissions, json!({"permissions": []})).await;
    assert_eq!(read(&shared).await, StatusCode::FORBIDDEN);
    worker.put(&permissions, grant).await;
    assert_eq!(read(&shared).await, StatusCode::PARTIAL_CONTENT);

    // Like a cast link, only a digest is stored. It ends after 12 hours however recently it was read.
    let pool = worker.worker.state.db.pool();
    let hours: f64 = sqlx::query_scalar(
        "SELECT EXTRACT(EPOCH FROM expires_at - NOW())::float8 / 3600 FROM file_links
         WHERE session_id = $1 AND token_hash <> convert_to($2, 'UTF8')",
    )
    .bind(second.session_id)
    .bind(sibling.rsplit('/').next().unwrap())
    .fetch_one(pool)
    .await
    .unwrap();
    assert!((11.9..=12.0).contains(&hours), "{hours}");
    sqlx::query("UPDATE file_links SET expires_at = NOW() WHERE session_id = $1")
        .bind(second.session_id)
        .execute(pool)
        .await
        .unwrap();
    assert_eq!(read(&sibling).await, StatusCode::UNAUTHORIZED);

    let active = open(&refreshed.access_token)
        .await
        .native_stream_url
        .unwrap();
    assert_eq!(read(&active).await, StatusCode::PARTIAL_CONTENT);
    let (status, _) = call(
        &worker,
        Method::POST,
        &refreshed.access_token,
        "/api/v1/auth/logout",
        None,
    )
    .await;
    assert!(status.is_success());
    assert_eq!(read(&active).await, StatusCode::UNAUTHORIZED);
    worker.worker.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn hls_access_follows_the_opening_profile_and_current_permissions() {
    let media = tempfile::tempdir().unwrap();
    make_clip(&media.path().join("Local Clip (2020).mp4"));
    let book = media.path().join("Picture Book.pdf");
    common::write_pdf(&book, &[(16, "The end")], &[("Title", "Picture Book")]);
    let worker = Harness::start(media.path(), None).await;
    worker.scan().await;
    let item = wait_filed(&worker, "Local Clip").await;
    let (kid, mut profile) = kids_session(&worker, true).await;
    let (guest, permissions, read) = read_only_guest(&worker).await;

    let (status, opened) = open_with_container(&worker, &kid, &item, "mkv").await;
    assert_eq!(status, StatusCode::OK, "{opened}");
    assert_eq!(opened["delivery"], "worker_hls");
    let session = format!(
        "/api/v1/transcode/{}",
        opened["session_id"].as_str().unwrap()
    );
    for (token, expected) in [
        (&guest, StatusCode::NOT_FOUND),
        (&worker.token, StatusCode::FORBIDDEN),
    ] {
        for asset in ["index.m3u8", "init.mp4", "seg_00000.m4s"] {
            let path = format!("{session}/{asset}");
            assert_eq!(
                call(&worker, Method::GET, token, &path, None).await.0,
                expected,
                "{asset}"
            );
        }
        assert_eq!(
            call(&worker, Method::DELETE, token, &session, None).await.0,
            expected
        );
    }
    let segment = format!("{session}/seg_00000.m4s");
    let native = opened["native_hls_url"]
        .as_str()
        .unwrap()
        .strip_suffix("index.m3u8")
        .unwrap();
    for asset in ["index.m3u8", "init.mp4", "seg_00000.m4s"] {
        assert_eq!(
            unsigned_get(&worker, &format!("{native}{asset}")).await,
            StatusCode::OK
        );
    }
    assert_eq!(
        call(&worker, Method::GET, &kid, &segment, None).await.0,
        StatusCode::OK
    );
    let profile_path = format!("/api/v1/me/profiles/{}", profile["id"].as_str().unwrap());
    profile["max_bitrate_bps"] = json!(64_000);
    worker.put(&profile_path, profile.clone()).await;
    for asset in ["index.m3u8", "init.mp4", "seg_00000.m4s"] {
        let path = format!("{session}/{asset}");
        let (status, error) = call(&worker, Method::GET, &kid, &path, None).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{asset}");
        assert!(error["message"].as_str().unwrap().contains("bitrate"));
        assert_eq!(
            unsigned_get(&worker, &format!("{native}{asset}")).await,
            StatusCode::FORBIDDEN
        );
    }
    let book_id = wait_filed(&worker, "Picture Book").await;
    let (status, reading) = open_session(&worker, &kid, &book_id).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(reading["delivery"], "worker_stream");
    assert!(reading.get("native_hls_url").is_none());
    let bytes = worker
        .http
        .get(format!(
            "{}{}",
            worker.base,
            reading["stream_url"].as_str().unwrap()
        ))
        .bearer_auth(&kid)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .bytes()
        .await
        .unwrap();
    assert_eq!(bytes.as_ref(), std::fs::read(book).unwrap());
    profile["allow_unrated"] = json!(false);
    worker.put(&profile_path, profile).await;
    assert_eq!(
        unsigned_get(&worker, &format!("{native}seg_00000.m4s")).await,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(&worker, Method::GET, &kid, &segment, None).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(&worker, Method::DELETE, &kid, &session, None).await.0,
        StatusCode::NO_CONTENT
    );

    let (status, opened) = open_with_container(&worker, &guest, &item, "mkv").await;
    assert_eq!(status, StatusCode::OK, "{opened}");
    assert_eq!(opened["delivery"], "worker_hls");
    let playlist = opened["stream_url"].as_str().unwrap();
    let native = opened["native_hls_url"].as_str().unwrap();
    assert_eq!(unsigned_get(&worker, native).await, StatusCode::OK);
    assert_eq!(
        call(&worker, Method::GET, &guest, playlist, None).await.0,
        StatusCode::OK
    );
    worker.put(&permissions, json!({"permissions": []})).await;
    assert_eq!(unsigned_get(&worker, native).await, StatusCode::FORBIDDEN);
    assert_eq!(
        call(&worker, Method::GET, &guest, playlist, None).await.0,
        StatusCode::FORBIDDEN
    );
    worker.put(&permissions, read).await;
    let file_id: uuid::Uuid = opened["media_file_id"].as_str().unwrap().parse().unwrap();
    sqlx::query("DELETE FROM media_files WHERE id = $1")
        .bind(file_id)
        .execute(worker.worker.state.db.pool())
        .await
        .unwrap();
    assert_eq!(
        call(&worker, Method::GET, &guest, playlist, None).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(unsigned_get(&worker, native).await, StatusCode::NOT_FOUND);
    worker.worker.shutdown().await;
}

async fn renew(h: &Harness, token: &str, session: &str) -> (StatusCode, Value) {
    call(
        h,
        Method::POST,
        token,
        &format!("/api/v1/playback/session/{session}/renew"),
        None,
    )
    .await
}

fn decrypt(url_bytes: &[u8], dec: &prism_protocol::S3DecryptionParamsDto) -> Vec<u8> {
    let fk = PrismCryptFileKey::from_parts(
        STANDARD
            .decode(&dec.file_key_b64)
            .unwrap()
            .try_into()
            .unwrap(),
        STANDARD
            .decode(&dec.file_salt_b64)
            .unwrap()
            .try_into()
            .unwrap(),
        dec.chunk_size_bytes,
    )
    .unwrap();
    decrypt_all(&fk, url_bytes).unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn renewing_playback_links() {
    let media = tempfile::tempdir().unwrap();
    make_clip(&media.path().join("Local Clip (2020).mp4"));
    let h = Harness::start(media.path(), None).await;
    h.scan().await;
    let main = h.token.clone();

    // A worker stream has no link to renew; an unknown session is gone.
    let local = wait_filed(&h, "Local Clip").await;
    let (status, sess) = open_session(&h, &main, &local).await;
    assert_eq!(status, StatusCode::OK, "{sess}");
    assert_eq!(sess["delivery"], "worker_stream");
    assert_eq!(
        renew(&h, &main, sess["session_id"].as_str().unwrap())
            .await
            .0,
        StatusCode::BAD_REQUEST
    );
    let (status, body) = renew(&h, &main, &prism_core::new_id().to_string()).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");

    let Ok(minio) = std::env::var("PRISM_TEST_MINIO_ENDPOINT") else {
        eprintln!("PRISM_TEST_MINIO_ENDPOINT unset: skipping the S3 link renewal");
        h.worker.shutdown().await;
        return;
    };
    let src = common::encrypted_minio_source(&h, &minio, "prism-renew", "movies").await;
    let clip_dir = tempfile::tempdir().unwrap();
    let clip_path = clip_dir.path().join("Orbit Run (2024).mp4");
    make_clip(&clip_path);
    let clip = std::fs::read(&clip_path).unwrap();
    common::upload_encrypted(&h, &src["id"], "Orbit Run (2024).mp4", &clip).await;
    let item = wait_filed(&h, "Orbit Run").await;

    let (status, body) = open_session(&h, &main, &item).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let opened: PlaybackSessionResponse = serde_json::from_value(body).unwrap();
    assert_eq!(opened.delivery, prism_core::DeliveryMode::S3Direct);
    let session = opened.session_id.to_string();

    // Renewed: a new link, later than the old one, that still reads (and decrypts to) the file.
    tokio::time::sleep(Duration::from_millis(1100)).await;
    let (status, body) = renew(&h, &main, &session).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let renewed: RenewedPlaybackDto = serde_json::from_value(body).unwrap();
    assert_eq!(renewed.session_id, opened.session_id);
    assert_ne!(renewed.stream_url, opened.stream_url);
    assert!(
        renewed.expires_at > opened.expires_at.unwrap(),
        "{:?} vs {:?}",
        renewed.expires_at,
        opened.expires_at
    );
    let secs = (renewed.expires_at - Utc::now()).num_seconds();
    assert!(
        (7100..=7200).contains(&secs),
        "two hours by default, got {secs}s"
    );
    let dec = renewed
        .decryption
        .as_ref()
        .expect("an encrypted file's link carries its key");
    let bytes = reqwest::get(&renewed.stream_url)
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .bytes()
        .await
        .unwrap();
    assert_eq!(
        decrypt(&bytes, dec),
        clip,
        "the renewed link reads the same file"
    );

    // Someone else can't renew it, nor can another profile of the same account.
    let (status, created) = call(
        &h,
        Method::POST,
        &main,
        "/api/v1/admin/users",
        Some(
            json!({"username": "guest", "display_name": "Guest", "password": "guest-password-1",
                    "is_admin": false}),
        ),
    )
    .await;
    assert!(status.is_success(), "{status} {created}");
    let guest = login(&h, "guest", "guest-password-1", "guest-laptop").await;
    assert_eq!(renew(&h, &guest, &session).await.0, StatusCode::NOT_FOUND);
    let (kid, mut kids) = kids_session(&h, true).await;
    let (status, body) = renew(&h, &kid, &session).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");

    // The kids profile's own session renews while the title is allowed, and not once the profile
    // stops allowing unrated titles (the clip has no rating).
    let (status, body) = open_session(&h, &kid, &item).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let kid_session = body["session_id"].as_str().unwrap().to_string();
    assert_eq!(renew(&h, &kid, &kid_session).await.0, StatusCode::OK);
    let profile_path = format!("/api/v1/me/profiles/{}", kids["id"].as_str().unwrap());
    kids["max_bitrate_bps"] = json!(64_000);
    h.put(&profile_path, kids.clone()).await;
    let (status, denied) = renew(&h, &kid, &kid_session).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(denied.get("stream_url").is_none() && denied.get("decryption").is_none());
    kids["max_bitrate_bps"] = Value::Null;
    h.put(&profile_path, kids).await;
    assert_eq!(renew(&h, &kid, &kid_session).await.0, StatusCode::OK);
    let (status, body) = call(
        &h,
        Method::PUT,
        &main,
        &profile_path,
        Some(
            json!({"name": "Kids", "avatar": null, "is_kids": true, "max_content_rating": "PG",
                    "allow_unrated": false, "max_bitrate_bps": null, "pin": null}),
        ),
    )
    .await;
    assert!(status.is_success(), "{status} {body}");
    let (status, body) = renew(&h, &kid, &kid_session).await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "a title the profile may no longer play: {body}"
    );

    // A revoked sign-in renews nothing.
    let (status, _) = call(&h, Method::POST, &kid, "/api/v1/auth/logout", None).await;
    assert!(status.is_success());
    assert_eq!(
        renew(&h, &kid, &kid_session).await.0,
        StatusCode::UNAUTHORIZED
    );

    // The owner still can.
    assert_eq!(renew(&h, &main, &session).await.0, StatusCode::OK);
    h.put(
        &format!("/api/v1/admin/libraries/{}/sources", h.library.id),
        json!({"sources":h.library.sources}),
    )
    .await;
    let (status, denied) = renew(&h, &main, &session).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(denied.get("stream_url").is_none() && denied.get("decryption").is_none());
    h.worker.shutdown().await;
}
