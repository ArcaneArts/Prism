//! Extras, missing episodes and tie-breaks, end to end against mock providers:
//! - a movie's trailer and featurettes and a show's featurette are filed as extras of their title
//!   (also when the extra is scanned before its movie), never as its children or in search, and a
//!   release sample stays out;
//! - a show lists the aired episodes it is missing, from the provider's season list;
//! - same-named shows are told apart by a country tag and by which one has the file's season;
//! - same-named films with no year are told apart by running time.

mod common;

use std::collections::HashMap;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use axum::extract::{Path as UrlPath, Query};
use axum::routing::get;
use axum::{Json, Router};
use common::Harness;
use prism_core::WorkerRuntimeConfig;
use serde_json::{json, Value};

struct MockShow {
    id: u64,
    name: &'static str,
    premiered: &'static str,
    country: &'static str,
    seasons: &'static [(i32, i32)],
    airdates: &'static [((i32, i32), &'static str)],
}

const SHOWS: &[MockShow] = &[
    MockShow {
        id: 10,
        name: "Starfall",
        premiered: "2019-01-01",
        country: "US",
        seasons: &[(1, 4)],
        airdates: &[
            ((1, 1), "2019-01-01"),
            ((1, 2), "2019-01-08"),
            ((1, 3), "2019-01-15"),
            ((1, 4), "2099-01-01"),
        ],
    },
    MockShow {
        id: 11,
        name: "The Bureau",
        premiered: "2005-03-24",
        country: "US",
        seasons: &[(1, 6), (2, 22), (3, 25)],
        airdates: &[],
    },
    MockShow {
        id: 12,
        name: "The Bureau",
        premiered: "2001-07-09",
        country: "GB",
        seasons: &[(1, 6), (2, 6)],
        airdates: &[],
    },
];

fn words(s: &str) -> Vec<String> {
    s.to_lowercase()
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
           "genres": [], "rating": {"average": 8.0}, "image": null,
           "network": {"name": "Net", "country": {"code": s.country}}})
}

fn episode_json(s: &MockShow, season: i32, number: i32) -> Value {
    let airdate = s
        .airdates
        .iter()
        .find(|(se, _)| *se == (season, number))
        .map(|(_, d)| *d)
        .unwrap_or("2010-01-01");
    json!({"id": s.id * 100_000 + (season * 1000 + number) as u64, "name": format!("Chapter {number}"),
           "season": season, "number": number, "airdate": airdate, "runtime": 44, "summary": "",
           "image": null})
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
                        let name = words(s.name);
                        !query.is_empty() && query.iter().all(|w| name.contains(w))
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
        .route("/shows/{id}/akas", get(|| async { Json(json!([])) }))
        .route(
            "/shows/{id}/episodes",
            get(|UrlPath(id): UrlPath<u64>| async move {
                let s = show(id).unwrap();
                let list: Vec<Value> = s
                    .seasons
                    .iter()
                    .flat_map(|(season, count)| (1..=*count).map(move |n| (*season, n)))
                    .map(|(season, n)| episode_json(s, season, n))
                    .collect();
                Json(Value::Array(list))
            }),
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

/// Two films called "Dune", eighteen minutes apart in running time.
async fn start_tmdb() -> String {
    fn movie(id: i64) -> Option<Value> {
        let (year, runtime) = match id {
            1 => (2021, 155),
            2 => (1984, 137),
            _ => return None,
        };
        Some(json!({"id": id, "title": "Dune", "original_title": "Dune",
                    "release_date": format!("{year}-06-15"), "overview": "", "runtime": runtime,
                    "genres": [], "poster_path": null, "backdrop_path": null,
                    "belongs_to_collection": null, "vote_average": 7.0}))
    }
    let app = Router::new()
        .route(
            "/search/movie",
            get(|Query(q): Query<HashMap<String, String>>| async move {
                let term = q.get("query").cloned().unwrap_or_default().to_lowercase();
                let results: Vec<Value> = if term.trim() == "dune" {
                    [1, 2]
                        .into_iter()
                        .filter_map(movie)
                        .map(|m| json!({"id": m["id"], "title": m["title"], "release_date": m["release_date"], "overview": "", "popularity": 10.0}))
                        .collect()
                } else {
                    Vec::new()
                };
                Json(json!({"results": results}))
            }),
        )
        .route(
            "/movie/{id}",
            get(|UrlPath(id): UrlPath<i64>| async move {
                movie(id)
                    .map(Json)
                    .ok_or(axum::http::StatusCode::NOT_FOUND)
            }),
        )
        .route("/movie/{id}/alternative_titles", get(|| async { Json(json!({"titles": []})) }))
        .route("/movie/{id}/release_dates", get(|| async { Json(json!({"results": []})) }))
        .route("/movie/{id}/credits", get(|| async { Json(json!({"cast": [], "crew": []})) }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    format!("http://{addr}")
}

fn touch(root: &Path, rel: &str, fill: u8) {
    let path = root.join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, vec![fill; 4096]).unwrap();
}

/// A black 16x16, one-frame-a-second video `secs` long (tens of KB even for a film).
fn video(root: &Path, rel: &str, secs: u32) {
    let path = root.join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let status = Command::new("ffmpeg")
        .args([
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "color=c=black:s=16x16:r=1",
        ])
        .args(["-t", &secs.to_string()])
        .args([
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-g",
            "600",
            "-pix_fmt",
            "yuv420p",
        ])
        .arg(&path)
        .status()
        .expect("run ffmpeg");
    assert!(status.success(), "ffmpeg {rel}");
}

fn nowhere_config() -> WorkerRuntimeConfig {
    let nowhere = Some("http://127.0.0.1:9".to_string());
    WorkerRuntimeConfig {
        tvmaze_api_base_url: nowhere.clone(),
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
    }
}

async fn wait_until<T>(what: &str, mut check: impl AsyncFnMut() -> Option<T>) -> T {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
    loop {
        if let Some(v) = check().await {
            return v;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "{what} never happened"
        );
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
}

/// The library's item of `kind` titled `title`.
async fn item_id(h: &Harness, kind: &str, title: &str) -> Option<uuid::Uuid> {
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

/// `(extra title, label)` of an item's detail.
async fn extras_of(h: &Harness, id: uuid::Uuid) -> Vec<(String, String)> {
    let detail: Value = h.get(&format!("/api/v1/items/{id}")).await;
    detail["extras"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| {
            assert_eq!(x["item_kind"], "extra", "{x}");
            (
                x["title"].as_str().unwrap().to_string(),
                x["subtitle"].as_str().unwrap_or_default().to_string(),
            )
        })
        .collect()
}

/// The TVmaze show id a file's episode was filed under.
async fn show_of_file(h: &Harness, filename: &str) -> Option<String> {
    sqlx::query_scalar(
        r#"
        SELECT series.external_ids ->> 'tvmaze'
        FROM media_files mf
        JOIN source_objects so ON so.id = mf.source_object_id
        JOIN media_items ep ON ep.id = mf.item_id AND ep.item_kind = 'episode'
        JOIN media_items season ON season.id = ep.parent_id
        JOIN media_items series ON series.id = season.parent_id
        WHERE so.filename = $1
        "#,
    )
    .bind(filename)
    .fetch_optional(h.worker.state.db.pool())
    .await
    .unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn extras_missing_episodes_and_same_named_shows() {
    let media = tempfile::tempdir().unwrap();
    let root = media.path();
    for (i, rel) in [
        "TV/Starfall/Season 01/Starfall.S01E01.mkv",
        "TV/Starfall/Season 01/Starfall.S01E03.mkv",
        "TV/Starfall/Featurettes/Inside Starfall.mkv",
        "TV/The Bureau (UK)/Series 1/The Bureau (UK) - S01E02.mkv",
        "TV/The Bureau/Season 3/The.Bureau.S03E04.mkv",
        "Movies/Orbital (2020)/Orbital (2020).mkv",
        "Movies/Orbital (2020)/Orbital (2020)-trailer.mkv",
        "Movies/Orbital (2020)/Behind The Scenes/Building the Station.mkv",
        "Movies/Orbital (2020)/Sample/orbital-sample.mkv",
        // Scanned before its movie is there.
        "Movies/Nebula (2021)/Extras/Interview.mkv",
    ]
    .iter()
    .enumerate()
    {
        touch(root, rel, i as u8 + 1);
    }
    let release_samples = [
        ("Downloads/Joker (2019)/Sample/joker.sample.mkv", 200_u8),
        ("Movies/Heat (1995)/Sample/heat-sample.mkv", 201_u8),
        ("TV/Breaking Bad/Season 01/sample.mkv", 202_u8),
    ];
    for (rel, fill) in release_samples {
        touch(root, rel, fill);
    }

    let tvmaze = start_tvmaze().await;
    let h = Harness::start_with(
        root,
        WorkerRuntimeConfig {
            tvmaze_api_base_url: Some(tvmaze),
            ..nowhere_config()
        },
    )
    .await;
    h.scan().await;

    // The movie's extras, by title, with their kinds; the sample isn't one.
    let orbital = wait_until("the movie", async || item_id(&h, "movie", "Orbital").await).await;
    let extras = wait_until("the movie's extras", async || {
        let x = extras_of(&h, orbital).await;
        (x.len() == 2).then_some(x)
    })
    .await;
    assert_eq!(
        extras,
        vec![
            (
                "Building the Station".to_string(),
                "Behind the scenes".to_string()
            ),
            ("Trailer".to_string(), "Trailer".to_string()),
        ]
    );
    let sample_paths: Vec<String> = release_samples
        .iter()
        .map(|(path, _)| (*path).to_string())
        .collect();
    let sample_rows: Vec<(String, String, i64)> =
        wait_until("release samples to be excluded", || {
            let paths = sample_paths.clone();
            let pool = h.worker.state.db.pool().clone();
            async move {
                let rows = sqlx::query_as(
                    "SELECT so.relative_path, so.processing_state, COUNT(mf.id)::BIGINT
                 FROM source_objects so
                 LEFT JOIN media_files mf ON mf.source_object_id = so.id
                 WHERE so.relative_path = ANY($1)
                 GROUP BY so.id, so.relative_path, so.processing_state
                 ORDER BY so.relative_path",
                )
                .bind(&paths)
                .fetch_all(&pool)
                .await
                .unwrap();
                (rows.len() == 3
                    && rows
                        .iter()
                        .all(|(_, state, file_count)| state == "ready" && *file_count == 0))
                .then_some(rows)
            }
        })
        .await;
    assert_eq!(
        sample_rows
            .iter()
            .map(|(path, _, _)| path)
            .collect::<Vec<_>>(),
        sample_paths.iter().collect::<Vec<_>>()
    );
    for (rel, fill) in release_samples {
        assert_eq!(std::fs::read(root.join(rel)).unwrap(), vec![fill; 4096]);
    }
    let pending: Value = h.get("/api/v1/pending").await;
    for (rel, _) in release_samples {
        assert!(
            !pending
                .as_array()
                .unwrap()
                .iter()
                .any(|entry| entry["relative_path"] == rel),
            "release sample remained in Pending: {rel}"
        );
    }

    // The show's featurette: an extra of the show, not one of its seasons.
    let starfall = wait_until("the show", async || item_id(&h, "series", "Starfall").await).await;
    let show_extras = wait_until("the show's extra", async || {
        let x = extras_of(&h, starfall).await;
        (!x.is_empty()).then_some(x)
    })
    .await;
    assert_eq!(
        show_extras,
        vec![("Inside Starfall".to_string(), "Featurette".to_string())]
    );
    let children: Value = h.get(&format!("/api/v1/items/{starfall}/children")).await;
    let kinds: Vec<&str> = children
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["item_kind"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, vec!["season"], "extras aren't children: {children}");
    let found: Value = h.get("/api/v1/search?q=Inside%20Starfall").await;
    assert_eq!(found, json!([]), "extras stay out of search");

    // Missing: episode 2 aired and isn't here; episode 4 hasn't aired.
    let want = json!([{"season_number": 1, "episode_number": 2, "title": "Chapter 2", "air_date": "2019-01-08"}]);
    let missing = wait_until("only episode 2 missing", async || {
        let m: Value = h
            .get(&format!("/api/v1/items/{starfall}/missing-episodes"))
            .await;
        (m == want).then_some(m)
    })
    .await;
    let season = children.as_array().unwrap()[0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let season_missing: Value = h
        .get(&format!("/api/v1/items/{season}/missing-episodes"))
        .await;
    assert_eq!(season_missing, missing, "the season page lists the same");

    // Same-named shows: the country tag picks the British one; only the American one has a
    // third season.
    let uk = wait_until("the tagged show's episode", async || {
        show_of_file(&h, "The Bureau (UK) - S01E02.mkv").await
    })
    .await;
    assert_eq!(uk, "12");
    let us = wait_until("the third-season episode", async || {
        show_of_file(&h, "The.Bureau.S03E04.mkv").await
    })
    .await;
    assert_eq!(us, "11");

    // The extra scanned first waits; its movie arriving takes it.
    let interview_kind = |h: &Harness| {
        let pool = h.worker.state.db.pool().clone();
        async move {
            sqlx::query_as::<_, (String, Option<uuid::Uuid>)>(
                "SELECT mi.item_kind, mi.parent_id FROM media_items mi JOIN media_files mf ON mf.item_id = mi.id
                 JOIN source_objects so ON so.id = mf.source_object_id WHERE so.filename = 'Interview.mkv'",
            )
            .fetch_one(&pool)
            .await
            .unwrap()
        }
    };
    let state: String = wait_until("the waiting extra to settle", async || {
        sqlx::query_scalar::<_, String>(
            "SELECT processing_state FROM source_objects WHERE filename = 'Interview.mkv'",
        )
        .fetch_optional(h.worker.state.db.pool())
        .await
        .unwrap()
        .filter(|s| s == "uncategorized" || s == "ready")
    })
    .await;
    assert_eq!(state, "uncategorized");
    assert_eq!(interview_kind(&h).await.0, "unclassified_video");
    touch(root, "Movies/Nebula (2021)/Nebula (2021).mkv", 99);
    h.scan().await;
    let nebula = wait_until("the late movie", async || {
        item_id(&h, "movie", "Nebula").await
    })
    .await;
    let (kind, parent) = wait_until("the waiting extra to attach", async || {
        let row = interview_kind(&h).await;
        (row.0 == "extra").then_some(row)
    })
    .await;
    assert_eq!((kind.as_str(), parent), ("extra", Some(nebula)));
    assert_eq!(
        extras_of(&h, nebula).await,
        vec![("Interview".to_string(), "Extra".to_string())]
    );
    h.worker.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn same_named_films_without_a_year_are_told_apart_by_running_time() {
    let media = tempfile::tempdir().unwrap();
    // 137 minutes is the 1984 film; 155 the 2021 one.
    video(media.path(), "Movies/Dune.mkv", 137 * 60);
    video(media.path(), "Movies/Dune.mp4", 155 * 60);
    let tmdb = start_tmdb().await;
    let h = Harness::start_with(
        media.path(),
        WorkerRuntimeConfig {
            tmdb_api_base_url: Some(tmdb),
            ..nowhere_config()
        },
    )
    .await;
    h.put(
        "/api/v1/admin/settings/providers",
        json!({"tmdb_configured": true, "tmdb_api_key": "mock"}),
    )
    .await;
    h.scan().await;
    let filed = wait_until("both films", async || {
        let rows: Vec<(String, Option<i32>)> = sqlx::query_as(
            "SELECT so.filename, mi.year FROM media_items mi JOIN media_files mf ON mf.item_id = mi.id
             JOIN source_objects so ON so.id = mf.source_object_id
             WHERE mi.library_id = $1 AND mi.item_kind = 'movie' ORDER BY so.filename",
        )
        .bind(h.library.id)
        .fetch_all(h.worker.state.db.pool())
        .await
        .unwrap();
        (rows.len() == 2).then_some(rows)
    })
    .await;
    assert_eq!(
        filed,
        vec![
            ("Dune.mkv".to_string(), Some(1984)),
            ("Dune.mp4".to_string(), Some(2021)),
        ]
    );
    h.worker.shutdown().await;
}
