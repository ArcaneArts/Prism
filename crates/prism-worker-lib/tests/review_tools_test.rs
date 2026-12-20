//! Review tools, end to end against mock TVmaze and Audnexus:
//! - the metadata editor changes an audiobook's details and cover and locks it, and Rescan all
//!   leaves the edit alone (an unlocked edit is redone from the file);
//! - artwork is offered from the item's catalogs, only offered pictures are fetched, and an
//!   uploaded picture can be the cover;
//! - fields that don't belong to the kind are refused;
//! - Fix match on a show re-files its episodes and extras under the chosen show;
//! - Pending groups a show's episodes, names the group at once, and accepts suggestions in bulk.

mod common;

use std::collections::HashMap;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use axum::extract::{Path as UrlPath, Query};
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use common::Harness;
use prism_core::WorkerRuntimeConfig;
use reqwest::Method;
use serde_json::{json, Value};
use tokio::time::Instant;
use uuid::Uuid;

/// A 1×1 PNG.
const PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0a, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x00, 0x01, 0x00, 0x00,
    0x05, 0x00, 0x01, 0x0d, 0x0a, 0x2d, 0xb4, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae,
    0x42, 0x60, 0x82,
];

/// `(id, name, episodes in season 1)`.
const SHOWS: &[(u64, &str, i32)] = &[
    (21, "Comet Watch", 3),
    (22, "Comet Watchers", 3),
    (23, "Night Market", 4),
];

fn words(s: &str) -> Vec<String> {
    s.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect()
}

fn show_json(id: u64) -> Value {
    let (_, name, _) = SHOWS.iter().find(|s| s.0 == id).copied().unwrap();
    json!({"id": id, "name": name, "premiered": "2020-01-01", "summary": "", "status": "Ended",
           "genres": [], "rating": {"average": 7.0}, "image": null,
           "network": {"name": "Net", "country": {"code": "US"}}})
}

fn episode_json(id: u64, season: i32, number: i32) -> Value {
    json!({"id": id * 1000 + number as u64, "name": format!("Part {number}"), "season": season,
           "number": number, "airdate": "2020-01-01", "runtime": 30, "summary": "", "image": null})
}

async fn start_mock() -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let art = base.clone();
    let book_art = base.clone();
    let app = Router::new()
        .route(
            "/tvmaze/search/shows",
            get(|Query(q): Query<HashMap<String, String>>| async move {
                let query = words(q.get("q").map(String::as_str).unwrap_or(""));
                // Whole names only, so `night bazaar` finds nothing and waits in Pending.
                let hits: Vec<Value> = SHOWS
                    .iter()
                    .filter(|(_, name, _)| words(name) == query)
                    .map(|(id, _, _)| json!({"score": 1.0, "show": show_json(*id)}))
                    .collect();
                Json(Value::Array(hits))
            }),
        )
        .route(
            "/tvmaze/shows/{id}",
            get(|UrlPath(id): UrlPath<u64>| async move { Json(show_json(id)) }),
        )
        .route(
            "/tvmaze/shows/{id}/images",
            get(move |UrlPath(id): UrlPath<u64>| {
                let art = art.clone();
                async move {
                    Json(json!([
                        {"type": "poster", "main": true, "resolutions": {
                            "original": {"url": format!("{art}/art/show-{id}-poster.png"), "width": 680, "height": 1000}}},
                        {"type": "background", "main": true, "resolutions": {
                            "original": {"url": format!("{art}/art/show-{id}-background.png"), "width": 1920, "height": 1080}}},
                        {"type": "banner", "main": false, "resolutions": {
                            "original": {"url": format!("{art}/art/show-{id}-banner.png")}}}
                    ]))
                }
            }),
        )
        .route("/tvmaze/shows/{id}/akas", get(|| async { Json(json!([])) }))
        .route(
            "/tvmaze/shows/{id}/episodes",
            get(|UrlPath(id): UrlPath<u64>| async move {
                let count = SHOWS.iter().find(|s| s.0 == id).unwrap().2;
                Json(Value::Array(
                    (1..=count).map(|n| episode_json(id, 1, n)).collect(),
                ))
            }),
        )
        .route(
            "/tvmaze/shows/{id}/episodebynumber",
            get(
                |UrlPath(id): UrlPath<u64>, Query(q): Query<HashMap<String, String>>| async move {
                    let season: i32 = q["season"].parse().unwrap();
                    let number: i32 = q["number"].parse().unwrap();
                    Json(episode_json(id, season, number))
                },
            ),
        )
        .route(
            "/audnexus/books/{asin}",
            get(move |UrlPath(asin): UrlPath<String>| {
                let art = book_art.clone();
                async move {
                    if asin != "B0EDIT0001" {
                        return (StatusCode::NOT_FOUND, Json(json!({})));
                    }
                    (
                        StatusCode::OK,
                        Json(json!({
                            "asin": asin, "title": "The Glass Orbit",
                            "authors": [{"name": "Mara Quill"}], "narrators": [{"name": "Theo Lark"}],
                            "releaseDate": "2022-03-01T00:00:00.000Z",
                            "image": format!("{art}/art/glass-orbit.png"),
                            "summary": "<p>A ring of glass.</p>"
                        })),
                    )
                }
            }),
        )
        .route(
            "/audnexus/books/{asin}/chapters",
            get(|| async { (StatusCode::NOT_FOUND, Json(json!({}))) }),
        )
        .route(
            "/audible/1.0/catalog/products",
            get(|| async { Json(json!({"products": []})) }),
        )
        .route(
            "/art/{name}",
            get(|| async { ([("content-type", "image/png")], PNG.to_vec()) }),
        );
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    base
}

/// A silent AAC audiobook of `secs` seconds.
fn write_m4b(path: &Path, secs: u32) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let status = Command::new("ffmpeg")
        .args(["-loglevel", "error", "-y", "-f", "lavfi"])
        .args(["-i", "anullsrc=r=22050:cl=mono", "-t", &secs.to_string()])
        .args(["-c:a", "aac", "-b:a", "16k", "-f", "mp4"])
        .arg(path)
        .status()
        .expect("run ffmpeg");
    assert!(status.success());
}

fn touch(root: &Path, rel: &str, fill: u8) {
    let path = root.join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, vec![fill; 4096]).unwrap();
}

async fn wait_until<T>(what: &str, mut check: impl AsyncFnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + Duration::from_secs(90);
    loop {
        if let Some(v) = check().await {
            return v;
        }
        assert!(Instant::now() < deadline, "{what} never happened");
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

async fn call(h: &Harness, method: Method, path: &str, body: Option<Value>) -> (StatusCode, Value) {
    let mut req = h
        .http
        .request(method, format!("{}{path}", h.base))
        .bearer_auth(&h.token);
    if let Some(body) = body {
        req = req.json(&body);
    }
    let resp = req.send().await.unwrap();
    let status = StatusCode::from_u16(resp.status().as_u16()).unwrap();
    let text = resp.text().await.unwrap();
    (
        status,
        serde_json::from_str(&text).unwrap_or(Value::String(text)),
    )
}

async fn item_id(h: &Harness, kind: &str, title: &str) -> Option<Uuid> {
    sqlx::query_scalar(
        "SELECT id FROM media_items WHERE library_id = $1 AND item_kind = $2 AND title = $3",
    )
    .bind(h.library.id)
    .bind(kind)
    .bind(title)
    .fetch_optional(h.worker.state.db.pool())
    .await
    .unwrap()
}

/// `(show's tvmaze id, season, episode)` a file is filed under.
async fn filed_as(h: &Harness, filename: &str) -> Option<(String, i32, i32)> {
    sqlx::query_as(
        "SELECT series.external_ids ->> 'tvmaze', ed.season_number, ed.episode_number
         FROM media_files mf
         JOIN source_objects so ON so.id = mf.source_object_id
         JOIN media_items ep ON ep.id = mf.item_id AND ep.item_kind = 'episode'
         JOIN episode_details ed ON ed.item_id = ep.id
         JOIN media_items season ON season.id = ep.parent_id
         JOIN media_items series ON series.id = season.parent_id
         WHERE so.filename = $1",
    )
    .bind(filename)
    .fetch_optional(h.worker.state.db.pool())
    .await
    .unwrap()
}

async fn rescan_all(h: &Harness) {
    let (status, body) = call(
        h,
        Method::POST,
        &format!("/api/v1/admin/libraries/{}/reidentify", h.library.id),
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let job_id = body["job_id"].clone();
    wait_until("Rescan all", || async {
        let jobs: Vec<Value> = h.get("/api/v1/admin/jobs").await;
        jobs.into_iter()
            .find(|j| j["id"] == job_id && j["state"] == "succeeded")
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn editor_fix_match_and_pending_bulk_actions() {
    let media = tempfile::tempdir().unwrap();
    let root = media.path();
    write_m4b(
        &root.join("Audiobooks/Mara Quill - The Glass Orbit [B0EDIT0001].m4b"),
        30,
    );
    write_m4b(&root.join("Audiobooks/Theo Lark - Quiet Rivers.m4b"), 30);
    for (i, rel) in [
        "TV/Comet Watch/Season 01/Comet Watch S01E01.mkv",
        "TV/Comet Watch/Season 01/Comet Watch S01E02.mkv",
        "TV/Comet Watch/Featurettes/Making Comets.mkv",
        "Downloads/night.bazaar.s01e01.mkv",
        "Downloads/night.bazaar.s01e02.mkv",
        "Downloads/night.bazaar.s01e03.mkv",
    ]
    .iter()
    .enumerate()
    {
        touch(root, rel, i as u8 + 1);
    }

    let mock = start_mock().await;
    let nowhere = Some("http://127.0.0.1:9".to_string());
    let h = Harness::start_with(
        root,
        WorkerRuntimeConfig {
            tvmaze_api_base_url: Some(format!("{mock}/tvmaze")),
            audnexus_api_base_url: Some(format!("{mock}/audnexus")),
            audible_api_base_url: Some(format!("{mock}/audible")),
            tmdb_api_base_url: nowhere.clone(),
            musicbrainz_api_base_url: nowhere.clone(),
            coverart_api_base_url: nowhere.clone(),
            openlibrary_api_base_url: nowhere.clone(),
            lrclib_api_base_url: nowhere.clone(),
            deezer_api_base_url: nowhere.clone(),
            itunes_api_base_url: nowhere,
            ..Default::default()
        },
    )
    .await;
    h.scan().await;

    // ---- The editor ------------------------------------------------------------------------
    let book = wait_until("the Glass Orbit looked up", || async {
        let id = item_id(&h, "audiobook", "The Glass Orbit").await?;
        let d: Value = h.get(&format!("/api/v1/items/{id}")).await;
        (d["audiobook_meta"]["narrator"] == "Theo Lark"
            && d["summary"]["poster_artifact_id"].is_string())
        .then_some(id)
    })
    .await;
    let rivers = wait_until("Quiet Rivers filed", || async {
        item_id(&h, "audiobook", "Quiet Rivers").await
    })
    .await;
    let detail: Value = h.get(&format!("/api/v1/items/{book}")).await;
    assert_eq!(detail["metadata_locked"], false);

    // Artwork from Audible, and only what was offered can be fetched.
    let (status, offered) = call(
        &h,
        Method::GET,
        &format!("/api/v1/items/{book}/artwork"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{offered}");
    let offered = offered.as_array().unwrap().clone();
    assert_eq!(offered.len(), 1, "{offered:?}");
    assert_eq!(
        (offered[0]["slot"].as_str(), offered[0]["source"].as_str()),
        (Some("poster"), Some("Audible"))
    );
    let (status, body) = call(
        &h,
        Method::POST,
        &format!("/api/v1/items/{book}/artwork"),
        Some(json!({ "url": "http://169.254.169.254/latest/meta-data" })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    let (status, picked) = call(
        &h,
        Method::POST,
        &format!("/api/v1/items/{book}/artwork"),
        Some(json!({ "url": offered[0]["url"] })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{picked}");

    // Fields of another kind are refused.
    let (status, body) = call(
        &h,
        Method::PATCH,
        &format!("/api/v1/items/{book}/metadata"),
        Some(json!({ "artist": "Someone" })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(
        body.to_string()
            .contains("artist isn't a field of audiobooks"),
        "{body}"
    );

    // An uploaded picture becomes the cover, with the edits, and the book is locked.
    let upload: Value = h
        .http
        .post(format!("{}/api/v1/images", h.base))
        .bearer_auth(&h.token)
        .body(PNG.to_vec())
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let (status, edited) = call(
        &h,
        Method::PATCH,
        &format!("/api/v1/items/{book}/metadata"),
        Some(json!({
            "title": "The Glass Orbit (Edited)", "year": 2001, "overview": "Edited summary.",
            "author": "M. Quill", "narrator": null, "series_name": "Orbit Cycle", "series_index": 2.0,
            "poster_artifact_id": upload["artifact_id"],
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{edited}");
    assert_eq!(edited["summary"]["title"], "The Glass Orbit (Edited)");
    assert_eq!(edited["summary"]["year"], 2001);
    assert_eq!(edited["summary"]["overview"], "Edited summary.");
    assert_eq!(
        edited["summary"]["poster_artifact_id"],
        upload["artifact_id"]
    );
    assert_eq!(edited["audiobook_meta"]["author"], "M. Quill");
    assert_eq!(edited["audiobook_meta"]["narrator"], Value::Null);
    assert_eq!(edited["audiobook_meta"]["series_name"], "Orbit Cycle");
    assert_eq!(edited["audiobook_meta"]["series_index"], 2.0);
    assert_eq!(edited["metadata_locked"], true);

    // An edit saved unlocked.
    let (status, body) = call(
        &h,
        Method::PATCH,
        &format!("/api/v1/items/{rivers}/metadata"),
        Some(json!({ "title": "Loud Rivers", "locked": false })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["metadata_locked"], false);

    // ---- Fix match on a show -----------------------------------------------------------------
    let comet = wait_until("Comet Watch filed", || async {
        let id = item_id(&h, "series", "Comet Watch").await?;
        let e1 = filed_as(&h, "Comet Watch S01E01.mkv").await?;
        let e2 = filed_as(&h, "Comet Watch S01E02.mkv").await?;
        let d: Value = h.get(&format!("/api/v1/items/{id}")).await;
        (e1.0 == "21" && e2.0 == "21" && d["extras"].as_array().map(Vec::len) == Some(1))
            .then_some(id)
    })
    .await;
    let (status, offered) = call(
        &h,
        Method::GET,
        &format!("/api/v1/items/{comet}/artwork"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let slots: Vec<(&str, &str)> = offered
        .as_array()
        .unwrap()
        .iter()
        .map(|c| (c["slot"].as_str().unwrap(), c["source"].as_str().unwrap()))
        .collect();
    assert_eq!(
        slots,
        [("poster", "TVmaze"), ("backdrop", "TVmaze")],
        "banners aren't offered"
    );

    // Fix match searches TVmaze when the worker has no TMDB key.
    let found: Value = h
        .get("/api/v1/identify/search?kind=tv&q=Comet%20Watchers")
        .await;
    assert_eq!(found[0]["provider"], "tvmaze", "{found}");
    assert_eq!(found[0]["external_id"], "22", "{found}");
    assert_eq!(found[0]["item_kind"], "series", "{found}");

    let (status, body) = call(
        &h,
        Method::POST,
        &format!("/api/v1/items/{comet}/identify"),
        Some(json!({
            "provider": "tvmaze", "external_id": "22", "item_kind": "series", "title": "Comet Watchers",
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let watchers: Uuid = serde_json::from_value(body["item_id"].clone()).unwrap();
    assert_ne!(watchers, comet);
    assert_eq!(
        filed_as(&h, "Comet Watch S01E01.mkv").await,
        Some(("22".into(), 1, 1))
    );
    assert_eq!(
        filed_as(&h, "Comet Watch S01E02.mkv").await,
        Some(("22".into(), 1, 2))
    );
    let d: Value = h.get(&format!("/api/v1/items/{watchers}")).await;
    assert_eq!(d["summary"]["title"], "Comet Watchers");
    assert_eq!(
        d["extras"].as_array().unwrap().len(),
        1,
        "the featurette follows: {d}"
    );
    assert_eq!(d["metadata_locked"], true);
    assert_eq!(
        item_id(&h, "series", "Comet Watch").await,
        None,
        "the old show is gone"
    );

    // ---- Pending groups and bulk actions -------------------------------------------------------
    let pending = wait_until("the night bazaar files in Pending", || async {
        let list: Vec<Value> = h.get("/api/v1/pending").await;
        let ours: Vec<Value> = list
            .into_iter()
            .filter(|p| {
                p["filename"]
                    .as_str()
                    .unwrap_or("")
                    .starts_with("night.bazaar")
            })
            .collect();
        (ours.len() == 3 && ours.iter().all(|p| p["item_id"].is_string())).then_some(ours)
    })
    .await;
    let keys: Vec<&str> = pending
        .iter()
        .map(|p| p["group_key"].as_str().unwrap())
        .collect();
    assert!(keys.iter().all(|k| *k == keys[0]), "{pending:?}");
    let label = pending[0]["group_label"].as_str().unwrap().to_lowercase();
    assert_eq!(label, "night bazaar", "{pending:?}");
    let object = |name: &str| -> Uuid {
        let p = pending.iter().find(|p| p["filename"] == name).unwrap();
        assert_eq!(p["season_number"], 1);
        serde_json::from_value(p["source_object_id"].clone()).unwrap()
    };
    let (e1, e2, e3) = (
        object("night.bazaar.s01e01.mkv"),
        object("night.bazaar.s01e02.mkv"),
        object("night.bazaar.s01e03.mkv"),
    );

    // The third episode has a suggestion; accepting it in bulk files it.
    let suggestion = prism_db::repos::fingerprints::upsert_suggestion(
        h.worker.state.db.pool(),
        e3,
        "tvmaze",
        "23",
        "episode",
        "Night Market",
        None,
        0.93,
        &json!({ "identify": {
            "provider": "tvmaze", "external_id": "23", "item_kind": "episode", "title": "Night Market",
            "year": null, "season_number": 1, "episode_number": 3
        }}),
    )
    .await
    .unwrap();
    let (status, body) = call(
        &h,
        Method::POST,
        "/api/v1/pending/apply-suggestions",
        Some(json!({ "picks": [
            { "source_object_id": e3, "suggestion_id": suggestion.id },
            { "source_object_id": e3, "suggestion_id": Uuid::nil() },
        ]})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["identified"].as_array().unwrap().len(), 1, "{body}");
    assert_eq!(
        body["failed"].as_array().unwrap().len(),
        1,
        "an unknown suggestion is reported: {body}"
    );
    assert_eq!(
        filed_as(&h, "night.bazaar.s01e03.mkv").await,
        Some(("23".into(), 1, 3))
    );

    // The rest of the group is named at once, each keeping its episode.
    let (status, body) = call(
        &h,
        Method::POST,
        "/api/v1/pending/identify-group",
        Some(json!({
            "source_object_ids": [e1, e2], "provider": "tvmaze", "external_id": "23",
            "item_kind": "series", "title": "Night Market",
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["identified"].as_array().unwrap().len(), 2, "{body}");
    assert!(body["failed"].as_array().unwrap().is_empty(), "{body}");
    assert_eq!(
        filed_as(&h, "night.bazaar.s01e01.mkv").await,
        Some(("23".into(), 1, 1))
    );
    assert_eq!(
        filed_as(&h, "night.bazaar.s01e02.mkv").await,
        Some(("23".into(), 1, 2))
    );
    let list: Vec<Value> = h.get("/api/v1/pending").await;
    assert!(
        !list.iter().any(|p| p["filename"]
            .as_str()
            .unwrap_or("")
            .starts_with("night.bazaar")),
        "the group left Pending: {list:?}"
    );

    // ---- Rescan all keeps locked edits and redoes unlocked ones --------------------------------
    rescan_all(&h).await;
    let d: Value = h.get(&format!("/api/v1/items/{book}")).await;
    assert_eq!(d["summary"]["title"], "The Glass Orbit (Edited)");
    assert_eq!(d["audiobook_meta"]["author"], "M. Quill");
    assert_eq!(d["audiobook_meta"]["narrator"], Value::Null);
    assert_eq!(d["summary"]["poster_artifact_id"], upload["artifact_id"]);
    let d: Value = h.get(&format!("/api/v1/items/{rivers}")).await;
    assert_eq!(
        d["summary"]["title"], "Quiet Rivers",
        "an unlocked edit is redone from the file"
    );
    assert_eq!(
        filed_as(&h, "Comet Watch S01E01.mkv").await,
        Some(("22".into(), 1, 1))
    );
    assert_eq!(
        filed_as(&h, "night.bazaar.s01e01.mkv").await,
        Some(("23".into(), 1, 1))
    );

    // Unlocking is its own request.
    let (status, body) = call(
        &h,
        Method::PATCH,
        &format!("/api/v1/items/{book}/metadata"),
        Some(json!({ "locked": false })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["metadata_locked"], false);
    assert_eq!(body["summary"]["title"], "The Glass Orbit (Edited)");
    h.worker.shutdown().await;
}
