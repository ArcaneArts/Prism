//! Phase 6 Cycle 5: audiobooks from Audible and Audnexus (Open Library when Audible doesn't know
//! the book), podcast shows from the iTunes directory, and synced lyrics from LRCLIB, against one
//! local mock of every service.

mod common;

use std::collections::HashMap;
use std::path::Path;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::extract::{Path as UrlPath, Query, State};
use axum::http::{header, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use common::{write_mp3, Harness};
use prism_core::WorkerRuntimeConfig;
use serde_json::{json, Value};
use uuid::Uuid;

type Log = Arc<Mutex<Vec<String>>>;
type Q = Query<HashMap<String, String>>;

fn note(log: &Log, uri: &Uri) {
    log.lock().unwrap().push(uri.to_string());
}

fn person(names: &[&str]) -> Value {
    Value::Array(names.iter().map(|n| json!({ "name": n })).collect())
}

async fn audible(State(log): State<Log>, uri: Uri, Query(q): Q) -> Response {
    note(&log, &uri);
    let title = q.get("title").cloned().unwrap_or_default();
    let author = q.get("author").cloned().unwrap_or_default();
    let products = match (title.as_str(), author.as_str()) {
        ("The Hobbit", _) => json!([
            {"asin": "B0HOBBIT01", "title": "The Hobbit", "authors": person(&["J.R.R. Tolkien"]),
             "narrators": person(&["Andy Serkis"]), "runtime_length_min": 640},
            {"asin": "B0HOBBIT02", "title": "The Hobbit", "authors": person(&["J. R. R. Tolkien"]),
             "narrators": person(&["Rob Inglis"]), "runtime_length_min": 683}
        ]),
        ("Atomic Habits", "James Clear") => json!([
            {"asin": "B07RFSSYBH", "title": "Atomic Habits", "authors": person(&["James Clear"]),
             "narrators": person(&["James Clear"]), "runtime_length_min": 335}
        ]),
        _ => json!([]),
    };
    Json(json!({ "products": products })).into_response()
}

async fn audnexus_book(
    State(log): State<Log>,
    uri: Uri,
    UrlPath(asin): UrlPath<String>,
) -> Response {
    note(&log, &uri);
    let book = match asin.as_str() {
        "B08G9PRS1K" => json!({
            "asin": asin, "title": "Project Hail Mary", "authors": person(&["Andy Weir"]),
            "narrators": person(&["Ray Porter"]), "releaseDate": "2021-05-04T00:00:00.000Z",
            "publisherName": "Audible Studios",
            "summary": "<p>A lone astronaut must save the earth.</p>",
            "seriesPrimary": null, "image": null
        }),
        "B07RFSSYBH" => json!({
            "asin": asin, "title": "Atomic Habits", "authors": person(&["James Clear"]),
            "narrators": person(&["James Clear"]), "releaseDate": "2018-10-16T00:00:00.000Z",
            "seriesPrimary": {"name": "Habits", "position": "1"}
        }),
        "B0HOBBIT01" => json!({
            "asin": asin, "title": "The Hobbit", "authors": person(&["J.R.R. Tolkien"]),
            "narrators": person(&["Andy Serkis"]), "releaseDate": "2020-09-17T00:00:00.000Z",
            "seriesPrimary": {"name": "Middle-earth", "position": "0"}
        }),
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    Json(book).into_response()
}

async fn audnexus_chapters(
    State(log): State<Log>,
    uri: Uri,
    UrlPath(asin): UrlPath<String>,
) -> Response {
    note(&log, &uri);
    if asin != "B08G9PRS1K" {
        return StatusCode::NOT_FOUND.into_response();
    }
    Json(json!({
        "asin": asin, "isAccurate": true, "runtimeLengthMs": 120_000,
        "chapters": [
            {"title": "Opening Credits", "startOffsetMs": 0, "lengthMs": 10_000},
            {"title": "Chapter 1", "startOffsetMs": 10_000, "lengthMs": 60_000},
            {"title": "Chapter 2", "startOffsetMs": 70_000, "lengthMs": 50_000}
        ]
    }))
    .into_response()
}

async fn openlibrary(State(log): State<Log>, uri: Uri, Query(q): Q) -> Response {
    note(&log, &uri);
    let docs = if q.get("title").map(String::as_str) == Some("Obscure Book") {
        json!([{"key": "/works/OL77W", "title": "Obscure Book", "author_name": ["Ann Author"],
                "first_publish_year": 1999}])
    } else {
        json!([])
    };
    Json(json!({ "docs": docs })).into_response()
}

async fn itunes(State(log): State<Log>, uri: Uri, Query(q): Q) -> Response {
    note(&log, &uri);
    if q.get("media").map(String::as_str) != Some("podcast") {
        return Json(json!({"resultCount": 0, "results": []})).into_response();
    }
    let art = ART_URL.lock().unwrap().clone();
    Json(json!({"resultCount": 2, "results": [
        {"collectionId": 173001861, "collectionName": "Dan Carlin's Hardcore History",
         "artistName": "Dan Carlin", "artworkUrl600": art, "primaryGenreName": "History"},
        {"collectionId": 5, "collectionName": "Softcore Mystery", "artistName": "Someone"}
    ]}))
    .into_response()
}

static ART_URL: Mutex<String> = Mutex::new(String::new());

/// A 1×1 PNG.
const PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4,
    0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x00, 0x01, 0x00, 0x00,
    0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE,
    0x42, 0x60, 0x82,
];

async fn artwork(State(log): State<Log>, uri: Uri) -> Response {
    note(&log, &uri);
    ([(header::CONTENT_TYPE, "image/png")], PNG).into_response()
}

async fn lrclib_get(State(log): State<Log>, uri: Uri, Query(q): Q) -> Response {
    note(&log, &uri);
    let artist = q.get("artist_name").cloned().unwrap_or_default();
    let track = q.get("track_name").cloned().unwrap_or_default();
    match (artist.as_str(), track.as_str()) {
        ("Adele", "Hello") => Json(json!({
            "trackName": "Hello", "artistName": "Adele", "duration": 1.0, "instrumental": false,
            "plainLyrics": "Hello, it's me", "syncedLyrics": "[00:00.50]Hello, it's me"
        }))
        .into_response(),
        ("Instrumental Band", "Calm") => Json(json!({
            "trackName": "Calm", "artistName": "Instrumental Band", "duration": 1.0,
            "instrumental": true, "plainLyrics": null, "syncedLyrics": null
        }))
        .into_response(),
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn lrclib_search(State(log): State<Log>, uri: Uri) -> Response {
    note(&log, &uri);
    Json(json!([])).into_response()
}

async fn start_mock(log: Log) -> String {
    let app = Router::new()
        .route("/audible/1.0/catalog/products", get(audible))
        .route("/audnexus/books/{asin}", get(audnexus_book))
        .route("/audnexus/books/{asin}/chapters", get(audnexus_chapters))
        .route("/ol/search.json", get(openlibrary))
        .route("/itunes/search", get(itunes))
        .route("/art/{name}", get(artwork))
        .route("/lrclib/api/get", get(lrclib_get))
        .route("/lrclib/api/search", get(lrclib_search))
        .with_state(log);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    format!("http://{addr}")
}

/// A silent AAC audiobook (`.m4b`) of `secs` seconds with `tags`.
fn write_m4b(path: &Path, secs: u32, tags: &[(&str, &str)]) {
    let mut cmd = Command::new("ffmpeg");
    cmd.args([
        "-loglevel",
        "error",
        "-y",
        "-f",
        "lavfi",
        "-i",
        "anullsrc=r=22050:cl=mono",
    ])
    .args([
        "-t",
        &secs.to_string(),
        "-c:a",
        "aac",
        "-b:a",
        "16k",
        "-map_metadata",
        "-1",
    ]);
    for (k, v) in tags {
        cmd.arg("-metadata").arg(format!("{k}={v}"));
    }
    let status = cmd
        .args(["-f", "mp4"])
        .arg(path)
        .status()
        .expect("run ffmpeg");
    assert!(status.success());
}

fn touch_dir(root: &Path, rel: &str) -> std::path::PathBuf {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    p
}

async fn wait_for<T>(what: &str, mut check: impl AsyncFnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + Duration::from_secs(90);
    loop {
        if let Some(v) = check().await {
            return v;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

#[derive(sqlx::FromRow, Debug)]
struct Book {
    id: Uuid,
    title: String,
    year: Option<i32>,
    overview: Option<String>,
    has_cover: bool,
    external_ids: Value,
    author: Option<String>,
    narrator: Option<String>,
    series_name: Option<String>,
    series_index: Option<f32>,
    asin: Option<String>,
    chapters: i64,
}

async fn book(h: &Harness, file: &str) -> Option<Book> {
    sqlx::query_as(
        "SELECT mi.id, mi.title, mi.year, mi.overview, mi.poster_artifact_id IS NOT NULL AS has_cover,
                mi.external_ids, ad.author, ad.narrator, ad.series_name, ad.series_index, ad.asin,
                (SELECT COUNT(*) FROM media_chapters c WHERE c.item_id = mi.id) AS chapters
         FROM source_objects so JOIN media_files mf ON mf.source_object_id = so.id
         JOIN media_items mi ON mi.id = mf.item_id
         JOIN audiobook_details ad ON ad.item_id = mi.id
         WHERE so.filename = $1",
    )
    .bind(file)
    .fetch_optional(h.worker.state.db.pool())
    .await
    .unwrap()
}

/// The book once its online lookup has run (it records the question it answered).
async fn looked_up(h: &Harness, file: &str) -> Book {
    wait_for(file, async || {
        book(h, file)
            .await
            .filter(|b| b.external_ids.get("prism_listen_lookup").is_some())
    })
    .await
}

/// A track's synced lyrics, their source and whether LRCLIB was asked.
async fn track_lyrics(h: &Harness, title: &str) -> Option<(Option<String>, Option<String>, bool)> {
    sqlx::query_as(
        "SELECT mt.lyrics_lrc, mt.lyrics_source, mt.lyrics_checked_at IS NOT NULL
         FROM media_items mi JOIN music_track_details mt ON mt.item_id = mi.id
         WHERE mi.title = $1",
    )
    .bind(title)
    .fetch_optional(h.worker.state.db.pool())
    .await
    .unwrap()
}

#[tokio::test]
async fn audiobooks_podcasts_and_lyrics_come_from_keyless_catalogs() {
    prism_media::polite::set_gap_override(Some(Duration::ZERO));
    let log: Log = Arc::default();
    let mock = start_mock(log.clone()).await;
    *ART_URL.lock().unwrap() = format!("{mock}/art/hh.png");

    let media = tempfile::tempdir().unwrap();
    let root = media.path();
    // An ASIN in the name; Audnexus has chapters for a book this long.
    write_m4b(
        &touch_dir(
            root,
            "Audiobooks/Andy Weir - Project Hail Mary [B08G9PRS1K].m4b",
        ),
        120,
        &[],
    );
    // Two editions of one work: the author is certain, the narrator isn't.
    write_m4b(&touch_dir(root, "Downloads/The Hobbit.m4b"), 60, &[]);
    // Author and title the other way round.
    write_m4b(
        &touch_dir(root, "Audiobooks/Atomic Habits - James Clear.m4b"),
        60,
        &[],
    );
    // Unknown to Audible: Open Library names its author.
    write_m4b(&touch_dir(root, "Audiobooks/Obscure Book.m4b"), 60, &[]);
    // Two episodes of one show: one directory lookup.
    write_mp3(
        &touch_dir(
            root,
            "Podcasts/Hardcore History/Show 68 - Blueprint for Armageddon I.mp3",
        ),
        &[],
    );
    write_mp3(
        &touch_dir(
            root,
            "Podcasts/Hardcore History/Show 69 - Supernova in the East.mp3",
        ),
        &[],
    );
    // Lyrics: one LRCLIB has, one instrumental, one with its own .lrc beside it.
    let tags = |artist: &'static str, title: &'static str, album: &'static str| {
        vec![
            ("artist", artist),
            ("title", title),
            ("album", album),
            ("track", "1"),
        ]
    };
    write_mp3(
        &touch_dir(root, "Music/Adele/25/01 Hello.mp3"),
        &tags("Adele", "Hello", "25"),
    );
    write_mp3(
        &touch_dir(root, "Music/Instrumental Band/Quiet/01 Calm.mp3"),
        &tags("Instrumental Band", "Calm", "Quiet"),
    );
    write_mp3(
        &touch_dir(root, "Music/Coldplay/Parachutes/05 Yellow.mp3"),
        &tags("Coldplay", "Yellow", "Parachutes"),
    );
    std::fs::write(
        root.join("Music/Coldplay/Parachutes/05 Yellow.lrc"),
        "[00:00.10]Look at the stars\n",
    )
    .unwrap();

    let base = |p: &str| Some(format!("{mock}/{p}"));
    let nowhere = Some("http://127.0.0.1:9".to_string());
    let h = Harness::start_with(
        root,
        WorkerRuntimeConfig {
            audible_api_base_url: base("audible"),
            audnexus_api_base_url: base("audnexus"),
            openlibrary_api_base_url: base("ol"),
            itunes_api_base_url: base("itunes"),
            lrclib_api_base_url: base("lrclib"),
            deezer_api_base_url: nowhere.clone(),
            musicbrainz_api_base_url: nowhere.clone(),
            coverart_api_base_url: nowhere.clone(),
            tvmaze_api_base_url: nowhere.clone(),
            tmdb_api_base_url: nowhere,
            ..Default::default()
        },
    )
    .await;
    h.scan().await;

    // The ASIN goes straight to Audnexus: narrator, publisher, year, summary and its chapters.
    let phm = looked_up(&h, "Andy Weir - Project Hail Mary [B08G9PRS1K].m4b").await;
    assert_eq!(phm.title, "Project Hail Mary");
    assert_eq!(phm.author.as_deref(), Some("Andy Weir"));
    assert_eq!(phm.narrator.as_deref(), Some("Ray Porter"));
    assert_eq!(phm.asin.as_deref(), Some("B08G9PRS1K"));
    assert_eq!(phm.year, Some(2021));
    assert_eq!(
        phm.overview.as_deref(),
        Some("A lone astronaut must save the earth.")
    );
    assert_eq!(
        phm.chapters, 3,
        "Audnexus chapters for a book of the same length"
    );
    let titles: Vec<String> = sqlx::query_scalar(
        "SELECT title FROM media_chapters WHERE item_id = $1 ORDER BY chapter_index",
    )
    .bind(phm.id)
    .fetch_all(h.worker.state.db.pool())
    .await
    .unwrap();
    assert_eq!(titles, ["Opening Credits", "Chapter 1", "Chapter 2"]);

    // Two editions: the work's author and series, but no narrator or ASIN from one edition.
    let hobbit = looked_up(&h, "The Hobbit.m4b").await;
    assert_eq!(hobbit.author.as_deref(), Some("J.R.R. Tolkien"));
    assert_eq!(
        hobbit.narrator, None,
        "two editions with different narrators"
    );
    assert_eq!(hobbit.asin, None);
    assert_eq!(hobbit.series_name.as_deref(), Some("Middle-earth"));
    assert_eq!(
        hobbit.year, None,
        "an edition's release year isn't the work's"
    );

    // `Atomic Habits - James Clear` read the other way round.
    let habits = looked_up(&h, "Atomic Habits - James Clear.m4b").await;
    assert_eq!(habits.title, "Atomic Habits");
    assert_eq!(habits.author.as_deref(), Some("James Clear"));
    assert_eq!(habits.series_name.as_deref(), Some("Habits"));
    assert_eq!(habits.series_index, Some(1.0));
    assert!(habits.external_ids.get("prism_order_guess").is_none());

    // Audible doesn't know it: Open Library's author and year.
    let obscure = looked_up(&h, "Obscure Book.m4b").await;
    assert_eq!(obscure.author.as_deref(), Some("Ann Author"));
    assert_eq!(obscure.year, Some(1999));
    assert_eq!(obscure.external_ids["openlibrary"], "OL77W");
    assert!(!obscure.has_cover);

    // Podcasts: the directory's name and artwork, numbers out of the titles, one lookup.
    let episodes: Vec<(String, Option<String>, Option<i32>, bool)> =
        wait_for("podcast shows", async || {
            let rows: Vec<(String, Option<String>, Option<i32>, bool)> = sqlx::query_as(
            "SELECT mi.title, ped.show_name, ped.episode_number, mi.poster_artifact_id IS NOT NULL
             FROM media_items mi JOIN podcast_episode_details ped ON ped.item_id = mi.id
             ORDER BY ped.episode_number",
        )
        .fetch_all(h.worker.state.db.pool())
        .await
        .unwrap();
            (rows.len() == 2 && rows.iter().all(|r| r.3)).then_some(rows)
        })
        .await;
    assert_eq!(
        episodes,
        vec![
            (
                "Blueprint for Armageddon I".into(),
                Some("Dan Carlin's Hardcore History".into()),
                Some(68),
                true
            ),
            (
                "Supernova in the East".into(),
                Some("Dan Carlin's Hardcore History".into()),
                Some(69),
                true
            ),
        ]
    );
    let seen = log.lock().unwrap().clone();
    let podcast_searches = seen
        .iter()
        .filter(|u| u.starts_with("/itunes/search") && u.contains("media=podcast"))
        .count();
    assert_eq!(podcast_searches, 1, "the show is looked up once: {seen:?}");
    assert_eq!(
        seen.iter().filter(|u| u.starts_with("/art/")).count(),
        1,
        "{seen:?}"
    );

    // Lyrics: LRCLIB's for Hello, none for an instrumental, and the .lrc beside Yellow kept.
    let lyrics = |title: &'static str| track_lyrics(&h, title);
    let hello = wait_for("Hello's lyrics", async || {
        lyrics("Hello").await.filter(|l| l.2)
    })
    .await;
    assert_eq!(hello.0.as_deref(), Some("[00:00.50]Hello, it's me"));
    assert_eq!(hello.1.as_deref(), Some("lrclib"));
    let calm = wait_for("Calm's lookup", async || {
        lyrics("Calm").await.filter(|l| l.2)
    })
    .await;
    assert_eq!(
        (calm.0, calm.1),
        (None, None),
        "instrumental: nothing stored"
    );
    let yellow = lyrics("Yellow").await.unwrap();
    assert_eq!(yellow.0.as_deref(), Some("[00:00.10]Look at the stars\n"));
    assert_eq!(yellow.1.as_deref(), Some("file"));
    assert!(!yellow.2, "a track with its own lyrics never asks LRCLIB");

    // The item API says where the lyrics came from.
    let hello_id: Uuid = sqlx::query_scalar("SELECT id FROM media_items WHERE title = 'Hello'")
        .fetch_one(h.worker.state.db.pool())
        .await
        .unwrap();
    let detail: Value = h.get(&format!("/api/v1/items/{hello_id}")).await;
    assert_eq!(detail["track_meta"]["lyrics_source"], "lrclib", "{detail}");
    assert_eq!(
        detail["track_meta"]["lyrics_lrc"],
        "[00:00.50]Hello, it's me"
    );

    // A rescan asks nothing again: every answer is kept.
    let before = log.lock().unwrap().len();
    h.post(
        &format!("/api/v1/admin/libraries/{}/reidentify", h.library.id),
        json!({}),
    )
    .await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    wait_for("the rescan to settle", async || {
        let busy: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM jobs WHERE state IN ('queued', 'running')
                            AND run_after <= NOW())",
        )
        .fetch_one(h.worker.state.db.pool())
        .await
        .unwrap();
        (!busy).then_some(())
    })
    .await;
    let again: Vec<String> = log.lock().unwrap()[before..].to_vec();
    assert!(
        again.iter().all(|u| !u.contains("media=podcast")
            && !u.starts_with("/lrclib/")
            && !u.starts_with("/art/")
            && !u.contains("Obscure")),
        "nothing is asked twice: {again:?}"
    );
    let phm = book(&h, "Andy Weir - Project Hail Mary [B08G9PRS1K].m4b")
        .await
        .unwrap();
    assert_eq!(phm.narrator.as_deref(), Some("Ray Porter"));
    assert_eq!(phm.chapters, 3, "Audnexus chapters survive a rescan");
    let hello = lyrics("Hello").await.unwrap();
    assert_eq!(hello.1.as_deref(), Some("lrclib"));
    h.worker.shutdown().await;
}
