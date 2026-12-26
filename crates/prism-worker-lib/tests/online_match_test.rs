//! Automatic online matching against mock MusicBrainz / OpenLibrary servers (the keyless music
//! catalogs point nowhere and are skipped): a confident match fills in ids, year and album; a
//! plausible one lands in Pending with suggestions that apply in one step and move the track onto
//! the suggested release; unrelated hits change nothing, a tagged track keeps its names,
//! and every request carries a generic User-Agent.

mod common;
#[path = "online_match/credits.rs"]
mod credits;
#[path = "online_match/isbn.rs"]
mod isbn;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use common::{write_mp3, write_pdf, Harness};
use prism_protocol::{
    FeatureSettingsDto, IdentifySuggestionsResponse, MediaItemDetailDto, MediaItemSummaryDto,
    PendingObjectDto, ReadHomeResponse,
};
use serde_json::{json, Value};
use tokio::sync::Notify;

/// `(path, query, user agent)` of every request the mock served.
type Seen = Arc<Mutex<Vec<(String, String, String)>>>;

fn record(seen: &Seen, path: &str, q: &HashMap<String, String>, headers: &HeaderMap) {
    let ua = headers
        .get("user-agent")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    let mut query: Vec<String> = q.iter().map(|(k, v)| format!("{k}={v}")).collect();
    query.sort();
    seen.lock()
        .unwrap()
        .push((path.into(), query.join("&"), ua));
}

async fn recordings(
    State(seen): State<Seen>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let first = !seen
        .lock()
        .unwrap()
        .iter()
        .any(|(p, _, _)| p == "/recording");
    record(&seen, "/recording", &q, &headers);
    if first {
        // MusicBrainz's way of saying "slow down": the lookup must back off and try again.
        return (StatusCode::SERVICE_UNAVAILABLE, [("retry-after", "1")]).into_response();
    }
    let query = q.get("query").cloned().unwrap_or_default();
    let recordings = if query.contains("Subliminal") && query.contains("EDRO") {
        // Same title, same artist, same length (the test file is one second long).
        json!([{
            "id": "rec-edro", "title": "Subliminal", "length": 1200, "score": 100,
            "artist-credit": [{"name": "EDRO", "joinphrase": ""}],
            "releases": [{"id": "rel-edro", "title": "Subliminal", "date": "2017-08-30"}]
        }])
    } else if query.contains("Fly Away") {
        // Right song, but a three-minute recording: worth suggesting, not applying.
        json!([{
            "id": "rec-flyaway", "title": "Fly Away", "length": 182000, "score": 100,
            "artist-credit": [
                {"name": "TheFatRat", "joinphrase": " feat. "},
                {"name": "Anjulie", "joinphrase": ""}
            ],
            "releases": [{"id": "rel-flyaway", "title": "Fly Away", "date": "2017-11-03"}]
        }])
    } else {
        json!([{
            "id": "rec-moonlight", "title": "Moonlight Sonata", "length": 900000, "score": 100,
            "artist-credit": [{"name": "Ludwig van Beethoven"}]
        }])
    };
    Json(json!({ "recordings": recordings })).into_response()
}

async fn books(
    State(seen): State<Seen>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Json<Value> {
    record(&seen, "/search.json", &q, &headers);
    let search = q.get("q").map(String::as_str).unwrap_or_default();
    if let Some(result) = credits::catalog(search) {
        return Json(result);
    }
    if search == "1984" {
        return Json(json!({"numFound":2, "docs":[
            {"key":"/works/OL1W", "title":"1984", "author_name":["A. Writer"]},
            {"key":"/works/OL2W", "title":"1984", "author_name":["George Orwell"]}
        ]}));
    }
    if search == "Seven Days" {
        return Json(json!({"numFound":20, "docs":[
            {"key":"/works/OL3W", "title":"Seven Days", "author_name":["Lee Green"]}
        ]}));
    }
    if search.starts_with("isbn:") {
        let work = json!({
            "key": "/works/OL55W", "title": "Field Notes", "author_name": ["Robin Lake"],
            "isbn": ["978-0-306-40615-7"], "first_publish_year": 1998, "cover_i": 55
        });
        let docs = match search {
            "isbn:9780306406157" => json!([{"key":"/works/OL1W", "title":"Unrelated"}, work]),
            "isbn:080442957X" => json!([work]),
            "isbn:9780140328721" => json!([
                {"key":"/works/OL2W", "title":"One", "isbn":["9780140328721"]},
                {"key":"/works/OL3W", "title":"Two", "isbn":["9780140328721"]}
            ]),
            _ => json!([{"key":"/works/OL4W", "title":"Unknown", "author_name":["Wrong"]}]),
        };
        return Json(json!({ "docs": docs }));
    }
    let title = q.get("title").cloned().unwrap_or_default();
    let docs = match title.as_str() {
        "Dune" => json!([{
            "key": "/works/OL893415W", "title": "Dune", "author_name": ["Frank Herbert"],
            "first_publish_year": 1965, "cover_i": 42
        }]),
        "The Hobbit" => json!([{
            "key": "/works/OL262758W", "title": "The Hobbit", "author_name": ["J.R.R. Tolkien"],
            "first_publish_year": 1937, "cover_i": 7
        }]),
        _ => {
            json!([{ "key": "/works/OL1W", "title": "The Secret Garden", "author_name": ["Frances Hodgson Burnett"] }])
        }
    };
    let total = if title == "The Hobbit" { 2 } else { 1 };
    Json(json!({ "numFound": total, "docs": docs }))
}

async fn cover(
    State(seen): State<Seen>,
    headers: HeaderMap,
) -> ([(&'static str, &'static str); 1], Vec<u8>) {
    record(&seen, "/b/id/cover", &HashMap::new(), &headers);
    (
        [("content-type", "image/jpeg")],
        vec![0xFF, 0xD8, 0xFF, 0xE0, 0, 0x10, 0xFF, 0xD9],
    )
}

async fn start_mock() -> (String, Seen) {
    serve_mock(None).await
}

struct Pause {
    path: &'static str,
    started: Notify,
    resume: Notify,
}

async fn serve_mock(pause: Option<Arc<Pause>>) -> (String, Seen) {
    let seen: Seen = Arc::default();
    let app = Router::new()
        .route("/recording", get(recordings))
        .route("/search.json", get(books))
        .route("/b/id/{file}", get(cover))
        .with_state(seen.clone())
        .layer(axum::middleware::from_fn(
            move |request: axum::extract::Request, next: axum::middleware::Next| {
                let pause = pause.clone();
                async move {
                    if let Some(gate) =
                        pause.filter(|gate| request.uri().path().starts_with(gate.path))
                    {
                        gate.started.notify_one();
                        gate.resume.notified().await;
                    }
                    next.run(request).await
                }
            },
        ));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (format!("http://{addr}"), seen)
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

async fn wait_for_enrichment(worker: &Harness, count: usize) {
    wait_until("metadata enrichment", || async {
        let jobs: Vec<Value> = worker.get("/api/v1/admin/jobs").await;
        let lookups: Vec<_> = jobs
            .iter()
            .filter(|job| job["job_type"] == "enrich_metadata")
            .collect();
        assert!(
            !lookups.iter().any(|job| job["state"] == "failed"),
            "{lookups:?}"
        );
        (lookups.len() >= count && lookups.iter().all(|job| job["state"] == "succeeded"))
            .then_some(())
    })
    .await;
}

#[tokio::test]
async fn shutdown_requeues_a_blocked_catalog_request_and_restart_completes_it_once() {
    for path in ["/search.json", "/b/id/"] {
        let media = tempfile::tempdir().unwrap();
        write_pdf(&media.path().join("9780306406157.pdf"), &[(10, "42")], &[]);
        let pause = Arc::new(Pause {
            path,
            started: Notify::new(),
            resume: Notify::new(),
        });
        let (mock, _) = serve_mock(Some(pause.clone())).await;
        let harness = Harness::start(media.path(), Some(&mock)).await;
        harness.scan().await;
        tokio::time::timeout(Duration::from_secs(30), pause.started.notified())
            .await
            .expect("online job reached the provider");
        let mut config = (*harness.worker.state.config).clone();
        let job: uuid::Uuid = sqlx::query_scalar(
            "SELECT id FROM jobs WHERE job_type='enrich_metadata' AND state='running'",
        )
        .fetch_one(harness.worker.state.db.pool())
        .await
        .unwrap();
        let started = tokio::time::Instant::now();
        let mut stop = std::pin::pin!(harness.worker.shutdown());
        // The provider request gives up by itself after 20 s.
        let stopped = tokio::time::timeout(Duration::from_secs(15), &mut stop).await;
        pause.resume.notify_one();
        if stopped.is_err() {
            stop.await;
            panic!("shutdown waited for the provider at {path}");
        }
        println!("Shutdown during {path} took {:?}", started.elapsed());
        let database = prism_db::PrismDb::connect(&config.data_dir, None)
            .await
            .unwrap();
        let state: (String, i32, bool) =
            sqlx::query_as("SELECT state, attempts, started_at IS NULL FROM jobs WHERE id=$1")
                .bind(job)
                .fetch_one(database.pool())
                .await
                .unwrap();
        database.shutdown().await;
        assert_eq!(state, ("queued".into(), 0, true));

        config.openlibrary_api_base_url = Some(start_mock().await.0);
        let worker = prism_worker_lib::PrismWorkerHandle::start(config, None)
            .await
            .unwrap();
        let result: (i32, i64, i64) = wait_until("recovered book and cover", || async {
            sqlx::query_as(
                "SELECT attempts, (SELECT count(*) FROM media_items WHERE item_kind='ebook'),
                        (SELECT count(*) FROM media_items WHERE external_ids->>'openlibrary'='OL55W'
                            AND poster_artifact_id IS NOT NULL)
                 FROM jobs WHERE id=$1 AND state='succeeded'",
            )
            .bind(job)
            .fetch_optional(worker.state.db.pool())
            .await
            .unwrap()
        })
        .await;
        worker.shutdown().await;
        assert_eq!(result, (1, 1, 1));
    }
}

#[tokio::test]
async fn complete_title_search_confirms_a_book_without_an_embedded_author() {
    let media = tempfile::tempdir().unwrap();
    let books = media.path().join("Books");
    std::fs::create_dir_all(&books).unwrap();
    write_pdf(&books.join("scan_0001.pdf"), &[(24, "Dune")], &[]);
    let (mock, seen) = start_mock().await;
    let worker = Harness::start(media.path(), Some(&mock)).await;
    worker.scan().await;
    wait_for_enrichment(&worker, 1).await;

    let read: ReadHomeResponse = worker.get("/api/v1/read/home").await;
    assert_eq!(read.all_books.len(), 1);
    let book: MediaItemDetailDto = worker
        .get(&format!("/api/v1/items/{}", read.all_books[0].id))
        .await;
    assert_eq!(book.summary.title, "Dune");
    assert_eq!(book.external_ids["openlibrary"], "OL893415W");
    assert_eq!(book.summary.year, Some(1965));
    assert_eq!(
        book.summary.author_or_artist.as_deref(),
        Some("Frank Herbert")
    );
    assert!(book.summary.poster_artifact_id.is_some());
    let pending: Vec<PendingObjectDto> = worker.get("/api/v1/pending").await;
    assert!(pending.is_empty(), "{pending:?}");
    assert_eq!(seen.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn descriptive_filenames_get_review_suggestions_but_recording_names_stay_private() {
    let media = tempfile::tempdir().unwrap();
    let music = media.path().join("Music/Downloads");
    std::fs::create_dir_all(&music).unwrap();
    write_mp3(&music.join("Fly Away.mp3"), &[]);
    write_mp3(&music.join("Voice 001.mp3"), &[]);
    let (mock, seen) = start_mock().await;
    let worker = Harness::start(media.path(), Some(&mock)).await;
    worker.scan().await;
    wait_for_enrichment(&worker, 2).await;

    let pending: Vec<PendingObjectDto> = worker.get("/api/v1/pending").await;
    assert_eq!(pending.len(), 2, "{pending:?}");
    for row in &pending {
        assert_eq!(row.item_kind, Some(prism_core::ItemKind::UnclassifiedAudio));
        assert_eq!(row.guess_artist, None);
        if row.filename == "Fly Away.mp3" {
            let suggestion = row.top_suggestion.as_ref().expect("catalog suggestion");
            assert_eq!(suggestion.external_id, "rec-flyaway");
            assert!(suggestion.evidence.starts_with("Only MusicBrainz"));
        } else {
            assert_eq!(row.filename, "Voice 001.mp3");
            assert_eq!(row.suggestion_count, 0);
        }
    }
    let requests = seen.lock().unwrap().clone();
    assert_eq!(requests.len(), 2, "one search and its retry: {requests:?}");
    assert!(requests
        .iter()
        .all(|(_, query, _)| query.contains("Fly Away")));
    worker.worker.shutdown().await;
}

#[tokio::test]
async fn import_probes_respect_settings_and_require_a_unique_book() {
    let media = tempfile::tempdir().unwrap();
    let (mock, seen) = start_mock().await;
    let worker = Harness::start(media.path(), Some(&mock)).await;
    let settings = "/api/v1/admin/settings/features";
    let probe = "/api/v1/identify/probe";
    worker
        .put(settings, json!({"online_metadata_enabled": false}))
        .await;
    for filename in [
        "1984 by George Orwell.pdf",
        "Winter Garden - Alice Brown.epub",
        "Morning Sun.mp3",
        "The Hobbit.m4b",
    ] {
        let result = worker.post(probe, json!({"filename": filename})).await;
        assert_eq!(result["candidates"], json!([]));
        assert!(result["confident_match"].is_null());
    }
    assert!(seen.lock().unwrap().is_empty());
    worker
        .put(settings, json!({"online_metadata_enabled": true}))
        .await;
    for (filename, count) in [("1984.epub", 2), ("Seven Days by Lee Green.pdf", 1)] {
        let result = worker.post(probe, json!({"filename": filename})).await;
        assert_eq!(result["candidates"].as_array().unwrap().len(), count);
        assert!(result["confident_match"].is_null(), "{result}");
    }
    let result = worker
        .post(probe, json!({"filename": "1984 by George Orwell.pdf"}))
        .await;
    assert_eq!(result["confident_match"]["external_id"], "OL2W");
    assert_eq!(result["confident_match"]["person"], "George Orwell");
    assert!(seen.lock().unwrap().iter().any(|(_, query, _)| {
        query.contains("author=George Orwell") && query.contains("q=1984")
    }));
    worker.worker.shutdown().await;
}

#[tokio::test]
async fn music_and_books_are_matched_online_or_sent_to_pending() {
    let media = tempfile::tempdir().unwrap();
    let music = media.path().join("Music/Downloads Mix");
    let books_dir = media.path().join("Books");
    std::fs::create_dir_all(&music).unwrap();
    std::fs::create_dir_all(&books_dir).unwrap();
    write_mp3(
        &music.join("- EDRO - Subliminal [Premiere]_1504125383286.mp3"),
        &[],
    );
    write_mp3(&music.join("TheFatRat - Fly Away feat. Anjulie.mp3"), &[]);
    write_mp3(&music.join("Nobody - Unheard Of.mp3"), &[]);
    write_mp3(
        &music.join("tagged.mp3"),
        &[("artist", "Tagged Artist"), ("title", "Tagged Song")],
    );
    write_pdf(
        &books_dir.join("dune.pdf"),
        &[(20, "Dune")],
        &[("Title", "Dune"), ("Author", "Frank Herbert")],
    );
    write_pdf(
        &books_dir.join("hobbit.pdf"),
        &[(24, "The Hobbit"), (10, "Chapter one")],
        &[],
    );
    write_pdf(
        &books_dir.join("01M7TQ62A898AZ6JAVFW7H45AW-export.pdf"),
        &[(10, "12")],
        &[],
    );

    let (mock, seen) = start_mock().await;
    let h = Harness::start(media.path(), Some(&mock)).await;
    let settings: FeatureSettingsDto = h.get("/api/v1/admin/settings/features").await;
    assert!(settings.online_metadata_enabled, "on by default");
    h.scan().await;

    // All lookups done: six searches (four tracks, two books), one retry and the book's cover.
    wait_until("online lookups", || async {
        let n = seen.lock().unwrap().len();
        (n >= 8).then_some(())
    })
    .await;
    let tracks: Vec<MediaItemSummaryDto> = h
        .get(&format!(
            "/api/v1/libraries/{}/items?kind=track",
            h.library.id
        ))
        .await;
    let by_title = |t: &str| tracks.iter().find(|i| i.title == t).unwrap().id;

    // Confident: ids and year filled, title and album untouched, not in Pending.
    let edro: MediaItemDetailDto = wait_until("EDRO matched", || async {
        let d: MediaItemDetailDto = h
            .get(&format!("/api/v1/items/{}", by_title("Subliminal")))
            .await;
        d.external_ids.get("musicbrainz").is_some().then_some(d)
    })
    .await;
    assert_eq!(edro.external_ids["musicbrainz"], "rec-edro");
    assert_eq!(edro.external_ids["musicbrainz_release"], "rel-edro");
    assert_eq!(edro.summary.year, Some(2017));
    assert_eq!(edro.summary.title, "Subliminal");
    assert_eq!(edro.summary.author_or_artist.as_deref(), Some("EDRO"));

    let read: ReadHomeResponse = h.get("/api/v1/read/home").await;
    let book_id = |t: &str| read.all_books.iter().find(|b| b.title == t).unwrap().id;
    let dune: MediaItemDetailDto = wait_until("Dune cover", || async {
        let d: MediaItemDetailDto = h.get(&format!("/api/v1/items/{}", book_id("Dune"))).await;
        d.summary.poster_artifact_id.is_some().then_some(d)
    })
    .await;
    assert_eq!(dune.external_ids["openlibrary"], "OL893415W");
    assert_eq!(dune.summary.year, Some(1965));
    assert_eq!(
        dune.summary.author_or_artist.as_deref(),
        Some("Frank Herbert")
    );

    // Plausible: in Pending with the candidate, still filed where ingest put it.
    let pending: Vec<PendingObjectDto> = wait_until("three in Pending", || async {
        let p: Vec<PendingObjectDto> = h.get("/api/v1/pending").await;
        (p.len() >= 3).then_some(p)
    })
    .await;
    let mut names: Vec<&str> = pending.iter().map(|p| p.filename.as_str()).collect();
    names.sort();
    assert_eq!(
        names,
        [
            "01M7TQ62A898AZ6JAVFW7H45AW-export.pdf",
            "TheFatRat - Fly Away feat. Anjulie.mp3",
            "hobbit.pdf"
        ],
        "an unrelated hit or a tagged file never lands in Pending"
    );
    let fly = pending
        .iter()
        .find(|p| p.filename.starts_with("TheFatRat"))
        .unwrap();
    let s: IdentifySuggestionsResponse = h
        .get(&format!(
            "/api/v1/pending/{}/suggestions",
            fly.source_object_id
        ))
        .await;
    assert_eq!(s.suggestions.len(), 1);
    assert_eq!(s.suggestions[0].provider, "musicbrainz");
    assert_eq!(s.suggestions[0].external_id, "rec-flyaway");
    assert_eq!(
        s.suggestions[0].detail.as_deref(),
        Some("TheFatRat feat. Anjulie · Fly Away")
    );
    // The Pending row carries what ingest parsed and the top suggestion for one-click accept.
    assert_eq!(fly.item_kind, Some(prism_core::ItemKind::Track));
    assert_eq!(fly.guess_title.as_deref(), Some("Fly Away (feat. Anjulie)"));
    assert_eq!(fly.guess_artist.as_deref(), Some("TheFatRat"));
    assert_eq!(
        fly.top_suggestion.as_ref().map(|t| t.id),
        Some(s.suggestions[0].id)
    );
    let hobbit_row = pending.iter().find(|p| p.filename == "hobbit.pdf").unwrap();
    assert_eq!(hobbit_row.guess_title.as_deref(), Some("The Hobbit"));
    assert_eq!(hobbit_row.guess_artist, None, "no author yet");

    // One click: the suggestion applies, the item leaves Pending, the track moves onto the
    // suggested release and its old single goes.
    let track_before: MediaItemDetailDto = h
        .get(&format!(
            "/api/v1/items/{}",
            by_title("Fly Away (feat. Anjulie)")
        ))
        .await;
    h.post(
        &format!(
            "/api/v1/pending/{}/suggestions/{}/apply",
            fly.source_object_id, s.suggestions[0].id
        ),
        json!({}),
    )
    .await;
    let track_after: MediaItemDetailDto = h
        .get(&format!("/api/v1/items/{}", track_before.summary.id))
        .await;
    assert_eq!(track_after.external_ids["musicbrainz"], "rec-flyaway");
    assert_ne!(
        track_after.summary.parent_id,
        track_before.summary.parent_id
    );
    let album: MediaItemDetailDto = h
        .get(&format!(
            "/api/v1/items/{}",
            track_after.summary.parent_id.unwrap()
        ))
        .await;
    assert_eq!(album.summary.title, "Fly Away");
    assert_eq!(album.summary.author_or_artist.as_deref(), Some("TheFatRat"));
    assert_eq!(
        track_after.summary.author_or_artist.as_deref(),
        Some("TheFatRat feat. Anjulie")
    );
    let albums: Vec<MediaItemSummaryDto> = h
        .get(&format!(
            "/api/v1/libraries/{}/items?kind=album",
            h.library.id
        ))
        .await;
    assert!(
        !albums.iter().any(|a| a.title == "Fly Away (feat. Anjulie)"),
        "the empty single is removed: {albums:?}"
    );

    // A tagged track was looked up for its missing album, but nothing related was found and it
    // keeps its tagged names.
    let tagged: MediaItemDetailDto = h
        .get(&format!("/api/v1/items/{}", by_title("Tagged Song")))
        .await;
    assert_eq!(
        tagged.summary.author_or_artist.as_deref(),
        Some("Tagged Artist")
    );

    // A book suggestion brings its author and cover along.
    let hobbit = pending.iter().find(|p| p.filename == "hobbit.pdf").unwrap();
    let s: IdentifySuggestionsResponse = h
        .get(&format!(
            "/api/v1/pending/{}/suggestions",
            hobbit.source_object_id
        ))
        .await;
    assert_eq!(s.suggestions[0].external_id, "OL262758W");
    h.post(
        &format!(
            "/api/v1/pending/{}/suggestions/{}/apply",
            hobbit.source_object_id, s.suggestions[0].id
        ),
        json!({}),
    )
    .await;
    let hobbit_item: MediaItemDetailDto = h
        .get(&format!("/api/v1/items/{}", book_id("The Hobbit")))
        .await;
    assert_eq!(
        hobbit_item.summary.author_or_artist.as_deref(),
        Some("J.R.R. Tolkien")
    );
    assert!(hobbit_item.summary.poster_artifact_id.is_some());
    let pending: Vec<PendingObjectDto> = h.get("/api/v1/pending").await;
    assert_eq!(
        pending.len(),
        1,
        "only the untitled PDF is left: {pending:?}"
    );

    // A manual Identify search narrows by the parsed artist.
    let hits: Vec<Value> = h
        .get("/api/v1/identify/search?kind=track&q=Fly%20Away&artist=TheFatRat")
        .await;
    assert_eq!(hits[0]["external_id"], "rec-flyaway");
    let manual = seen.lock().unwrap().last().cloned().unwrap();
    assert!(
        manual
            .1
            .contains(r#"recording:"Fly Away" AND artist:"TheFatRat""#),
        "{manual:?}"
    );

    // What went over the wire.
    let seen = seen.lock().unwrap().clone();
    for (path, query, ua) in &seen {
        assert!(ua.starts_with("PrismMediaServer/"), "{path}: UA {ua}");
        assert!(!ua.contains('@'), "no contact address in the UA: {ua}");
        assert!(
            !query.contains("Untitled"),
            "untitled books are not searched: {query}"
        );
    }
    // Six searches, the retry of the one that was told to back off, and the manual search.
    let searches = seen.iter().filter(|(p, _, _)| p != "/b/id/cover").count();
    assert_eq!(searches, 8, "{seen:?}");
    let recording_queries: Vec<&String> = seen
        .iter()
        .filter(|(p, _, _)| p == "/recording")
        .map(|(_, q, _)| q)
        .collect();
    assert_eq!(
        recording_queries[0], recording_queries[1],
        "the busy lookup is retried"
    );

    h.worker.shutdown().await;
}
