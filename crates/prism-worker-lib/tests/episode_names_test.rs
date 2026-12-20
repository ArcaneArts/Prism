//! Episode names beyond `S01E02`, end to end against a mock TVmaze (no TMDB key): a file holding
//! two episodes gets an item for each, an anime absolute number lands on the right season, a
//! romanized title is matched through the show's other names, and a daily show is placed by its
//! air date. Re-identifying keeps the same items.

mod common;

use std::collections::HashMap;
use std::time::Duration;

use axum::extract::{Path as UrlPath, Query};
use axum::routing::get;
use axum::{Json, Router};
use common::Harness;
use prism_core::WorkerRuntimeConfig;
use serde_json::{json, Value};
use uuid::Uuid;

struct MockShow {
    id: u64,
    name: &'static str,
    premiered: &'static str,
    akas: &'static [&'static str],
    seasons: &'static [(i32, i32)],
    airdates: &'static [((i32, i32), &'static str)],
}

const SHOWS: &[MockShow] = &[
    MockShow {
        id: 1,
        name: "Friends",
        premiered: "1994-09-22",
        akas: &[],
        seasons: &[(1, 24)],
        airdates: &[],
    },
    MockShow {
        id: 2,
        name: "Frieren: Beyond Journey's End",
        premiered: "2023-09-29",
        akas: &["Sousou no Frieren", "Frieren"],
        seasons: &[(1, 28)],
        airdates: &[],
    },
    MockShow {
        id: 3,
        name: "Attack on Titan",
        premiered: "2013-04-07",
        akas: &["Shingeki no Kyojin"],
        seasons: &[(1, 25), (2, 12)],
        airdates: &[],
    },
    MockShow {
        id: 4,
        name: "The Daily Show",
        premiered: "1996-07-22",
        akas: &[],
        seasons: &[(29, 120)],
        airdates: &[((29, 45), "2024-03-14")],
    },
];

fn words(s: &str) -> Vec<String> {
    s.to_lowercase()
        .replace('\'', "")
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect()
}

fn show(id: u64) -> Option<&'static MockShow> {
    SHOWS.iter().find(|s| s.id == id)
}

fn show_json(s: &MockShow) -> Value {
    json!({"id": s.id, "name": s.name, "premiered": s.premiered, "summary": "", "status": "Ended",
           "genres": [], "rating": {"average": 8.0}, "image": null})
}

fn episode_json(s: &MockShow, season: i32, number: i32) -> Value {
    let airdate = s
        .airdates
        .iter()
        .find(|(se, _)| *se == (season, number))
        .map(|(_, d)| *d)
        .unwrap_or("");
    json!({"id": s.id * 100_000 + (season * 1000 + number) as u64, "name": format!("Episode {number}"),
           "season": season, "number": number, "airdate": airdate, "runtime": 24, "summary": "",
           "image": null})
}

fn all_episodes(s: &MockShow) -> Vec<(i32, i32)> {
    s.seasons
        .iter()
        .flat_map(|(season, count)| (1..=*count).map(move |n| (*season, n)))
        .collect()
}

async fn start_tvmaze() -> String {
    let app = Router::new()
        .route(
            "/search/shows",
            get(|Query(q): Query<HashMap<String, String>>| async move {
                let query = words(q.get("q").map(String::as_str).unwrap_or(""));
                let hits: Vec<Value> = SHOWS
                    .iter()
                    .filter(|s| {
                        std::iter::once(&s.name).chain(s.akas.iter()).any(|n| {
                            let name = words(n);
                            !query.is_empty() && query.iter().all(|w| name.contains(w))
                        })
                    })
                    .map(|s| json!({"score": 1.0, "show": show_json(s)}))
                    .collect();
                Json(Value::Array(hits))
            }),
        )
        .route(
            "/shows/{id}",
            get(|UrlPath(id): UrlPath<u64>| async move {
                Json(show(id).map(show_json).unwrap_or(Value::Null))
            }),
        )
        .route("/shows/{id}/images", get(|| async { Json(json!([])) }))
        .route(
            "/shows/{id}/akas",
            get(|UrlPath(id): UrlPath<u64>| async move {
                let akas: Vec<Value> = show(id)
                    .map(|s| {
                        s.akas
                            .iter()
                            .map(|a| json!({"name": a, "country": null}))
                            .collect()
                    })
                    .unwrap_or_default();
                Json(Value::Array(akas))
            }),
        )
        .route(
            "/shows/{id}/episodes",
            get(|UrlPath(id): UrlPath<u64>| async move {
                let s = show(id).unwrap();
                let list: Vec<Value> = all_episodes(s)
                    .into_iter()
                    .map(|(season, n)| episode_json(s, season, n))
                    .collect();
                Json(Value::Array(list))
            }),
        )
        .route(
            "/shows/{id}/episodesbydate",
            get(
                |UrlPath(id): UrlPath<u64>, Query(q): Query<HashMap<String, String>>| async move {
                    let s = show(id).unwrap();
                    let date = q.get("date").cloned().unwrap_or_default();
                    let list: Vec<Value> = s
                        .airdates
                        .iter()
                        .filter(|(_, d)| *d == date)
                        .map(|((season, n), _)| episode_json(s, *season, *n))
                        .collect();
                    Json(Value::Array(list))
                },
            ),
        )
        .route(
            "/shows/{id}/episodebynumber",
            get(
                |UrlPath(id): UrlPath<u64>, Query(q): Query<HashMap<String, String>>| async move {
                    let s = show(id).unwrap();
                    let season: i32 = q["season"].parse().unwrap();
                    let number: i32 = q["number"].parse().unwrap();
                    Json(episode_json(s, season, number))
                },
            ),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    format!("http://{addr}")
}

/// `(file name, show, season, episode)` for every item on a file of the library.
async fn filed(h: &Harness) -> Vec<(String, String, i32, i32)> {
    let mut rows: Vec<(String, String, i32, i32)> = sqlx::query_as(
        r#"
        SELECT so.filename, series.title, ed.season_number, ed.episode_number
        FROM media_files mf
        JOIN source_objects so ON so.id = mf.source_object_id
        JOIN media_items ep ON ep.id = mf.item_id
        JOIN episode_details ed ON ed.item_id = ep.id
        JOIN media_items season ON season.id = ep.parent_id
        JOIN media_items series ON series.id = season.parent_id
        WHERE ep.library_id = $1 AND ep.item_kind = 'episode'
        "#,
    )
    .bind(h.library.id)
    .fetch_all(h.worker.state.db.pool())
    .await
    .unwrap();
    rows.sort();
    rows
}

fn expected() -> Vec<(String, String, i32, i32)> {
    let mut rows = vec![
        ("Friends.S01E01-E02.mkv", "Friends", 1, 1),
        ("Friends.S01E01-E02.mkv", "Friends", 1, 2),
        (
            "[SubsPlease] Sousou no Frieren - 12 (1080p) [ABCD1234].mkv",
            "Frieren: Beyond Journey's End",
            1,
            12,
        ),
        (
            "[HorribleSubs] Shingeki no Kyojin - 28 [1080p].mkv",
            "Attack on Titan",
            2,
            3,
        ),
        (
            "The.Daily.Show.2024.03.14.Some.Guest.720p.WEB.h264.mkv",
            "The Daily Show",
            29,
            45,
        ),
    ]
    .into_iter()
    .map(|(f, s, se, e)| (f.to_string(), s.to_string(), se, e))
    .collect::<Vec<_>>();
    rows.sort();
    rows
}

async fn wait_for_filed(h: &Harness, what: &str) -> Vec<(String, String, i32, i32)> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
    loop {
        let rows = filed(h).await;
        if rows == expected() {
            return rows;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "{what}: filed {rows:#?}"
        );
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
}

#[tokio::test]
async fn multi_episode_anime_and_daily_show_files_are_filed_per_episode() {
    let media = tempfile::tempdir().unwrap();
    let files = [
        "TV/Friends/Season 01/Friends.S01E01-E02.mkv",
        "Anime/Frieren/[SubsPlease] Sousou no Frieren - 12 (1080p) [ABCD1234].mkv",
        "Anime/Attack on Titan/[HorribleSubs] Shingeki no Kyojin - 28 [1080p].mkv",
        "TV/The Daily Show/The.Daily.Show.2024.03.14.Some.Guest.720p.WEB.h264.mkv",
    ];
    for (i, rel) in files.iter().enumerate() {
        let path = media.path().join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, vec![i as u8 + 1; 4096]).unwrap();
    }

    let tvmaze = start_tvmaze().await;
    let nowhere = Some("http://127.0.0.1:9".to_string());
    let h = Harness::start_with(
        media.path(),
        WorkerRuntimeConfig {
            tvmaze_api_base_url: Some(tvmaze),
            tmdb_api_base_url: nowhere.clone(),
            musicbrainz_api_base_url: nowhere.clone(),
            coverart_api_base_url: nowhere.clone(),
            openlibrary_api_base_url: nowhere.clone(),
            audnexus_api_base_url: nowhere.clone(),
            audible_api_base_url: nowhere.clone(),
            lrclib_api_base_url: nowhere.clone(),
            deezer_api_base_url: nowhere.clone(),
            itunes_api_base_url: nowhere,
            ..Default::default()
        },
    )
    .await;
    h.scan().await;
    wait_for_filed(&h, "scan").await;

    let friends_items = |rows: &[(String, String, i32, i32)]| {
        rows.iter().filter(|r| r.0.starts_with("Friends.")).count()
    };
    let ids_before: Vec<Uuid> = sqlx::query_scalar(
        "SELECT mf.item_id FROM media_files mf JOIN source_objects so ON so.id = mf.source_object_id
         WHERE so.filename = 'Friends.S01E01-E02.mkv' ORDER BY mf.item_id",
    )
    .fetch_all(h.worker.state.db.pool())
    .await
    .unwrap();
    assert_eq!(ids_before.len(), 2, "one item per episode of the file");

    // Re-identify everything: the same two items, no third.
    let job = h
        .post(
            &format!("/api/v1/admin/libraries/{}/reidentify", h.library.id),
            json!({}),
        )
        .await;
    let job_id = job["job_id"].clone();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
    loop {
        let jobs: Value = h.get("/api/v1/admin/jobs").await;
        let state = jobs
            .as_array()
            .unwrap()
            .iter()
            .find(|j| j["id"] == job_id)
            .map(|j| j["state"].clone());
        if state == Some(json!("succeeded")) {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "re-identify never finished: {state:?}"
        );
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    tokio::time::sleep(Duration::from_secs(2)).await;
    let rows = wait_for_filed(&h, "re-identify").await;
    assert_eq!(friends_items(&rows), 2);
    let ids_after: Vec<Uuid> = sqlx::query_scalar(
        "SELECT mf.item_id FROM media_files mf JOIN source_objects so ON so.id = mf.source_object_id
         WHERE so.filename = 'Friends.S01E01-E02.mkv' ORDER BY mf.item_id",
    )
    .fetch_all(h.worker.state.db.pool())
    .await
    .unwrap();
    assert_eq!(
        ids_after, ids_before,
        "re-identify keeps the episodes' items"
    );
    h.worker.shutdown().await;
}
