//! Movie series become collections on their own: TMDB box sets (backfilled for movies identified
//! before grouping ran) and numbered sequels without TMDB. A deleted one stays deleted.

mod common;

use std::path::Path;
use std::time::Duration;

use axum::extract::{Path as AxPath, Query};
use axum::routing::get;
use axum::{Json, Router};
use common::Harness;
use prism_core::WorkerRuntimeConfig;
use prism_protocol::{AuthResponse, CollectionDetailResponse, CollectionDto, MediaItemSummaryDto};
use prism_worker_lib::PrismWorkerHandle;
use serde_json::{json, Value};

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

async fn wait_for<T, F, Fut>(what: &str, secs: u64, mut f: F) -> T
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Option<T>>,
{
    let deadline = tokio::time::Instant::now() + Duration::from_secs(secs);
    loop {
        if let Some(v) = f().await {
            return v;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for {what}"
        );
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

async fn send(
    http: &reqwest::Client,
    method: reqwest::Method,
    url: String,
    token: &str,
    body: Option<Value>,
) -> u16 {
    let mut req = http.request(method, url).bearer_auth(token);
    if let Some(b) = body {
        req = req.json(&b);
    }
    req.send().await.unwrap().status().as_u16()
}

async fn titles_in(http: &reqwest::Client, base: &str, token: &str, id: uuid::Uuid) -> Vec<String> {
    let d: CollectionDetailResponse =
        common::get(http, format!("{base}/api/v1/collections/{id}"), token).await;
    d.items.into_iter().map(|i| i.title).collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn numbered_sequels_group_without_tmdb_and_stay_deleted() {
    let media = tempfile::tempdir().unwrap();
    for name in [
        "Toy Story 2 (1999)",
        "Toy Story (1995)",
        "Alien (1979)",
        "Aliens (1986)",
        "Apollo 13 (1995)",
        "Apollo 18 (2011)",
    ] {
        make_video(&media.path().join(format!("Movies/{name}/{name}.webm")));
    }
    let h = Harness::start(media.path(), None).await;
    h.scan().await;
    let lib = h.library.id;
    wait_for("six movies", 90, || async {
        let m: Vec<MediaItemSummaryDto> = h
            .get(&format!("/api/v1/libraries/{lib}/items?kind=movie"))
            .await;
        (m.len() == 6).then_some(())
    })
    .await;

    // Grouping runs once a scan settles; run it now rather than wait.
    prism_worker_lib::series::run_job(&h.worker.state)
        .await
        .unwrap();
    let all: Vec<CollectionDto> = h.get("/api/v1/collections").await;
    assert_eq!(
        all.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(),
        ["Toy Story Collection"],
        "{all:?}"
    );
    let toy = &all[0];
    assert_eq!(toy.kind, "auto");
    assert_eq!(toy.item_count, 2);
    assert!(toy.can_edit, "admins edit automatic collections");
    assert_eq!(
        titles_in(&h.http, &h.base, &h.token, toy.id).await,
        ["Toy Story", "Toy Story 2"],
        "release order"
    );

    // Running again changes nothing.
    prism_worker_lib::series::run_job(&h.worker.state)
        .await
        .unwrap();
    let again: Vec<CollectionDto> = h.get("/api/v1/collections").await;
    assert_eq!(again.len(), 1);
    assert_eq!(again[0].id, toy.id);

    // Deleted, it stays deleted through a rescan and the next grouping.
    let st = send(
        &h.http,
        reqwest::Method::DELETE,
        format!("{}/api/v1/collections/{}", h.base, toy.id),
        &h.token,
        None,
    )
    .await;
    assert_eq!(st, 204);
    h.scan().await;
    prism_worker_lib::series::run_job(&h.worker.state)
        .await
        .unwrap();
    let after: Vec<CollectionDto> = h.get("/api/v1/collections").await;
    assert!(after.is_empty(), "came back: {after:?}");
    h.worker.shutdown().await;
}

fn movie_json(id: i64) -> Option<Value> {
    let (title, date, collection) = match id {
        9001 => ("Sunny Hills", "2020-05-01", true),
        9002 => ("Sunny Hills 2", "2022-05-01", true),
        9003 => ("Night Terror", "2021-10-31", false),
        _ => return None,
    };
    Some(json!({
        "id": id, "title": title, "original_title": title, "overview": "fixture", "release_date": date,
        "runtime": 1, "vote_average": 7.0, "genres": [],
        "belongs_to_collection": if collection {
            json!({"id": 9900, "name": "Sunny Hills Collection", "poster_path": null, "backdrop_path": null})
        } else { Value::Null }
    }))
}

async fn start_mock_tmdb() -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    #[derive(serde::Deserialize)]
    struct Q {
        query: Option<String>,
    }
    let app = Router::new()
        .route(
            "/search/movie",
            get(|Query(q): Query<Q>| async move {
                let term = q.query.unwrap_or_default().to_ascii_lowercase();
                let results: Vec<Value> = [9001, 9002, 9003]
                    .into_iter()
                    .filter_map(movie_json)
                    .filter(|m| m["title"].as_str().unwrap().to_ascii_lowercase() == term.trim())
                    .map(|m| json!({"id": m["id"], "title": m["title"], "release_date": m["release_date"], "overview": "fixture", "popularity": 5.0}))
                    .collect();
                Json(json!({"results": results}))
            }),
        )
        .route(
            "/movie/{id}",
            get(|AxPath(id): AxPath<i64>| async move { movie_json(id).map(Json).ok_or(axum::http::StatusCode::NOT_FOUND) }),
        );
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    base
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn tmdb_box_sets_backfill_movies_identified_before_grouping() {
    let media = tempfile::tempdir().unwrap();
    for name in [
        "Sunny Hills (2020)",
        "Sunny Hills 2 (2022)",
        "Night Terror (2021)",
    ] {
        make_video(&media.path().join(format!("Movies/{name}/{name}.webm")));
    }
    let tmdb = start_mock_tmdb().await;
    let data_dir = tempfile::tempdir().unwrap();
    let nowhere = Some("http://127.0.0.1:9".to_string());
    let handle = PrismWorkerHandle::start(
        WorkerRuntimeConfig {
            bind_addr: "127.0.0.1:0".parse().unwrap(),
            data_dir: data_dir.path().to_path_buf(),
            database_url: None,
            display_name: "Series Test".into(),
            tmdb_api_base_url: Some(tmdb),
            musicbrainz_api_base_url: nowhere.clone(),
            coverart_api_base_url: nowhere.clone(),
            openlibrary_api_base_url: nowhere.clone(),
            audnexus_api_base_url: nowhere.clone(),
            audible_api_base_url: nowhere.clone(),
            lrclib_api_base_url: nowhere.clone(),
            deezer_api_base_url: nowhere.clone(),
            itunes_api_base_url: nowhere.clone(),
            tvmaze_api_base_url: nowhere,
            ..Default::default()
        },
        None,
    )
    .await
    .unwrap();
    let base = format!("http://{}", handle.local_addr);
    let http = reqwest::Client::new();
    let admin: AuthResponse = http
        .post(format!("{base}/api/v1/auth/bootstrap"))
        .json(&json!({"setup_token": null, "username": "admin", "display_name": "Admin", "password": "admin-password", "worker_display_name": null}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let t = admin.access_token.clone();
    let put = |path: &str, body: Value| {
        let (http, url, t) = (http.clone(), format!("{base}{path}"), t.clone());
        async move { send(&http, reqwest::Method::PUT, url, &t, Some(body)).await }
    };
    // Grouping off while the movies are identified: they arrive as if before this feature.
    assert_eq!(
        put(
            "/api/v1/admin/settings/features",
            json!({"tmdb_collection_grouping_enabled": false})
        )
        .await,
        200
    );
    assert_eq!(
        put(
            "/api/v1/admin/settings/providers",
            json!({"tmdb_configured": true, "tmdb_api_key": "mock"})
        )
        .await,
        200
    );
    let src: Value = http
        .post(format!("{base}/api/v1/admin/sources"))
        .bearer_auth(&t)
        .json(&json!({"name": "Media", "driver_kind": "local_fs", "storage_connection_id": null, "encrypt_s3": false,
                      "s3_filename_mode": "plaintext", "root_path_or_prefix": media.path().to_str().unwrap(),
                      "access_mode": "read_only", "watch_enabled": false}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let lib: Value = http
        .post(format!("{base}/api/v1/admin/libraries"))
        .bearer_auth(&t)
        .json(&json!({"name": "Films", "content_type": "movies", "description": null, "default_upload_source_id": null,
                      "default_upload_subpath": null,
                      "sources": [{"source_id": src["id"], "priority": 0, "include_globs": [], "exclude_globs": [], "allow_uploads": false}]}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let lib_id = lib["id"].as_str().unwrap().to_string();
    let st = send(
        &http,
        reqwest::Method::POST,
        format!(
            "{base}/api/v1/admin/sources/{}/scan",
            src["id"].as_str().unwrap()
        ),
        &t,
        Some(json!({})),
    )
    .await;
    assert!((200..300).contains(&st));
    wait_for("three matched movies", 90, || async {
        let m: Vec<MediaItemSummaryDto> = common::get(
            &http,
            format!("{base}/api/v1/libraries/{lib_id}/items?kind=movie"),
            &t,
        )
        .await;
        let mut titles: Vec<String> = m.iter().map(|i| i.title.clone()).collect();
        titles.sort();
        (titles == ["Night Terror", "Sunny Hills", "Sunny Hills 2"]).then_some(())
    })
    .await;
    let pool = handle.state.db.pool().clone();
    // What a library from before this change looks like: TMDB never asked about box sets.
    sqlx::query("UPDATE movie_details SET collection_checked_at = NULL, tmdb_collection_id = NULL, collection_name = NULL")
        .execute(&pool)
        .await
        .unwrap();
    let none: Vec<CollectionDto> =
        common::get(&http, format!("{base}/api/v1/collections"), &t).await;
    assert!(none.is_empty(), "grouped while off: {none:?}");

    // Turning grouping on queues the backfill; the worker asks TMDB and groups both films.
    assert_eq!(
        put(
            "/api/v1/admin/settings/features",
            json!({"tmdb_collection_grouping_enabled": true})
        )
        .await,
        200
    );
    let sunny = wait_for("backfilled box set", 60, || async {
        let all: Vec<CollectionDto> =
            common::get(&http, format!("{base}/api/v1/collections"), &t).await;
        all.into_iter()
            .find(|c| c.name == "Sunny Hills Collection" && c.item_count == 2)
    })
    .await;
    assert_eq!(sunny.kind, "tmdb");
    assert_eq!(
        titles_in(&http, &base, &t, sunny.id).await,
        ["Sunny Hills", "Sunny Hills 2"]
    );
    let checked: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM movie_details WHERE collection_checked_at IS NOT NULL",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(checked, 3, "every matched movie was asked about once");
    let all: Vec<CollectionDto> =
        common::get(&http, format!("{base}/api/v1/collections"), &t).await;
    assert_eq!(
        all.len(),
        1,
        "the sequel guess doesn't duplicate TMDB's box set: {all:?}"
    );

    // Deleted, TMDB's answer doesn't bring it back, and neither does the sequel guess.
    assert_eq!(
        send(
            &http,
            reqwest::Method::DELETE,
            format!("{base}/api/v1/collections/{}", sunny.id),
            &t,
            None
        )
        .await,
        204
    );
    sqlx::query("UPDATE movie_details SET collection_checked_at = NULL")
        .execute(&pool)
        .await
        .unwrap();
    prism_worker_lib::series::run_job(&handle.state)
        .await
        .unwrap();
    let after: Vec<CollectionDto> =
        common::get(&http, format!("{base}/api/v1/collections"), &t).await;
    assert!(after.is_empty(), "came back: {after:?}");
    handle.shutdown().await;
}
