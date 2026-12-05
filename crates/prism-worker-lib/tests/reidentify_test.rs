//! Re-identify: a library ingested with online matching off is identified again once it is on.
//! Automatic items get looked up; a manual identification is left exactly as it was. Also the
//! per-source "download cloud-only files" switch, and admin-only access to both.

mod common;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::{Query, State};
use axum::routing::get;
use axum::{Json, Router};
use common::{write_mp3, write_pdf, Harness};
use prism_protocol::{
    MediaItemDetailDto, MediaItemSummaryDto, ReadHomeResponse, ReidentifyLibraryResponse, SourceDto,
};
use reqwest::{Method, StatusCode};
use serde_json::{json, Value};

/// Every provider query the mock answered (always with no results).
type Seen = Arc<Mutex<Vec<String>>>;

async fn empty_recordings(
    State(seen): State<Seen>,
    Query(q): Query<HashMap<String, String>>,
) -> Json<Value> {
    seen.lock()
        .unwrap()
        .push(q.get("query").cloned().unwrap_or_default());
    Json(json!({ "recordings": [] }))
}

async fn empty_books(
    State(seen): State<Seen>,
    Query(q): Query<HashMap<String, String>>,
) -> Json<Value> {
    seen.lock().unwrap().push(format!(
        "book:{}",
        q.get("title").cloned().unwrap_or_default()
    ));
    Json(json!({ "docs": [] }))
}

async fn start_mock() -> (String, Seen) {
    let seen: Seen = Arc::default();
    let app = Router::new()
        .route("/recording", get(empty_recordings))
        .route("/search.json", get(empty_books))
        .with_state(seen.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (format!("http://{addr}"), seen)
}

async fn call(
    h: &Harness,
    method: Method,
    path: &str,
    token: Option<&str>,
    body: Value,
) -> (StatusCode, Value) {
    let mut req = h
        .http
        .request(method, format!("{}{path}", h.base))
        .json(&body);
    if let Some(t) = token {
        req = req.bearer_auth(t);
    }
    let resp = req.send().await.unwrap();
    let status = resp.status();
    (status, resp.json().await.unwrap_or(Value::Null))
}

async fn wait_until<T, F, Fut>(what: &str, mut check: F) -> T
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Option<T>>,
{
    let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
    loop {
        if let Some(v) = check().await {
            return v;
        }
        assert!(tokio::time::Instant::now() < deadline, "timed out: {what}");
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

#[tokio::test]
async fn reidentify_redoes_automatic_items_and_leaves_manual_ones() {
    let media = tempfile::tempdir().unwrap();
    let music = media.path().join("Music/Downloads Mix");
    let books = media.path().join("Books");
    std::fs::create_dir_all(&music).unwrap();
    std::fs::create_dir_all(&books).unwrap();
    write_mp3(
        &music.join("- EDRO - Subliminal [Premiere]_1504125383286.mp3"),
        &[],
    );
    write_mp3(&music.join("TheFatRat - Fly Away feat. Anjulie.mp3"), &[]);
    write_pdf(
        &books.join("dune.pdf"),
        &[(20, "Dune")],
        &[("Title", "Dune"), ("Author", "Frank Herbert")],
    );

    let (mock, seen) = start_mock().await;
    let h = Harness::start(media.path(), Some(&mock)).await;
    let admin = h.token.clone();

    // Ingest with online matching off: nothing is looked up.
    let (status, _) = call(
        &h,
        Method::PUT,
        "/api/v1/admin/settings/features",
        Some(&admin),
        json!({ "online_metadata_enabled": false }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    h.scan().await;
    let tracks: Vec<MediaItemSummaryDto> = wait_until("both tracks filed", || async {
        let t: Vec<MediaItemSummaryDto> = h
            .get(&format!(
                "/api/v1/libraries/{}/items?kind=track",
                h.library.id
            ))
            .await;
        let read: ReadHomeResponse = h.get("/api/v1/read/home").await;
        (t.len() == 2 && read.all_books.len() == 1).then_some(t)
    })
    .await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert!(seen.lock().unwrap().is_empty(), "online matching was off");

    // Someone identifies one track by hand.
    let fly = tracks
        .iter()
        .find(|t| t.title.starts_with("Fly Away"))
        .unwrap();
    let (status, body) = call(
        &h,
        Method::POST,
        &format!("/api/v1/items/{}/identify", fly.id),
        Some(&admin),
        json!({
            "provider": "musicbrainz", "external_id": "hand-picked", "item_kind": "track",
            "title": "Fly Away (Hand Picked)", "year": 2017
        }),
    )
    .await;
    assert!(status.is_success(), "{status} {body}");

    // Only admins may re-identify or change a source.
    let (status, _) = call(
        &h,
        Method::POST,
        &format!("/api/v1/admin/libraries/{}/reidentify", h.library.id),
        None,
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _) = call(
        &h,
        Method::POST,
        "/api/v1/admin/users",
        Some(&admin),
        json!({
            "username": "bob", "display_name": "Bob", "password": "bob-password-123",
            "is_admin": false, "max_bitrate_bps": null, "content_rating_limit": null
        }),
    )
    .await;
    assert!(status.is_success());
    let (_, login) = call(
        &h,
        Method::POST,
        "/api/v1/auth/login",
        None,
        json!({
            "username": "bob", "password": "bob-password-123", "device_id": "test-device",
            "device_name": "Test", "platform": "web"
        }),
    )
    .await;
    let bob = login["access_token"].as_str().unwrap().to_string();
    let (status, _) = call(
        &h,
        Method::POST,
        &format!("/api/v1/admin/libraries/{}/reidentify", h.library.id),
        Some(&bob),
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = call(
        &h,
        Method::PATCH,
        &format!("/api/v1/admin/sources/{}", h.source.id),
        Some(&bob),
        json!({ "cloud_download_enabled": false }),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = call(
        &h,
        Method::POST,
        &format!("/api/v1/admin/libraries/{}/reidentify", uuid::Uuid::nil()),
        Some(&admin),
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Online matching on, then re-identify the library.
    call(
        &h,
        Method::PUT,
        "/api/v1/admin/settings/features",
        Some(&admin),
        json!({ "online_metadata_enabled": true }),
    )
    .await;
    let (status, body) = call(
        &h,
        Method::POST,
        &format!("/api/v1/admin/libraries/{}/reidentify", h.library.id),
        Some(&admin),
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let queued: ReidentifyLibraryResponse = serde_json::from_value(body).unwrap();
    let job = wait_until("re-identify job done", || async {
        let jobs: Vec<Value> = h.get("/api/v1/admin/jobs").await;
        jobs.into_iter()
            .find(|j| j["id"] == json!(queued.job_id) && j["state"] == "succeeded")
    })
    .await;
    assert_eq!(job["job_type"], "reidentify_library");
    assert_eq!(job["progress_pct"].as_f64(), Some(100.0));

    // The automatic track and the book were looked up; the hand-identified track was not.
    let queries = wait_until("lookups after re-identify", || async {
        let q = seen.lock().unwrap().clone();
        (q.len() >= 2).then_some(q)
    })
    .await;
    assert!(
        queries
            .iter()
            .any(|q| q.contains("Subliminal") && q.contains("EDRO")),
        "{queries:?}"
    );
    assert!(queries.iter().any(|q| q == "book:Dune"), "{queries:?}");
    assert!(
        !queries.iter().any(|q| q.contains("Fly Away")),
        "manual items are never redone: {queries:?}"
    );

    let fly_after: MediaItemDetailDto = h.get(&format!("/api/v1/items/{}", fly.id)).await;
    assert_eq!(fly_after.summary.title, "Fly Away (Hand Picked)");
    assert_eq!(fly_after.external_ids["musicbrainz"], "hand-picked");
    let tracks_after: Vec<MediaItemSummaryDto> = h
        .get(&format!(
            "/api/v1/libraries/{}/items?kind=track",
            h.library.id
        ))
        .await;
    assert_eq!(
        tracks_after.len(),
        2,
        "re-identify files the same files, no duplicates"
    );
    let edro = tracks_after
        .iter()
        .find(|t| t.title == "Subliminal")
        .unwrap();
    let albums: Vec<MediaItemSummaryDto> = h
        .get(&format!(
            "/api/v1/libraries/{}/items?kind=album",
            h.library.id
        ))
        .await;
    // Each loose download is its own single; re-identify refiles the track onto the same one.
    assert_eq!(albums.len(), 2, "{albums:?}");
    let subliminal = albums.iter().find(|a| a.title == "Subliminal").unwrap();
    assert_eq!(edro.parent_id, Some(subliminal.id));

    // The per-source cloud download switch: on by default, admins can turn it off.
    let sources: Vec<SourceDto> = h.get("/api/v1/admin/sources").await;
    assert!(sources[0].cloud_download_enabled);
    let (status, body) = call(
        &h,
        Method::PATCH,
        &format!("/api/v1/admin/sources/{}", h.source.id),
        Some(&admin),
        json!({ "cloud_download_enabled": false }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let updated: SourceDto = serde_json::from_value(body).unwrap();
    assert!(!updated.cloud_download_enabled);
    let sources: Vec<SourceDto> = h.get("/api/v1/admin/sources").await;
    assert!(!sources[0].cloud_download_enabled);

    h.worker.shutdown().await;
}
