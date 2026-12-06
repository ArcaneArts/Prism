//! Per-user, per-item playback preferences (`playback_rate` and `skip_silence`).

mod common;

use common::Harness;
use reqwest::StatusCode;
use serde_json::{Value, json};
use uuid::Uuid;

async fn insert_audiobook(h: &Harness, library_id: Uuid, title: &str, rating: Option<&str>) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query(
        r#"
        INSERT INTO media_items (id, library_id, item_kind, client_tab, identification_state, title, sort_title, content_rating)
        VALUES ($1, $2, 'audiobook', 'listen', 'identified', $3, $3, $4)
        "#,
    )
    .bind(id)
    .bind(library_id)
    .bind(title)
    .bind(rating)
    .execute(h.worker.state.db.pool())
    .await
    .unwrap();
    id
}

async fn put_json(h: &Harness, path: &str, body: Value) -> Value {
    let text = h
        .http
        .put(format!("{}{path}", h.base))
        .bearer_auth(&h.token)
        .json(&body)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .text()
        .await
        .unwrap();
    if text.trim().is_empty() {
        Value::Null
    } else {
        serde_json::from_str(&text).unwrap()
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn per_book_speed_skip_silence_isolation_and_kids_limits() {
    let media = tempfile::tempdir().unwrap();
    let h = Harness::start(media.path(), None).await;
    let lib_id = h.library.id;

    let dune = insert_audiobook(&h, lib_id, "Dune", Some("G")).await;
    let neuromancer = insert_audiobook(&h, lib_id, "Neuromancer", Some("R")).await;

    // Defaults: no speed override, skip_silence off.
    let initial: Value = h.get(&format!("/api/v1/items/{dune}/prefs")).await;
    assert_eq!(initial, json!({ "playback_rate": null, "skip_silence": false }));

    // Save independent preferences for two books.
    let saved_dune = put_json(
        &h,
        &format!("/api/v1/items/{dune}/prefs"),
        json!({ "playback_rate": 1.75, "skip_silence": true }),
    )
    .await;
    assert_eq!(saved_dune, json!({ "playback_rate": 1.75, "skip_silence": true }));

    let saved_neuro = put_json(
        &h,
        &format!("/api/v1/items/{neuromancer}/prefs"),
        json!({ "playback_rate": 1.25, "skip_silence": false }),
    )
    .await;
    assert_eq!(saved_neuro, json!({ "playback_rate": 1.25, "skip_silence": false }));

    // Partial update preserves the other field.
    let partial = put_json(
        &h,
        &format!("/api/v1/items/{dune}/prefs"),
        json!({ "playback_rate": null, "skip_silence": false }),
    )
    .await;
    assert_eq!(partial, json!({ "playback_rate": 1.75, "skip_silence": false }));

    // Out-of-range speed is refused.
    let bad = h
        .http
        .put(format!("{}/api/v1/items/{dune}/prefs", h.base))
        .bearer_auth(&h.token)
        .json(&json!({ "playback_rate": 9.0, "skip_silence": null }))
        .send()
        .await
        .unwrap();
    assert_eq!(bad.status(), StatusCode::BAD_REQUEST);

    // Another user sees their own clean defaults, not admin's overrides.
    let member_user = h
        .post(
            "/api/v1/admin/users",
            json!({
                "username": "bob",
                "display_name": "Bob",
                "password": "bob-password-123",
                "is_admin": false,
                "max_content_rating": null,
                "max_bitrate_bps": null,
            }),
        )
        .await;
    let bob_id = member_user["id"].as_str().unwrap();
    let _ = put_json(
        &h,
        &format!("/api/v1/admin/users/{bob_id}/permissions"),
        json!({ "permissions": [{ "library_id": lib_id, "access_level": "read", "can_delete": false, "can_download": true }] }),
    )
    .await;
    let bob_login: Value = h
        .http
        .post(format!("{}/api/v1/auth/login", h.base))
        .json(&json!({
            "username": "bob",
            "password": "bob-password-123",
            "device_id": "bob-web",
            "device_name": "Bob Web",
            "platform": "web",
        }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let bob_tok = bob_login["access_token"].as_str().unwrap();
    let bob_dune: Value = h
        .http
        .get(format!("{}/api/v1/items/{dune}/prefs", h.base))
        .bearer_auth(bob_tok)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(bob_dune, json!({ "playback_rate": null, "skip_silence": false }));

    // Kids profile cannot read or write prefs on an R-rated audiobook.
    let kid_profile = h
        .post(
            "/api/v1/me/profiles",
            json!({
                "name": "Kiddo",
                "is_kids": true,
                "max_content_rating": "G",
                "allow_unrated": false,
            }),
        )
        .await;
    let kid_id = kid_profile["id"].as_str().unwrap();
    let _ = h
        .post("/api/v1/me/profiles/select", json!({ "profile_id": kid_id }))
        .await;
    let blocked = h
        .http
        .get(format!("{}/api/v1/items/{neuromancer}/prefs", h.base))
        .bearer_auth(&h.token)
        .send()
        .await
        .unwrap();
    assert_eq!(blocked.status(), StatusCode::FORBIDDEN);
    let allowed = h
        .http
        .get(format!("{}/api/v1/items/{dune}/prefs", h.base))
        .bearer_auth(&h.token)
        .send()
        .await
        .unwrap();
    assert_eq!(allowed.status(), StatusCode::OK);

    h.worker.shutdown().await;
}
