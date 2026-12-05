//! Library and user pictures and colors, and the library stats behind the library cards.

mod common;

use common::Harness;
use prism_protocol::{LibraryDto, LibraryStatsDto, UserDto};
use serde_json::{json, Value};

/// A 1x1 PNG.
const PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4,
    0x89, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0xF8, 0xCF, 0xC0, 0xF0,
    0x1F, 0x00, 0x05, 0x00, 0x01, 0xFF, 0x89, 0x99, 0x3D, 0x1D, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
    0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
];

async fn send(h: &Harness, method: reqwest::Method, path: &str, body: Value) -> (u16, Value) {
    let resp = h
        .http
        .request(method, format!("{}{path}", h.base))
        .bearer_auth(&h.token)
        .json(&body)
        .send()
        .await
        .unwrap();
    let status = resp.status().as_u16();
    (status, resp.json().await.unwrap_or(Value::Null))
}

async fn upload(h: &Harness, bytes: &[u8]) -> (u16, Value) {
    let resp = h
        .http
        .post(format!("{}/api/v1/images", h.base))
        .bearer_auth(&h.token)
        .header("Content-Type", "image/png")
        .body(bytes.to_vec())
        .send()
        .await
        .unwrap();
    let status = resp.status().as_u16();
    (status, resp.json().await.unwrap_or(Value::Null))
}

#[tokio::test]
async fn libraries_and_users_carry_a_picture_and_a_color() {
    let media = tempfile::tempdir().unwrap();
    std::fs::write(media.path().join("notes.txt"), b"twelve bytes").unwrap();
    let h = Harness::start(media.path(), None).await;
    h.scan().await;

    // A picture is stored once, however often it's uploaded; anything else is refused.
    let (status, first) = upload(&h, PNG).await;
    assert_eq!(status, 200, "{first}");
    let (_, again) = upload(&h, PNG).await;
    assert_eq!(first["artifact_id"], again["artifact_id"]);
    let (status, _) = upload(&h, b"<svg xmlns='http://www.w3.org/2000/svg'/>").await;
    assert_eq!(status, 400);
    let picture = first["artifact_id"].as_str().unwrap().to_string();
    let served = h
        .http
        .get(format!("{}/api/v1/artifacts/{picture}", h.base))
        .bearer_auth(&h.token)
        .send()
        .await
        .unwrap();
    assert_eq!(served.headers()["content-type"], "image/png");

    // A library takes a picture and a color; null clears one and leaves the other.
    let lib_path = format!("/api/v1/admin/libraries/{}", h.library.id);
    let (status, lib) = send(
        &h,
        reqwest::Method::PATCH,
        &lib_path,
        json!({ "image_artifact_id": picture, "color": "#8B5CF6", "name": "Home" }),
    )
    .await;
    assert_eq!(status, 200, "{lib}");
    let lib: LibraryDto = serde_json::from_value(lib).unwrap();
    assert_eq!(lib.name, "Home");
    assert_eq!(lib.color.as_deref(), Some("#8b5cf6"));
    assert_eq!(
        lib.image_artifact_id.map(|u| u.to_string()),
        Some(picture.clone())
    );
    let (_, lib) = send(
        &h,
        reqwest::Method::PATCH,
        &lib_path,
        json!({ "color": null }),
    )
    .await;
    let lib: LibraryDto = serde_json::from_value(lib).unwrap();
    assert_eq!(lib.color, None);
    assert!(
        lib.image_artifact_id.is_some(),
        "clearing the color keeps the picture"
    );
    let (status, _) = send(
        &h,
        reqwest::Method::PATCH,
        &lib_path,
        json!({ "color": "purple" }),
    )
    .await;
    assert_eq!(status, 400);
    let listed: Vec<LibraryDto> = h.get("/api/v1/libraries").await;
    assert!(listed[0].image_artifact_id.is_some());

    // The account's own picture and color, and an admin setting them for someone.
    let (status, me) = send(
        &h,
        reqwest::Method::PATCH,
        "/api/v1/me",
        json!({ "avatar_artifact_id": picture, "color": "#1ed760" }),
    )
    .await;
    assert_eq!(status, 200, "{me}");
    let me: UserDto = serde_json::from_value(me).unwrap();
    assert_eq!(me.color.as_deref(), Some("#1ed760"));
    let fetched: UserDto = h.get("/api/v1/auth/me").await;
    assert_eq!(fetched.avatar_artifact_id, me.avatar_artifact_id);
    let (_, cleared) = send(
        &h,
        reqwest::Method::PATCH,
        &format!("/api/v1/admin/users/{}/appearance", me.id),
        json!({ "avatar_artifact_id": null }),
    )
    .await;
    let cleared: UserDto = serde_json::from_value(cleared).unwrap();
    assert_eq!(cleared.avatar_artifact_id, None);
    assert_eq!(cleared.color.as_deref(), Some("#1ed760"));

    // Stats: the scanned file and its size, through the library's one source.
    let stats: Vec<LibraryStatsDto> = h.get("/api/v1/admin/library-stats").await;
    assert_eq!(stats.len(), 1);
    assert_eq!(stats[0].library_id, h.library.id);
    assert_eq!(stats[0].file_count, 1);
    assert_eq!(stats[0].total_bytes, 12);
    assert_eq!(stats[0].sources.len(), 1);
    assert_eq!(stats[0].sources[0].source_id, h.source.id);

    // Storage attached to a library later is scanned right away.
    let more = tempfile::tempdir().unwrap();
    std::fs::write(more.path().join("more.txt"), b"seven b").unwrap();
    let lib = h
        .post(
            "/api/v1/admin/libraries",
            json!({ "name": "Later", "content_type": "mixed", "description": null,
                    "default_upload_source_id": null, "default_upload_subpath": null, "sources": [] }),
        )
        .await;
    let src = h
        .post(
            "/api/v1/admin/sources",
            json!({ "name": "More", "driver_kind": "local_fs", "storage_connection_id": null,
                    "root_path_or_prefix": more.path().to_string_lossy(), "access_mode": "read_write" }),
        )
        .await;
    let (status, _) = send(
        &h,
        reqwest::Method::PUT,
        &format!(
            "/api/v1/admin/libraries/{}/sources",
            lib["id"].as_str().unwrap()
        ),
        json!({ "sources": [{ "source_id": src["id"], "priority": 0, "include_globs": [],
                              "exclude_globs": [], "allow_uploads": true }] }),
    )
    .await;
    assert_eq!(status, 204);
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        let stats: Vec<LibraryStatsDto> = h.get("/api/v1/admin/library-stats").await;
        let later = stats
            .iter()
            .find(|s| s.library_id.to_string() == lib["id"].as_str().unwrap())
            .unwrap();
        if later.file_count == 1 {
            assert_eq!(later.total_bytes, 7);
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "attached storage was never scanned"
        );
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    }
    h.worker.shutdown().await;
}
