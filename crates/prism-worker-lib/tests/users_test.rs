//! User management: roles and the protected owner, disabling, password resets and changes,
//! limits, signed-in devices, sub-profiles managed by an admin, presence and activity.

mod common;

use std::path::Path;
use std::time::Duration;

use common::Harness;
use prism_protocol::{
    AuthResponse, MediaItemSummaryDto, ProfileDto, SessionDto, UserActivityResponse, UserDto,
};
use reqwest::Method;
use serde_json::{json, Value};
use uuid::Uuid;

fn make_video(path: &Path) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let out = std::process::Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y"])
        .args([
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=160x90:rate=10:duration=1",
        ])
        .args([
            "-c:v",
            "libvpx-vp9",
            "-deadline",
            "realtime",
            "-cpu-used",
            "8",
        ])
        .arg(path)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "ffmpeg: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// A request as `token`, returning the status and the body (null when empty).
async fn call(
    h: &Harness,
    token: &str,
    method: Method,
    path: &str,
    body: Option<Value>,
) -> (u16, Value) {
    let mut req = h
        .http
        .request(method, format!("{}{path}", h.base))
        .bearer_auth(token);
    if let Some(b) = body {
        req = req.json(&b);
    }
    let res = req.send().await.unwrap();
    let status = res.status().as_u16();
    let text = res.text().await.unwrap();
    (status, serde_json::from_str(&text).unwrap_or(Value::Null))
}

async fn login(h: &Harness, user: &str, password: &str, device: &str) -> Result<AuthResponse, u16> {
    let res = h
        .http
        .post(format!("{}/api/v1/auth/login", h.base))
        .json(
            &json!({"username": user, "password": password, "device_id": device,
                      "device_name": format!("{device} phone"), "platform": "web"}),
        )
        .send()
        .await
        .unwrap();
    if !res.status().is_success() {
        return Err(res.status().as_u16());
    }
    Ok(res.json().await.unwrap())
}

async fn wait_for_session_writers(pool: &sqlx::PgPool, count: i64) {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let waiting: i64 = sqlx::query_scalar(
                "SELECT count(*) FROM pg_stat_activity
                 WHERE datname = current_database() AND cardinality(pg_blocking_pids(pid)) > 0",
            )
            .fetch_one(pool)
            .await
            .unwrap();
            if waiting >= count {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("session writers must overlap");
}

async fn race_session_writes(
    worker: &Harness,
    first: reqwest::RequestBuilder,
    second: reqwest::RequestBuilder,
) -> (reqwest::Response, reqwest::Response) {
    let pool = worker.worker.state.db.pool();
    let mut barrier = pool.begin().await.unwrap();
    sqlx::query(
        "SELECT id FROM sessions WHERE device_id = 'tablet' AND revoked_at IS NULL
         ORDER BY created_at, id LIMIT 1 FOR UPDATE",
    )
    .fetch_one(&mut *barrier)
    .await
    .unwrap();
    let following = async {
        wait_for_session_writers(pool, 1).await;
        second.send().await.unwrap()
    };
    let release = async {
        wait_for_session_writers(pool, 2).await;
        barrier.commit().await.unwrap();
    };
    let (first, second, ()) = tokio::join!(first.send(), following, release);
    (first.unwrap(), second)
}

fn refresh(worker: &Harness, auth: &AuthResponse) -> reqwest::RequestBuilder {
    worker
        .http
        .post(format!("{}/api/v1/auth/refresh", worker.base))
        .json(&json!({"refresh_token": auth.refresh_token}))
}

async fn assert_signed_out(worker: &Harness, token: &str, device_id: &str) {
    assert_eq!(
        call(worker, token, Method::GET, "/api/v1/auth/me", None)
            .await
            .0,
        401
    );
    let live: (i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM sessions WHERE device_id = $1 AND revoked_at IS NULL),
                (SELECT count(*) FROM relay_linkage_keys WHERE device_id = $1 AND revoked_at IS NULL)",
    )
    .bind(device_id)
    .fetch_one(worker.worker.state.db.pool()).await.unwrap();
    assert_eq!(live, (0, 0));
    let owner: UserDto = worker.get("/api/v1/auth/me").await;
    assert!(owner.is_owner);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn racing_refreshes_issue_once_then_revoke_the_replayed_family() {
    let media = tempfile::tempdir().unwrap();
    let worker = Harness::start(media.path(), None).await;
    let auth = login(&worker, "admin", "admin-password", "tablet")
        .await
        .unwrap();
    let (first, second) =
        race_session_writes(&worker, refresh(&worker, &auth), refresh(&worker, &auth)).await;
    assert_eq!(
        (first.status().as_u16(), second.status().as_u16()),
        (200, 401)
    );
    let rotated: AuthResponse = first.json().await.unwrap();
    assert_signed_out(&worker, &rotated.access_token, "tablet").await;
    assert_eq!(
        refresh(&worker, &rotated).send().await.unwrap().status(),
        401
    );
    worker.worker.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn racing_refresh_cannot_reopen_a_signed_out_device() {
    let media = tempfile::tempdir().unwrap();
    let worker = Harness::start(media.path(), None).await;
    for refresh_first in [false, true] {
        let auth = login(&worker, "admin", "admin-password", "tablet")
            .await
            .unwrap();
        let logout = worker
            .http
            .post(format!("{}/api/v1/auth/logout", worker.base))
            .bearer_auth(&auth.access_token);
        if refresh_first {
            let (rotated, signout) =
                race_session_writes(&worker, refresh(&worker, &auth), logout).await;
            assert_eq!(signout.status(), 204);
            let rotated: AuthResponse = rotated.error_for_status().unwrap().json().await.unwrap();
            assert_signed_out(&worker, &rotated.access_token, "tablet").await;
            assert_eq!(
                refresh(&worker, &rotated).send().await.unwrap().status(),
                401
            );
        } else {
            let (signout, rotated) =
                race_session_writes(&worker, logout, refresh(&worker, &auth)).await;
            assert_eq!(signout.status(), 204);
            assert_eq!(rotated.status(), 401);
        }
        assert_signed_out(&worker, &auth.access_token, "tablet").await;
    }
    worker.worker.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn racing_profile_switch_includes_a_just_rotated_session() {
    let media = tempfile::tempdir().unwrap();
    let worker = Harness::start(media.path(), None).await;
    let auth = login(&worker, "admin", "admin-password", "tablet")
        .await
        .unwrap();
    let kid = worker
        .post(
            "/api/v1/me/profiles",
            json!({"name":"Kids", "is_kids":true, "max_content_rating":"PG"}),
        )
        .await;
    let select = worker
        .http
        .post(format!("{}/api/v1/me/profiles/select", worker.base))
        .bearer_auth(&auth.access_token)
        .json(&json!({"profile_id":kid["id"]}));
    let (rotated, selected) = race_session_writes(&worker, refresh(&worker, &auth), select).await;
    selected.error_for_status().unwrap();
    let rotated: AuthResponse = rotated.error_for_status().unwrap().json().await.unwrap();
    for token in [&auth.access_token, &rotated.access_token] {
        let (status, restrictions) =
            call(&worker, token, Method::GET, "/api/v1/me/restrictions", None).await;
        assert_eq!(status, 200);
        assert_eq!(restrictions["profile_id"], kid["id"]);
    }
    worker.worker.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn racing_profile_switch_cannot_leave_kids_without_a_password() {
    let media = tempfile::tempdir().unwrap();
    let worker = Harness::start(media.path(), None).await;
    let auth = login(&worker, "admin", "admin-password", "tablet")
        .await
        .unwrap();
    let kid = worker
        .post(
            "/api/v1/me/profiles",
            json!({"name": "Kids", "is_kids": true, "max_content_rating": "PG"}),
        )
        .await;
    let select = |profile: Value| {
        worker
            .http
            .post(format!("{}/api/v1/me/profiles/select", worker.base))
            .bearer_auth(&auth.access_token)
            .json(&json!({"profile_id": profile}))
    };
    let (selected, stale) =
        race_session_writes(&worker, select(kid["id"].clone()), select(Value::Null)).await;
    assert_eq!(
        (selected.status().as_u16(), stale.status().as_u16()),
        (200, 409)
    );
    let (status, restrictions) = call(
        &worker,
        &auth.access_token,
        Method::GET,
        "/api/v1/me/restrictions",
        None,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(restrictions["profile_id"], kid["id"]);
    worker.worker.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn deleting_a_profile_signs_out_rotations_and_companions_instead_of_granting_admin() {
    let media = tempfile::tempdir().unwrap();
    let worker = Harness::start(media.path(), None).await;
    let tablet = login(&worker, "admin", "admin-password", "tablet")
        .await
        .unwrap();
    let kids = worker
        .post(
            "/api/v1/me/profiles",
            json!({
                "name": "Kids", "is_kids": true, "max_content_rating": "PG"
            }),
        )
        .await;
    let path = format!("/api/v1/me/profiles/{}", kids["id"].as_str().unwrap());
    let (status, _) = call(
        &worker,
        &tablet.access_token,
        Method::POST,
        "/api/v1/me/profiles/select",
        Some(json!({"profile_id": kids["id"]})),
    )
    .await;
    assert_eq!(status, 200);
    let rotated: AuthResponse = refresh(&worker, &tablet)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let (status, response) = call(
        &worker,
        &rotated.access_token,
        Method::POST,
        "/api/v1/auth/companion",
        Some(json!({"device_id":"car", "device_name":"Car", "platform":"android"})),
    )
    .await;
    assert_eq!(status, 200);
    let car: AuthResponse = serde_json::from_value(response).unwrap();
    for device in [&tablet, &rotated, &car] {
        assert_eq!(
            call(
                &worker,
                &device.access_token,
                Method::GET,
                "/api/v1/admin/users",
                None
            )
            .await
            .0,
            403
        );
    }
    let delete = worker
        .http
        .delete(format!("{}{path}", worker.base))
        .bearer_auth(&worker.token);
    let (last, deleted) = race_session_writes(&worker, refresh(&worker, &rotated), delete).await;
    assert_eq!(deleted.status(), 204);
    let last: AuthResponse = last.error_for_status().unwrap().json().await.unwrap();
    for (device, id) in [
        (&tablet, "tablet"),
        (&rotated, "tablet"),
        (&last, "tablet"),
        (&car, "car"),
    ] {
        assert_eq!(
            call(
                &worker,
                &device.access_token,
                Method::GET,
                "/api/v1/admin/users",
                None
            )
            .await
            .0,
            401
        );
        assert_signed_out(&worker, &device.access_token, id).await;
    }
    for device in [&last, &car] {
        assert_eq!(refresh(&worker, device).send().await.unwrap().status(), 401);
    }
    worker.worker.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn admins_manage_users_and_the_owner_is_protected() {
    let media = tempfile::tempdir().unwrap();
    let h = Harness::start(media.path(), None).await;
    let owner: UserDto = h.get("/api/v1/auth/me").await;
    assert!(owner.is_owner);

    let make = |name: &str, admin: bool| json!({"username": name, "display_name": name, "password": format!("{name}-password"), "is_admin": admin});
    let bob: UserDto =
        serde_json::from_value(h.post("/api/v1/admin/users", make("bob", false)).await).unwrap();
    let carol: UserDto =
        serde_json::from_value(h.post("/api/v1/admin/users", make("carol", true)).await).unwrap();
    let bob_web = login(&h, "bob", "bob-password", "bob-web").await.unwrap();
    let bob_tv = login(&h, "bob", "bob-password", "bob-tv").await.unwrap();
    let carol_t = login(&h, "carol", "carol-password", "carol-web")
        .await
        .unwrap()
        .access_token;

    // Non-admins get 403 from every admin user route.
    let b = bob_web.access_token.clone();
    for (m, path) in [
        (Method::GET, "/api/v1/admin/users".to_string()),
        (Method::GET, format!("/api/v1/admin/users/{}", owner.id)),
        (
            Method::GET,
            format!("/api/v1/admin/users/{}/sessions", owner.id),
        ),
        (
            Method::DELETE,
            format!("/api/v1/admin/users/{}/sessions", owner.id),
        ),
        (
            Method::GET,
            format!("/api/v1/admin/users/{}/profiles", bob.id),
        ),
        (
            Method::GET,
            format!("/api/v1/admin/users/{}/activity", owner.id),
        ),
        (Method::PATCH, format!("/api/v1/admin/users/{}", bob.id)),
        (Method::DELETE, format!("/api/v1/admin/users/{}", carol.id)),
    ] {
        let body = (m == Method::PATCH).then(|| json!({"is_admin": true}));
        let (st, _) = call(&h, &b, m.clone(), &path, body).await;
        assert_eq!(st, 403, "{m} {path}");
    }

    // The owner can't be demoted, disabled or deleted, and an admin can't lock themselves out.
    let owner_path = format!("/api/v1/admin/users/{}", owner.id);
    for body in [json!({"is_admin": false}), json!({"is_disabled": true})] {
        assert_eq!(
            call(&h, &carol_t, Method::PATCH, &owner_path, Some(body))
                .await
                .0,
            403
        );
    }
    assert_eq!(
        call(&h, &carol_t, Method::DELETE, &owner_path, None)
            .await
            .0,
        403
    );
    let carol_path = format!("/api/v1/admin/users/{}", carol.id);
    assert_eq!(
        call(
            &h,
            &carol_t,
            Method::PATCH,
            &carol_path,
            Some(json!({"is_admin": false}))
        )
        .await
        .0,
        403
    );
    assert_eq!(
        call(&h, &carol_t, Method::DELETE, &carol_path, None)
            .await
            .0,
        403
    );
    // Another admin can demote Carol.
    let (st, v) = call(
        &h,
        &h.token,
        Method::PATCH,
        &carol_path,
        Some(json!({"is_admin": false})),
    )
    .await;
    assert_eq!((st, v["is_admin"].as_bool()), (200, Some(false)));

    // Limits set, then cleared with null; unknown ratings and tiny caps are refused.
    let bob_path = format!("/api/v1/admin/users/{}", bob.id);
    let (st, v) = call(
        &h,
        &h.token,
        Method::PATCH,
        &bob_path,
        Some(json!({"max_bitrate_bps": 4_000_000, "content_rating_limit": "PG-13"})),
    )
    .await;
    assert_eq!(
        (
            st,
            v["max_bitrate_bps"].as_i64(),
            v["content_rating_limit"].as_str()
        ),
        (200, Some(4_000_000), Some("PG-13"))
    );
    let (_, v) = call(
        &h,
        &h.token,
        Method::PATCH,
        &bob_path,
        Some(json!({"display_name": "Bobby"})),
    )
    .await;
    assert_eq!(
        v["max_bitrate_bps"].as_i64(),
        Some(4_000_000),
        "absent fields stay"
    );
    let (_, v) = call(
        &h,
        &h.token,
        Method::PATCH,
        &bob_path,
        Some(json!({"max_bitrate_bps": null, "content_rating_limit": null})),
    )
    .await;
    assert!(
        v["max_bitrate_bps"].is_null() && v["content_rating_limit"].is_null(),
        "{v}"
    );
    assert_eq!(
        call(
            &h,
            &h.token,
            Method::PATCH,
            &bob_path,
            Some(json!({"content_rating_limit": "XYZ"}))
        )
        .await
        .0,
        400
    );
    assert_eq!(
        call(
            &h,
            &h.token,
            Method::PATCH,
            &bob_path,
            Some(json!({"max_bitrate_bps": 10}))
        )
        .await
        .0,
        400
    );

    // Devices: both of Bob's sign-ins, each revocable.
    let sessions_path = format!("/api/v1/admin/users/{}/sessions", bob.id);
    let list: Vec<SessionDto> = h.get(&sessions_path).await;
    assert_eq!(list.len(), 2);
    assert!(list.iter().all(|s| !s.current));
    let mine: Vec<SessionDto> =
        common::get(&h.http, format!("{}/api/v1/me/sessions", h.base), &b).await;
    assert_eq!(mine.len(), 2);
    let web = mine
        .iter()
        .find(|s| s.current)
        .expect("this device is marked");
    assert_eq!(web.device_id, "bob-web");
    let tv = mine.iter().find(|s| !s.current).unwrap();
    assert_eq!(tv.device_name, "bob-tv phone");
    let (st, _) = call(
        &h,
        &h.token,
        Method::DELETE,
        &format!("{sessions_path}/{}", tv.id),
        None,
    )
    .await;
    assert_eq!(st, 204);
    assert_eq!(
        call(
            &h,
            &bob_tv.access_token,
            Method::GET,
            "/api/v1/auth/me",
            None
        )
        .await
        .0,
        401,
        "signed out"
    );
    assert_eq!(
        call(&h, &b, Method::GET, "/api/v1/auth/me", None).await.0,
        200,
        "the other device stays"
    );
    // Someone else's session isn't yours to revoke.
    let owners: Vec<SessionDto> = h.get("/api/v1/me/sessions").await;
    assert!(owners[0].current);
    let (st, _) = call(
        &h,
        &b,
        Method::DELETE,
        &format!("/api/v1/me/sessions/{}", owners[0].id),
        None,
    )
    .await;
    assert_eq!(st, 404);
    assert_eq!(
        call(&h, &h.token, Method::GET, "/api/v1/auth/me", None)
            .await
            .0,
        200
    );

    // Changing your password needs the current one and signs out your other devices.
    let bob_tv = login(&h, "bob", "bob-password", "bob-tv").await.unwrap();
    let change = |cur: &str, new: &str| json!({"current_password": cur, "new_password": new});
    assert_eq!(
        call(
            &h,
            &b,
            Method::POST,
            "/api/v1/me/password",
            Some(change("nope", "longer-password"))
        )
        .await
        .0,
        403
    );
    assert_eq!(
        call(
            &h,
            &b,
            Method::POST,
            "/api/v1/me/password",
            Some(change("bob-password", "short"))
        )
        .await
        .0,
        400
    );
    assert_eq!(
        call(
            &h,
            &b,
            Method::POST,
            "/api/v1/me/password",
            Some(change("bob-password", "bob-new-password"))
        )
        .await
        .0,
        204
    );
    assert_eq!(
        call(&h, &b, Method::GET, "/api/v1/auth/me", None).await.0,
        200,
        "this device stays signed in"
    );
    assert_eq!(
        call(
            &h,
            &bob_tv.access_token,
            Method::GET,
            "/api/v1/auth/me",
            None
        )
        .await
        .0,
        401
    );
    assert_eq!(login(&h, "bob", "bob-password", "x").await.err(), Some(401));
    let bob_tv = login(&h, "bob", "bob-new-password", "bob-tv")
        .await
        .unwrap();

    // An admin's password reset signs the user out everywhere.
    let (st, _) = call(
        &h,
        &h.token,
        Method::PATCH,
        &bob_path,
        Some(json!({"password": "reset-password"})),
    )
    .await;
    assert_eq!(st, 200);
    for t in [&b, &bob_tv.access_token] {
        assert_eq!(
            call(&h, t, Method::GET, "/api/v1/auth/me", None).await.0,
            401
        );
    }
    let b = login(&h, "bob", "reset-password", "bob-web")
        .await
        .unwrap()
        .access_token;

    // Disabling signs out and keeps them out; enabling lets them back in.
    let (st, v) = call(
        &h,
        &h.token,
        Method::PATCH,
        &bob_path,
        Some(json!({"is_disabled": true})),
    )
    .await;
    assert_eq!((st, v["is_disabled"].as_bool()), (200, Some(true)));
    assert_eq!(
        call(&h, &b, Method::GET, "/api/v1/auth/me", None).await.0,
        401
    );
    assert!(login(&h, "bob", "reset-password", "bob-web").await.is_err());
    assert!(h.get::<Vec<SessionDto>>(&sessions_path).await.is_empty());
    call(
        &h,
        &h.token,
        Method::PATCH,
        &bob_path,
        Some(json!({"is_disabled": false})),
    )
    .await;
    let b = login(&h, "bob", "reset-password", "bob-web")
        .await
        .unwrap()
        .access_token;

    // Sub-profiles, managed by an admin, are the user's own.
    let profiles_path = format!("/api/v1/admin/users/{}/profiles", bob.id);
    let (st, kid) = call(
        &h,
        &h.token,
        Method::POST,
        &profiles_path,
        Some(json!({"name": "Kid", "is_kids": true, "max_content_rating": "PG"})),
    )
    .await;
    assert_eq!(st, 201, "{kid}");
    let kid_id = kid["id"].as_str().unwrap().to_string();
    let theirs: Value = common::get(&h.http, format!("{}/api/v1/me/profiles", h.base), &b).await;
    assert_eq!(theirs["profiles"][0]["name"], "Kid");
    let (st, v) = call(
        &h,
        &h.token,
        Method::PUT,
        &format!("{profiles_path}/{kid_id}"),
        Some(json!({"name": "Kiddo", "is_kids": true, "max_content_rating": "G"})),
    )
    .await;
    assert_eq!((st, v["max_content_rating"].as_str()), (200, Some("G")));
    // A profile of someone else's can't be reached through Bob.
    let owners = format!("/api/v1/admin/users/{}/profiles/{kid_id}", owner.id);
    assert_eq!(
        call(&h, &h.token, Method::DELETE, &owners, None).await.0,
        404
    );
    assert_eq!(
        call(
            &h,
            &h.token,
            Method::DELETE,
            &format!("{profiles_path}/{kid_id}"),
            None
        )
        .await
        .0,
        204
    );
    assert!(h.get::<Vec<ProfileDto>>(&profiles_path).await.is_empty());

    // Deleting a user takes their sign-ins with them.
    assert_eq!(
        call(&h, &h.token, Method::DELETE, &bob_path, None).await.0,
        204
    );
    assert_eq!(
        call(&h, &b, Method::GET, "/api/v1/auth/me", None).await.0,
        401
    );
    assert_eq!(
        call(&h, &h.token, Method::GET, &bob_path, None).await.0,
        404
    );
    h.worker.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn presence_and_activity_follow_playback() {
    let media = tempfile::tempdir().unwrap();
    make_video(&media.path().join("Movies/Echo (2010)/Echo (2010).webm"));
    let h = Harness::start(media.path(), None).await;
    h.scan().await;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(90);
    let echo = loop {
        let items: Vec<MediaItemSummaryDto> = h
            .get(&format!("/api/v1/libraries/{}/items", h.library.id))
            .await;
        if let Some(i) = items.into_iter().find(|i| i.title == "Echo") {
            break i;
        }
        assert!(tokio::time::Instant::now() < deadline, "Echo never filed");
        tokio::time::sleep(Duration::from_millis(250)).await;
    };
    let owner: UserDto = h.get("/api/v1/auth/me").await;
    let user_path = format!("/api/v1/admin/users/{}", owner.id);
    let before: UserDto = h.get(&user_path).await;
    assert!(before.last_seen_at.is_some(), "signing in counts as seen");
    assert!(before.watching.is_none());

    // Two heartbeats 5 s of media apart: watching now, and 5 s of play history.
    for pos in [0, 5_000] {
        let (st, _) = call(&h, &h.token, Method::PUT, &format!("/api/v1/progress/{}", echo.id),
            Some(json!({"position_ms": pos, "percent_complete": 0.3, "playback_rate": 1.0, "completed": false,
                        "selected_audio_stream": null, "selected_subtitle_stream": null}))).await;
        assert_eq!(st, 200);
    }
    let users: Vec<UserDto> = h.get("/api/v1/admin/users").await;
    let me = users.iter().find(|u| u.id == owner.id).unwrap();
    let w = me.watching.as_ref().expect("watching now");
    assert_eq!(
        (w.item_id, w.title.as_str(), w.item_kind.as_str()),
        (echo.id, "Echo", "movie")
    );

    let a: UserActivityResponse = h.get(&format!("{user_path}/activity")).await;
    assert_eq!(
        (a.stats.plays, a.stats.watch_ms, a.stats.listen_ms),
        (1, 5_000, 0)
    );
    assert_eq!(a.history.len(), 1);
    assert_eq!(a.history[0].item.id, echo.id);
    let mine: UserActivityResponse = h.get("/api/v1/me/activity").await;
    assert_eq!(mine.history.len(), 1);

    // A sub-profile sees only its own plays.
    let p: ProfileDto = serde_json::from_value(
        h.post(
            "/api/v1/me/profiles",
            json!({"name": "Guest", "is_kids": false}),
        )
        .await,
    )
    .unwrap();
    let guest = login(&h, "admin", "admin-password", "guest-tv")
        .await
        .unwrap()
        .access_token;
    let (st, _) = call(
        &h,
        &guest,
        Method::POST,
        "/api/v1/me/profiles/select",
        Some(json!({"profile_id": p.id, "pin": null, "password": null})),
    )
    .await;
    assert_eq!(st, 200);
    let theirs: UserActivityResponse =
        common::get(&h.http, format!("{}/api/v1/me/activity", h.base), &guest).await;
    assert_eq!((theirs.stats.plays, theirs.history.len()), (0, 0));
    let hist: Vec<Value> =
        common::get(&h.http, format!("{}/api/v1/me/history", h.base), &guest).await;
    assert!(hist.is_empty());
    // A sub-profile can't sign devices out or change the password.
    let any: Uuid = h.get::<Vec<SessionDto>>("/api/v1/me/sessions").await[0].id;
    assert_eq!(
        call(
            &h,
            &guest,
            Method::DELETE,
            &format!("/api/v1/me/sessions/{any}"),
            None
        )
        .await
        .0,
        403
    );
    let devices: Vec<SessionDto> = h.get("/api/v1/me/sessions").await;
    let tv = devices.iter().find(|d| d.device_id == "guest-tv").unwrap();
    assert_eq!(tv.profile_name.as_deref(), Some("Guest"));
    h.worker.shutdown().await;
}
