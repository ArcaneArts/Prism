use super::{
    call, kids_session, login, make_clip, open_session, read_only_guest, sign_in, wait_filed,
};
use crate::common::Harness;
use reqwest::{Method, StatusCode};
use serde_json::{json, Value};
use std::path::Path;
use std::process::Command;

async fn players(worker: &Harness, token: &str) -> Value {
    let (status, response) =
        call(worker, Method::GET, token, "/api/v1/playback/players", None).await;
    assert_eq!(status, StatusCode::OK, "{response}");
    response
}

async fn open(worker: &Harness, token: &str, item: &str) -> String {
    let (status, opened) = open_session(worker, token, item).await;
    assert_eq!(status, StatusCode::OK, "{opened}");
    format!(
        "/api/v1/playback/session/{}/player",
        opened["session_id"].as_str().unwrap()
    )
}

async fn report(worker: &Harness, token: &str, path: &str, sequence: u32, expected: StatusCode) {
    let body = json!({"sequence": sequence, "playback": {"state": "paused", "position_ms": 500}});
    let (status, response) = call(worker, Method::PUT, token, path, Some(body)).await;
    assert_eq!(status, expected, "{response}");
}

fn control(player: &Value, action: Value) -> Value {
    json!({"revision": player["controls"]["revision"],
           "observed_at_ms": player["controls"]["observed_at_ms"], "action": action})
}

fn make_audio(path: &Path) {
    let succeeded = Command::new("ffmpeg")
        .args([
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=330:duration=2",
            "-c:a",
            "libmp3lame",
            "-q:a",
            "4",
            "-metadata",
            "title=Move Song",
            "-metadata",
            "artist=Move Artist",
            "-metadata",
            "album=Move Album",
        ])
        .arg(path)
        .status()
        .expect("ffmpeg");
    assert!(succeeded.success(), "ffmpeg failed to make the test audio");
}

async fn open_audio(worker: &Harness, token: &str, item: &str) -> Value {
    let (status, response) = call(
        worker,
        Method::POST,
        token,
        "/api/v1/playback/session",
        Some(json!({
            "item_id": item,
            "media_file_id": null,
            "start_position_ms": null,
            "audio_stream_index": null,
            "subtitle_stream_index": null,
            "capabilities": {
                "video_codecs": [],
                "audio_codecs": ["mp3"],
                "containers": ["mp3"],
                "supports_s3_direct_decrypt": true,
                "max_bitrate_bps": null
            }
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{response}");
    response
}

fn paused_queue(item: &str) -> Value {
    json!({
        "item_ids": [item],
        "current_index": 0,
        "shuffle": false,
        "repeat": "off",
        "rate_percent": 100,
        "skip_silence": false
    })
}

async fn report_paused_queue(
    worker: &Harness,
    token: &str,
    session_id: &str,
    item: &str,
    sequence: u32,
    position_ms: u64,
) -> (StatusCode, Value) {
    call(
        worker,
        Method::PUT,
        token,
        &format!("/api/v1/playback/session/{session_id}/player"),
        Some(json!({
            "sequence": sequence,
            "playback": {"state": "paused", "position_ms": position_ms},
            "transport": {"kind": "queue", "previous": false, "next": false},
            "paused_queue": paused_queue(item)
        })),
    )
    .await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn paused_listen_queue_move_is_private_fresh_and_releases_source_after_ready() {
    let media = tempfile::tempdir().unwrap();
    make_audio(&media.path().join("Move Artist - Move Song.mp3"));
    let worker = Harness::start(media.path(), None).await;
    worker.scan().await;
    let item = wait_filed(&worker, "Move Song").await;
    sqlx::query("UPDATE media_items SET item_kind = 'track', client_tab = 'listen', identification_state = 'matched' WHERE id = $1")
        .bind(uuid::Uuid::parse_str(&item).unwrap())
        .execute(worker.worker.state.db.pool())
        .await
        .unwrap();

    let source_token = login(&worker, "admin", "admin-password", "source-device").await;
    let destination_token = login(&worker, "admin", "admin-password", "destination-device").await;
    let source_session = open_audio(&worker, &source_token, &item).await;
    let source_session_id = source_session["session_id"].as_str().unwrap();
    let source_path = format!("/api/v1/playback/session/{source_session_id}/player");
    assert_eq!(
        report_paused_queue(&worker, &source_token, source_session_id, &item, 1, 500)
            .await
            .0,
        StatusCode::NO_CONTENT
    );

    let destination_players = players(&worker, &destination_token).await;
    let source_player = destination_players
        .as_array()
        .unwrap()
        .iter()
        .find(|player| player["current"] == false)
        .cloned()
        .unwrap();
    assert_eq!(source_player["playback"]["state"], "paused");
    assert_eq!(source_player["controls"]["can_move"], true);
    let source_player_id = source_player["player_id"].as_str().unwrap();
    let move_path = format!("/api/v1/playback/players/{source_player_id}/move");

    let (status, _) = call(&worker, Method::GET, &source_token, &move_path, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, offer) = call(&worker, Method::GET, &destination_token, &move_path, None).await;
    assert_eq!(status, StatusCode::OK, "{offer}");
    assert_eq!(offer["media_file_id"], source_session["media_file_id"]);
    assert_eq!(offer["position_ms"], 500);
    assert_eq!(offer["queue"]["item_ids"], json!([item]));
    assert_eq!(offer["items"].as_array().unwrap().len(), 1);

    let forged_release = control(
        &source_player,
        json!({
            "kind": "release",
            "destination_player_id": source_player["player_id"]
        }),
    );
    let command_path = format!("/api/v1/playback/players/{source_player_id}/command");
    assert_eq!(
        call(
            &worker,
            Method::POST,
            &destination_token,
            &command_path,
            Some(forged_release),
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );

    let stale_destination_session = open_audio(&worker, &destination_token, &item).await;
    let stale_destination_session_id = stale_destination_session["session_id"].as_str().unwrap();
    assert_eq!(
        report_paused_queue(
            &worker,
            &destination_token,
            stale_destination_session_id,
            &item,
            1,
            500
        )
        .await
        .0,
        StatusCode::NO_CONTENT
    );

    assert_eq!(
        report_paused_queue(&worker, &source_token, source_session_id, &item, 2, 551)
            .await
            .0,
        StatusCode::NO_CONTENT
    );
    let stale_finish = json!({
        "revision": offer["revision"],
        "observed_at_ms": offer["observed_at_ms"],
        "destination_session_id": stale_destination_session_id
    });
    assert_eq!(
        call(
            &worker,
            Method::POST,
            &destination_token,
            &move_path,
            Some(stale_finish),
        )
        .await
        .0,
        StatusCode::CONFLICT
    );

    assert_eq!(
        call(
            &worker,
            Method::PUT,
            &destination_token,
            &format!("/api/v1/playback/session/{stale_destination_session_id}/player"),
            Some(json!({"sequence": 2, "playback": null, "transport": null})),
        )
        .await
        .0,
        StatusCode::NO_CONTENT
    );

    assert_eq!(
        report_paused_queue(&worker, &source_token, source_session_id, &item, 3, 500)
            .await
            .0,
        StatusCode::NO_CONTENT
    );
    let (status, fresh_offer) =
        call(&worker, Method::GET, &destination_token, &move_path, None).await;
    assert_eq!(status, StatusCode::OK, "{fresh_offer}");
    let destination_session = open_audio(&worker, &destination_token, &item).await;
    let destination_session_id = destination_session["session_id"].as_str().unwrap();
    assert_eq!(
        report_paused_queue(
            &worker,
            &destination_token,
            destination_session_id,
            &item,
            1,
            500
        )
        .await
        .0,
        StatusCode::NO_CONTENT
    );
    let destination_player = players(&worker, &destination_token)
        .await
        .as_array()
        .unwrap()
        .iter()
        .find(|player| player["current"] == true)
        .cloned()
        .unwrap();
    let finish = json!({
        "revision": fresh_offer["revision"],
        "observed_at_ms": fresh_offer["observed_at_ms"],
        "destination_session_id": destination_session_id
    });
    assert_eq!(
        call(
            &worker,
            Method::POST,
            &destination_token,
            &move_path,
            Some(finish),
        )
        .await
        .0,
        StatusCode::ACCEPTED
    );

    let (status, command) =
        report_paused_queue(&worker, &source_token, source_session_id, &item, 4, 500).await;
    assert_eq!(status, StatusCode::OK, "{command}");
    assert_eq!(command["action"]["kind"], "release");
    assert_eq!(
        command["action"]["destination_player_id"],
        destination_player["player_id"]
    );

    let (status, _) = call(
        &worker,
        Method::PUT,
        &source_token,
        &source_path,
        Some(json!({"sequence": 5, "playback": null, "transport": null})),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(
        players(&worker, &destination_token)
            .await
            .as_array()
            .unwrap()
            .len(),
        1
    );
    worker.worker.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn commands_require_a_live_authorized_pair_and_an_unused_revision() {
    let media = tempfile::tempdir().unwrap();
    make_clip(&media.path().join("Local Clip (2020).mp4"));
    let worker = Harness::start(media.path(), None).await;
    worker.scan().await;
    let item = wait_filed(&worker, "Local Clip").await;
    let tablet = login(&worker, "admin", "admin-password", "tablet").await;
    let phone = login(&worker, "admin", "admin-password", "phone").await;
    let (child, profile) = kids_session(&worker, true).await;
    let (guest, _, _) = read_only_guest(&worker).await;
    let path = open(&worker, &tablet, &item).await;
    let sample = |sequence: u32| {
        json!({"sequence":sequence,"transport":{"kind":"single"},
        "playback":{"state":"paused","position_ms":500}})
    };
    let poll = |sequence| call(&worker, Method::PUT, &tablet, &path, Some(sample(sequence)));
    assert_eq!(poll(1).await.0, StatusCode::NO_CONTENT);
    let list = players(&worker, &phone).await;
    let player = &list[0];
    assert_eq!(player["controls"]["status"], "ready");
    let endpoint = format!(
        "/api/v1/playback/players/{}/command",
        player["player_id"].as_str().unwrap()
    );
    let play = control(player, json!({"kind":"play"}));
    for denied in [&child, &guest, &tablet] {
        let (status, _) = call(&worker, Method::POST, denied, &endpoint, Some(play.clone())).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }
    let send = |body| call(&worker, Method::POST, &phone, &endpoint, Some(body));
    let mut stale = play.clone();
    stale["observed_at_ms"] = json!(0);
    assert_eq!(send(stale).await.0, StatusCode::CONFLICT);
    for action in [
        json!({"kind":"next"}),
        json!({"kind":"previous"}),
        json!({"kind":"seek","position_ms":50000}),
    ] {
        assert_eq!(
            send(control(player, action)).await.0,
            StatusCode::BAD_REQUEST
        );
    }
    let (left, right) = tokio::join!(send(play.clone()), send(play.clone()));
    let mut statuses = [left.0, right.0];
    statuses.sort();
    assert_eq!(statuses, [StatusCode::ACCEPTED, StatusCode::CONFLICT]);
    assert_eq!(poll(1).await.0, StatusCode::NO_CONTENT);
    report(&worker, &phone, &path, 2, StatusCode::NOT_FOUND).await;
    let (status, command) = poll(2).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(command["action"], play["action"]);
    assert!(command["expires_in_ms"].as_u64().unwrap() <= 8000);
    assert_eq!(poll(3).await.1["revision"], command["revision"]);
    let mut ack = sample(4);
    ack["acknowledgement"] = json!({"revision":command["revision"],"applied":true});
    assert_eq!(
        call(&worker, Method::PUT, &tablet, &path, Some(ack))
            .await
            .0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(poll(5).await.0, StatusCode::NO_CONTENT);
    assert_eq!(send(play).await.0, StatusCode::CONFLICT);
    let current = players(&worker, &phone).await;
    let pause = control(&current[0], json!({"kind":"pause"}));
    assert_eq!(send(pause).await.0, StatusCode::ACCEPTED);
    for target in [&profile["id"], &Value::Null] {
        let (status, response) = call(
            &worker,
            Method::POST,
            &phone,
            "/api/v1/me/profiles/select",
            Some(json!({"profile_id": target, "password": "admin-password"})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{response}");
    }
    assert_eq!(poll(6).await.0, StatusCode::NO_CONTENT);
    let current = players(&worker, &phone).await;
    assert_eq!(current[0]["controls"]["status"], "rejected");
    let pause = control(&current[0], json!({"kind":"pause"}));
    assert_eq!(send(pause).await.0, StatusCode::ACCEPTED);
    assert!(
        call(&worker, Method::POST, &phone, "/api/v1/auth/logout", None)
            .await
            .0
            .is_success()
    );
    assert_eq!(poll(7).await.0, StatusCode::NO_CONTENT);
    assert_eq!(
        players(&worker, &worker.token).await[0]["controls"]["status"],
        "rejected"
    );
    worker.worker.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn visibility_follows_sign_in_profile_grant_rating_and_attachment() {
    let media = tempfile::tempdir().unwrap();
    make_clip(&media.path().join("Local Clip (2020).mp4"));
    let worker = Harness::start(media.path(), None).await;
    worker.scan().await;
    let item = wait_filed(&worker, "Local Clip").await;
    let (child, mut profile) = kids_session(&worker, true).await;
    let (guest, permissions, read) = read_only_guest(&worker).await;
    let viewer = login(&worker, "guest", "guest-password-1", "guest-laptop").await;
    let tablet = sign_in(&worker, "admin", "admin-password", "tablet").await;
    let player = open(&worker, &tablet.access_token, &item).await;
    let invalid =
        json!({"sequence": 7, "playback": {"state": "playing", "position_ms": 1_u64 << 53}});
    let (status, _) = call(
        &worker,
        Method::PUT,
        &tablet.access_token,
        &player,
        Some(invalid),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(players(&worker, &worker.token).await, json!([]));
    for other in [&worker.token, &guest, &child] {
        report(&worker, other, &player, 1, StatusCode::NOT_FOUND).await;
    }
    report(
        &worker,
        &tablet.access_token,
        &player,
        0,
        StatusCode::BAD_REQUEST,
    )
    .await;
    report(
        &worker,
        &tablet.access_token,
        &player,
        1,
        StatusCode::NO_CONTENT,
    )
    .await;
    let list = players(&worker, &worker.token).await;
    assert_eq!(list[0]["current"], false);
    assert_eq!(list[0]["device_name"], "tablet");
    assert_eq!(list[0]["playback"]["position_ms"], 500);
    assert!(!player.contains(list[0]["player_id"].as_str().unwrap()));
    for other in [&child, &guest] {
        assert_eq!(players(&worker, other).await, json!([]));
    }
    let refreshed = worker
        .post(
            "/api/v1/auth/refresh",
            json!({"refresh_token": tablet.refresh_token}),
        )
        .await;
    let fresh = refreshed["access_token"].as_str().unwrap();
    report(&worker, fresh, &player, 2, StatusCode::NO_CONTENT).await;
    assert_eq!(players(&worker, fresh).await[0]["current"], true);
    assert_eq!(players(&worker, &worker.token).await, list);
    for target in [&profile["id"], &Value::Null] {
        let (status, response) = call(
            &worker,
            Method::POST,
            fresh,
            "/api/v1/me/profiles/select",
            Some(json!({"profile_id": target, "password": "admin-password"})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{response}");
        assert_eq!(players(&worker, &worker.token).await, json!([]));
        report(&worker, fresh, &player, 3, StatusCode::NOT_FOUND).await;
    }
    let kids_player = open(&worker, &child, &item).await;
    report(&worker, &child, &kids_player, 1, StatusCode::NO_CONTENT).await;
    assert_eq!(players(&worker, &child).await[0]["current"], true);
    assert_eq!(players(&worker, &worker.token).await, json!([]));
    profile["allow_unrated"] = json!(false);
    worker
        .put(
            &format!("/api/v1/me/profiles/{}", profile["id"].as_str().unwrap()),
            profile,
        )
        .await;
    assert_eq!(players(&worker, &child).await, json!([]));
    report(&worker, &child, &kids_player, 2, StatusCode::NOT_FOUND).await;

    let guest_player = open(&worker, &guest, &item).await;
    report(&worker, &guest, &guest_player, 1, StatusCode::NO_CONTENT).await;
    assert_eq!(players(&worker, &viewer).await[0]["current"], false);
    assert_eq!(players(&worker, &worker.token).await, json!([]));
    worker.put(&permissions, json!({"permissions": []})).await;
    assert_eq!(players(&worker, &viewer).await, json!([]));
    report(&worker, &guest, &guest_player, 2, StatusCode::NOT_FOUND).await;
    worker.put(&permissions, read).await;
    report(&worker, &guest, &guest_player, 3, StatusCode::NO_CONTENT).await;
    let (status, _) = call(&worker, Method::POST, &guest, "/api/v1/auth/logout", None).await;
    assert!(status.is_success());
    assert_eq!(players(&worker, &viewer).await, json!([]));
    let remaining = open(&worker, &viewer, &item).await;
    report(&worker, &viewer, &remaining, 1, StatusCode::NO_CONTENT).await;
    sqlx::query("DELETE FROM library_sources WHERE library_id = $1")
        .bind(worker.library.id)
        .execute(worker.worker.state.db.pool())
        .await
        .unwrap();
    assert_eq!(players(&worker, &viewer).await, json!([]));
    report(&worker, &viewer, &remaining, 2, StatusCode::NOT_FOUND).await;
    worker.worker.shutdown().await;
}
