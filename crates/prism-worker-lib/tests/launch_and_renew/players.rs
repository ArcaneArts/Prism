use super::{
    call, kids_session, login, make_clip, open_session, read_only_guest, sign_in, wait_filed,
};
use crate::common::Harness;
use reqwest::{Method, StatusCode};
use serde_json::{json, Value};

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
