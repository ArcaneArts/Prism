//! Shared collections: across libraries, a 2x2 cover from the first four items, each viewer
//! seeing only what their libraries hold, owners and admins changing them, and collections
//! Prism made staying deleted.

mod common;

use std::time::Duration;

use common::Harness;
use prism_db::repos::collections as collections_repo;
use prism_protocol::{AuthResponse, CollectionDetailResponse, CollectionDto};
use reqwest::Method;
use serde_json::{json, Value};
use uuid::Uuid;

/// A 1x1 PNG.
const PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4,
    0x89, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0xF8, 0xCF, 0xC0, 0xF0,
    0x1F, 0x00, 0x05, 0x00, 0x01, 0xFF, 0x89, 0x99, 0x3D, 0x1D, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
    0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
];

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
    if let Some(body) = body {
        req = req.json(&body);
    }
    let resp = req.send().await.unwrap();
    let status = resp.status().as_u16();
    (status, resp.json().await.unwrap_or(Value::Null))
}

async fn ok<T: serde::de::DeserializeOwned>(
    h: &Harness,
    token: &str,
    method: Method,
    path: &str,
    body: Option<Value>,
) -> T {
    let (status, v) = call(h, token, method, path, body).await;
    assert!((200..300).contains(&status), "{path}: {status} {v}");
    serde_json::from_value(v).unwrap()
}

/// Video items in a library, by title.
async fn videos(h: &Harness, library: Uuid, want: usize) -> Vec<(Uuid, String)> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    loop {
        let rows: Vec<(Uuid, String)> = sqlx::query_as(
            "SELECT id, title FROM media_items WHERE library_id = $1
               AND item_kind IN ('movie', 'unclassified_video') ORDER BY title",
        )
        .bind(library)
        .fetch_all(h.worker.state.db.pool())
        .await
        .unwrap();
        if rows.len() >= want {
            return rows;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "only {} videos filed in {library}",
            rows.len()
        );
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

#[tokio::test]
async fn collections_are_shared_span_libraries_and_cover_with_four_posters() {
    let media = tempfile::tempdir().unwrap();
    for name in ["Alpha (2001).mkv", "Bravo (2002).mkv", "Charlie (2003).mkv"] {
        std::fs::write(media.path().join(name), b"not really a video").unwrap();
    }
    let other = tempfile::tempdir().unwrap();
    for name in ["Delta (2004).mkv", "Echo (2005).mkv"] {
        std::fs::write(other.path().join(name), b"not really a video").unwrap();
    }
    let h = Harness::start(media.path(), None).await;
    let admin = h.token.clone();
    h.scan().await;

    let src = h
        .post(
            "/api/v1/admin/sources",
            json!({ "name": "Other", "driver_kind": "local_fs", "storage_connection_id": null,
                    "root_path_or_prefix": other.path().to_string_lossy(), "access_mode": "read_write" }),
        )
        .await;
    let lib_b = h
        .post(
            "/api/v1/admin/libraries",
            json!({ "name": "Other films", "content_type": "mixed", "description": null,
                    "default_upload_source_id": null, "default_upload_subpath": null,
                    "sources": [{ "source_id": src["id"], "priority": 0, "include_globs": [],
                                  "exclude_globs": [], "allow_uploads": true }] }),
        )
        .await;
    let lib_b: Uuid = lib_b["id"].as_str().unwrap().parse().unwrap();
    let a_items = videos(&h, h.library.id, 3).await;
    let b_items = videos(&h, lib_b, 2).await;
    let id = |items: &[(Uuid, String)], title: &str| {
        items.iter().find(|(_, t)| t.contains(title)).unwrap().0
    };
    let (alpha, bravo, charlie) = (
        id(&a_items, "Alpha"),
        id(&a_items, "Bravo"),
        id(&a_items, "Charlie"),
    );
    let (delta, echo) = (id(&b_items, "Delta"), id(&b_items, "Echo"));

    // Bob can open the first library only.
    let bob_user: Value = ok(
        &h,
        &admin,
        Method::POST,
        "/api/v1/admin/users",
        Some(json!({"username": "bob", "display_name": "Bob", "password": "bob-password", "is_admin": false})),
    )
    .await;
    let (status, _) = call(
        &h,
        &admin,
        Method::PUT,
        &format!("/api/v1/admin/users/{}/permissions", bob_user["id"].as_str().unwrap()),
        Some(json!({"permissions": [{"library_id": h.library.id, "access_level": "read", "can_delete": false, "can_download": true}]})),
    )
    .await;
    assert!((200..300).contains(&status));
    let bob: AuthResponse = h
        .http
        .post(format!("{}/api/v1/auth/login", h.base))
        .json(&json!({"username": "bob", "password": "bob-password", "device_id": "dev-bob", "device_name": "t", "platform": "web"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let bob = bob.access_token;

    // A collection across both libraries: the cover is its first four items, in order.
    let mix: CollectionDetailResponse = ok(
        &h,
        &admin,
        Method::POST,
        "/api/v1/collections",
        Some(json!({"name": "Mix", "overview": null, "item_ids": [delta, alpha, echo, bravo, charlie]})),
    )
    .await;
    let cid = mix.collection.id;
    assert_eq!(mix.items.len(), 5);
    let cover: Vec<Uuid> = mix.collection.cover.iter().map(|c| c.item_id).collect();
    assert_eq!(cover, [delta, alpha, echo, bravo]);
    assert!(mix.collection.can_edit);

    // Reordering moves the cover with it.
    let re: CollectionDetailResponse = ok(
        &h,
        &admin,
        Method::PUT,
        &format!("/api/v1/collections/{cid}/order"),
        Some(json!({"item_ids": [charlie, echo]})),
    )
    .await;
    let order: Vec<Uuid> = re.items.iter().map(|i| i.id).collect();
    assert_eq!(order, [charlie, echo, delta, alpha, bravo]);
    let cover: Vec<Uuid> = re.collection.cover.iter().map(|c| c.item_id).collect();
    assert_eq!(cover, [charlie, echo, delta, alpha]);

    // Bob sees it too, holding only the first library's films, and can't change it.
    let bob_list: Vec<CollectionDto> = ok(&h, &bob, Method::GET, "/api/v1/collections", None).await;
    let seen = bob_list
        .iter()
        .find(|c| c.id == cid)
        .expect("shared with everyone");
    assert_eq!(seen.item_count, 3);
    let cover: Vec<Uuid> = seen.cover.iter().map(|c| c.item_id).collect();
    assert_eq!(cover, [charlie, alpha, bravo]);
    assert!(!seen.can_edit);
    assert_eq!(seen.owner_name.as_deref(), Some("Admin"));
    let (status, _) = call(
        &h,
        &bob,
        Method::PATCH,
        &format!("/api/v1/collections/{cid}"),
        Some(json!({"name": "Mine now"})),
    )
    .await;
    assert_eq!(status, 403);

    // One that only holds films Bob can't open is hidden from him.
    let only_b: CollectionDetailResponse = ok(
        &h,
        &admin,
        Method::POST,
        "/api/v1/collections",
        Some(json!({"name": "Other only", "overview": null, "item_ids": [delta, echo]})),
    )
    .await;
    let bob_list: Vec<CollectionDto> = ok(&h, &bob, Method::GET, "/api/v1/collections", None).await;
    assert!(bob_list.iter().all(|c| c.id != only_b.collection.id));
    let (status, _) = call(
        &h,
        &bob,
        Method::GET,
        &format!("/api/v1/collections/{}", only_b.collection.id),
        None,
    )
    .await;
    assert_eq!(status, 404);

    // Bob's own empty collection shows for him to fill; nobody else sees it until it has items.
    let empty: CollectionDetailResponse = ok(
        &h,
        &bob,
        Method::POST,
        "/api/v1/collections",
        Some(json!({"name": "Bob's picks", "overview": null, "item_ids": []})),
    )
    .await;
    let bob_list: Vec<CollectionDto> = ok(&h, &bob, Method::GET, "/api/v1/collections", None).await;
    assert!(bob_list
        .iter()
        .any(|c| c.id == empty.collection.id && c.can_edit));
    let admin_list: Vec<CollectionDto> =
        ok(&h, &admin, Method::GET, "/api/v1/collections", None).await;
    assert!(
        admin_list.iter().any(|c| c.id == empty.collection.id),
        "admins can edit it, so they see it"
    );
    let home: Value = ok(&h, &bob, Method::GET, "/api/v1/watch/home", None).await;
    assert!(
        home["collections"]
            .as_array()
            .unwrap()
            .iter()
            .all(|c| c["name"] != "Bob's picks"),
        "the Watch home row leaves out empty collections"
    );
    let added: CollectionDetailResponse = ok(
        &h,
        &bob,
        Method::POST,
        &format!("/api/v1/collections/{}/items", empty.collection.id),
        Some(json!({"item_id": bravo, "position": null})),
    )
    .await;
    assert_eq!(added.items.len(), 1);
    // Bob can't add a film he can't open.
    let (status, _) = call(
        &h,
        &bob,
        Method::POST,
        &format!("/api/v1/collections/{}/items", empty.collection.id),
        Some(json!({"item_id": delta, "position": null})),
    )
    .await;
    assert_eq!(status, 404);

    // Name, picture and color; null clears one.
    let picture: Value = h
        .http
        .post(format!("{}/api/v1/images", h.base))
        .bearer_auth(&admin)
        .header("Content-Type", "image/png")
        .body(PNG.to_vec())
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let pic = picture["artifact_id"].as_str().unwrap();
    let patched: CollectionDetailResponse = ok(
        &h,
        &admin,
        Method::PATCH,
        &format!("/api/v1/collections/{cid}"),
        Some(json!({"name": "Mixtape", "image_artifact_id": pic, "color": "#F97316", "overview": "Five films"})),
    )
    .await;
    assert_eq!(patched.collection.name, "Mixtape");
    assert_eq!(patched.collection.color.as_deref(), Some("#f97316"));
    assert_eq!(patched.collection.overview.as_deref(), Some("Five films"));
    assert_eq!(
        patched
            .collection
            .image_artifact_id
            .map(|u| u.to_string())
            .as_deref(),
        Some(pic)
    );
    let patched: CollectionDetailResponse = ok(
        &h,
        &admin,
        Method::PATCH,
        &format!("/api/v1/collections/{cid}"),
        Some(json!({"color": null})),
    )
    .await;
    assert_eq!(patched.collection.color, None);
    assert!(patched.collection.image_artifact_id.is_some());
    let (status, _) = call(
        &h,
        &admin,
        Method::PATCH,
        &format!("/api/v1/collections/{cid}"),
        Some(json!({"color": "orange"})),
    )
    .await;
    assert_eq!(status, 400);

    // Collections Prism made stay deleted.
    let pool = h.worker.state.db.pool();
    let tmdb = collections_repo::upsert_tmdb_collection(pool, "777", "Saga", None)
        .await
        .unwrap()
        .unwrap();
    collections_repo::add_collection_item(pool, tmdb.id, alpha, None)
        .await
        .unwrap();
    let auto = collections_repo::upsert_auto_collection(pool, "bravo", "Bravo")
        .await
        .unwrap()
        .unwrap();
    collections_repo::add_collection_item(pool, auto.id, bravo, None)
        .await
        .unwrap();
    let (status, _) = call(
        &h,
        &bob,
        Method::DELETE,
        &format!("/api/v1/collections/{}", tmdb.id),
        None,
    )
    .await;
    assert_eq!(status, 403, "only admins delete what Prism made");
    for c in [tmdb.id, auto.id] {
        let (status, _) = call(
            &h,
            &admin,
            Method::DELETE,
            &format!("/api/v1/collections/{c}"),
            None,
        )
        .await;
        assert_eq!(status, 204);
    }
    assert!(
        collections_repo::upsert_tmdb_collection(pool, "777", "Saga", None)
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        collections_repo::upsert_auto_collection(pool, "bravo", "Bravo")
            .await
            .unwrap()
            .is_none()
    );
    // A person's own collection isn't remembered when deleted.
    let (status, _) = call(
        &h,
        &bob,
        Method::DELETE,
        &format!("/api/v1/collections/{}", empty.collection.id),
        None,
    )
    .await;
    assert_eq!(status, 204);
    let dismissed: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM dismissed_collections")
        .fetch_one(pool)
        .await
        .unwrap();
    assert_eq!(dismissed, 2);

    h.worker.shutdown().await;
}
