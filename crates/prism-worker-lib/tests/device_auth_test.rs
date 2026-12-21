//! Device-code sign-in tests: start + QR SVG, poll rate-limiting (`slow_down`), start IP
//! rate-limiting (`429`), expiry, decline (`denied`), approval by the right user (member vs
//! admin), kids-profile assignment on approval, and one-time token consumption.

mod common;

use std::time::Duration;

use common::Harness;
use prism_protocol::{
    DeviceCodeLookupResponse, DeviceCodePollResponse, DeviceCodeStartResponse, DeviceCodeStatus,
    ProfileDto, UserDto,
};
use reqwest::StatusCode;
use serde_json::{Value, json};

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn deleting_a_profile_expires_an_approved_tv_code() {
    let media = tempfile::tempdir().unwrap();
    let worker = Harness::start(media.path(), None).await;
    let kids = worker
        .post(
            "/api/v1/me/profiles",
            json!({
                "name":"Kids", "is_kids":true, "max_content_rating":"TV-G"
            }),
        )
        .await;
    let started = worker
        .post(
            "/api/v1/auth/device/start",
            json!({
                "device_id":"kids-tv", "device_name":"Kids TV", "platform":"android_tv"
            }),
        )
        .await;
    worker
        .post(
            "/api/v1/auth/device/approve",
            json!({
                "user_code":started["user_code"], "approve":true, "profile_id":kids["id"]
            }),
        )
        .await;
    let deleted = worker
        .http
        .delete(format!(
            "{}/api/v1/me/profiles/{}",
            worker.base,
            kids["id"].as_str().unwrap()
        ))
        .bearer_auth(&worker.token)
        .send()
        .await
        .unwrap();
    assert_eq!(deleted.status(), StatusCode::NO_CONTENT);
    let poll: DeviceCodePollResponse = serde_json::from_value(
        worker
            .post(
                "/api/v1/auth/device/token",
                json!({"device_code":started["device_code"]}),
            )
            .await,
    )
    .unwrap();
    assert_eq!(poll.status, DeviceCodeStatus::Expired);
    assert!(poll.auth.is_none());
    let keys: i64 =
        sqlx::query_scalar("SELECT count(*) FROM relay_linkage_keys WHERE device_id = 'kids-tv'")
            .fetch_one(worker.worker.state.db.pool())
            .await
            .unwrap();
    assert_eq!(keys, 0);
    worker.worker.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn device_code_expiry_rate_limits_and_approval_by_right_user() {
    let media = tempfile::tempdir().unwrap();
    let h = Harness::start(media.path(), None).await;
    let pool = h.worker.state.db.pool().clone();

    // Create a second non-admin user ("alice") so we verify the TV signs in as the approving user.
    let alice: UserDto = h
        .http
        .post(format!("{}/api/v1/admin/users", h.base))
        .bearer_auth(&h.token)
        .json(&json!({
            "username": "alice",
            "display_name": "Alice Viewer",
            "password": "alice-password-123",
            "is_admin": false,
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let alice_login: Value = h
        .http
        .post(format!("{}/api/v1/auth/login", h.base))
        .json(&json!({
            "username": "alice",
            "password": "alice-password-123",
            "device_id": "alice-phone",
            "device_name": "Alice iPhone",
            "platform": "ios",
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let alice_token = alice_login["access_token"].as_str().unwrap().to_string();

    // Give Alice a Kids profile to verify profile inheritance on the linked TV.
    let kid: ProfileDto = h
        .http
        .post(format!("{}/api/v1/me/profiles", h.base))
        .bearer_auth(&alice_token)
        .json(&json!({"name": "Kids TV", "is_kids": true, "max_content_rating": "TV-G"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();

    // 1. Start a device code and verify QR SVG renders.
    let start_res = h
        .http
        .post(format!("{}/api/v1/auth/device/start", h.base))
        .header("x-forwarded-for", "10.0.0.1")
        .json(&json!({
            "device_id": "living-room-tv",
            "device_name": "Living Room TV",
            "platform": "android_tv",
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(start_res.status(), StatusCode::CREATED);
    let started: DeviceCodeStartResponse = start_res.json().await.unwrap();
    assert_eq!(started.user_code.len(), 9);
    assert!(
        started
            .verification_url_complete
            .contains(&started.user_code)
    );

    let qr = h
        .http
        .get(format!("{}/api/v1/auth/device/qr", h.base))
        .query(&[("data", &started.verification_url_complete)])
        .send()
        .await
        .unwrap();
    assert_eq!(qr.status(), StatusCode::OK);
    assert!(qr.text().await.unwrap().contains("<svg"));

    // 2. First poll -> pending; immediate second poll -> slow_down.
    let p1: DeviceCodePollResponse = h
        .http
        .post(format!("{}/api/v1/auth/device/token", h.base))
        .json(&json!({"device_code": started.device_code}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(p1.status, DeviceCodeStatus::Pending);
    assert!(p1.auth.is_none());

    let p2: DeviceCodePollResponse = h
        .http
        .post(format!("{}/api/v1/auth/device/token", h.base))
        .json(&json!({"device_code": started.device_code}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(p2.status, DeviceCodeStatus::SlowDown);

    // 3. Lookup (case/hyphen-insensitive) and approve as Alice (NOT admin!) with her Kids profile.
    let lower_no_dash = started.user_code.replace('-', "").to_ascii_lowercase();
    let looked_up: DeviceCodeLookupResponse = h
        .http
        .get(format!(
            "{}/api/v1/auth/device/lookup?code={lower_no_dash}",
            h.base
        ))
        .bearer_auth(&alice_token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(looked_up.device_name, "Living Room TV");

    // Alice cannot assign another user's profile.
    let admin_kid: ProfileDto = h
        .http
        .post(format!("{}/api/v1/me/profiles", h.base))
        .bearer_auth(&h.token)
        .json(&json!({"name": "Admin Kid", "is_kids": true, "max_content_rating": "TV-G"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let wrong_prof = h
        .http
        .post(format!("{}/api/v1/auth/device/approve", h.base))
        .bearer_auth(&alice_token)
        .json(&json!({"user_code": started.user_code, "approve": true, "profile_id": admin_kid.id}))
        .send()
        .await
        .unwrap();
    assert_eq!(wrong_prof.status(), StatusCode::NOT_FOUND);

    let app_res = h
        .http
        .post(format!("{}/api/v1/auth/device/approve", h.base))
        .bearer_auth(&alice_token)
        .json(&json!({"user_code": lower_no_dash, "approve": true, "profile_id": kid.id}))
        .send()
        .await
        .unwrap();
    assert_eq!(app_res.status(), StatusCode::NO_CONTENT);

    // Wait past the poll gap, then poll -> Approved as Alice (NOT admin), pinned to Kids TV profile!
    tokio::time::sleep(Duration::from_millis(850)).await;
    let p3: DeviceCodePollResponse = h
        .http
        .post(format!("{}/api/v1/auth/device/token", h.base))
        .json(&json!({"device_code": started.device_code}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(p3.status, DeviceCodeStatus::Approved);
    let tv_auth = p3.auth.expect("auth bundle present");
    assert_eq!(tv_auth.user.id, alice.id);
    assert_eq!(tv_auth.user.username, "alice");
    assert!(!tv_auth.user.is_admin);

    let restrictions: Value = h
        .http
        .get(format!("{}/api/v1/me/restrictions", h.base))
        .bearer_auth(&tv_auth.access_token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        restrictions["profile_id"].as_str(),
        Some(kid.id.to_string().as_str())
    );
    assert_eq!(restrictions["max_content_rating"].as_str(), Some("TV-G"));

    // One-time consumption: polling again with the same device_code answers Expired.
    tokio::time::sleep(Duration::from_millis(850)).await;
    let p4: DeviceCodePollResponse = h
        .http
        .post(format!("{}/api/v1/auth/device/token", h.base))
        .json(&json!({"device_code": started.device_code}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(p4.status, DeviceCodeStatus::Expired);
    assert!(p4.auth.is_none());

    // 4. Expiry: an expired code cannot be approved and polls as Expired.
    let exp: DeviceCodeStartResponse = h
        .http
        .post(format!("{}/api/v1/auth/device/start", h.base))
        .header("x-forwarded-for", "10.0.0.2")
        .json(&json!({"device_id": "bedroom-tv", "device_name": "Bedroom TV", "platform": "apple_tv"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    sqlx::query(
        "UPDATE device_codes SET expires_at = NOW() - INTERVAL '1 second' WHERE user_code = $1",
    )
    .bind(&exp.user_code)
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(
        h.http
            .post(format!("{}/api/v1/auth/device/approve", h.base))
            .bearer_auth(&h.token)
            .json(&json!({"user_code": exp.user_code, "approve": true}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::NOT_FOUND
    );
    let exp_poll: DeviceCodePollResponse = h
        .http
        .post(format!("{}/api/v1/auth/device/token", h.base))
        .json(&json!({"device_code": exp.device_code}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(exp_poll.status, DeviceCodeStatus::Expired);

    // 5. Declining a code answers Denied on poll.
    let dec: DeviceCodeStartResponse = h
        .http
        .post(format!("{}/api/v1/auth/device/start", h.base))
        .header("x-forwarded-for", "10.0.0.2")
        .json(&json!({"device_id": "guest-tv", "device_name": "Guest TV", "platform": "web_tv"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        h.http
            .post(format!("{}/api/v1/auth/device/approve", h.base))
            .bearer_auth(&h.token)
            .json(&json!({"user_code": dec.user_code, "approve": false}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::NO_CONTENT
    );
    let dec_poll: DeviceCodePollResponse = h
        .http
        .post(format!("{}/api/v1/auth/device/token", h.base))
        .json(&json!({"device_code": dec.device_code}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(dec_poll.status, DeviceCodeStatus::Denied);

    // 6. Start rate limit: > 15 starts per minute from one IP answers 429 Too Many Requests.
    let mut saw_429 = false;
    for i in 0..20 {
        let res = h
            .http
            .post(format!("{}/api/v1/auth/device/start", h.base))
            .header("x-forwarded-for", "10.0.0.99")
            .json(&json!({"device_id": format!("tv-{i}"), "device_name": "TV", "platform": "tv"}))
            .send()
            .await
            .unwrap();
        if res.status() == StatusCode::TOO_MANY_REQUESTS {
            saw_429 = true;
            break;
        }
    }
    assert!(saw_429, "expected 429 after 15 starts/minute from one IP");

    h.worker.shutdown().await;
}
