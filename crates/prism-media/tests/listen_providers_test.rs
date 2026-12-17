//! Audible search, Audnexus chapters, LRCLIB lyrics and iTunes podcast search against a local
//! mock of each service: the requests they make and how they read the answers.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use axum::extract::{Path, Query, State};
use axum::http::{StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use prism_media::itunes::{judge_podcast, ITunesClient};
use prism_media::{AudibleClient, AudnexusClient, LrclibClient};
use serde_json::json;

type Seen = Arc<Mutex<Vec<String>>>;
type Q = Query<HashMap<String, String>>;

fn remember(seen: &Seen, uri: &Uri) {
    seen.lock().unwrap().push(uri.to_string());
}

async fn audible(State(seen): State<Seen>, uri: Uri, Query(q): Q) -> Response {
    remember(&seen, &uri);
    let products = if q.get("title").map(String::as_str) == Some("Project Hail Mary") {
        json!([{
            "asin": "B08G9PRS1K", "title": "Project Hail Mary",
            "authors": [{"asin": "B00G0WYW92", "name": "Andy Weir"}],
            "narrators": [{"name": "Ray Porter"}],
            "runtime_length_min": 970, "release_date": "2021-05-04"
        }, {"asin": "B0NOTITLE1"}])
    } else {
        json!([])
    };
    Json(json!({"products": products, "total_results": 1})).into_response()
}

async fn chapters(State(seen): State<Seen>, uri: Uri, Path(asin): Path<String>) -> Response {
    remember(&seen, &uri);
    if asin != "B08G9PRS1K" {
        return StatusCode::NOT_FOUND.into_response();
    }
    Json(json!({
        "asin": asin, "isAccurate": true, "runtimeLengthMs": 58_200_000,
        "chapters": [
            {"title": "Opening Credits", "startOffsetMs": 0, "lengthMs": 20_000},
            {"title": "Chapter 1", "startOffsetMs": 20_000, "lengthMs": 58_180_000}
        ]
    }))
    .into_response()
}

async fn lrclib_get(State(seen): State<Seen>, uri: Uri, Query(q): Q) -> Response {
    remember(&seen, &uri);
    if q.get("track_name").map(String::as_str) == Some("Hello") {
        return Json(json!({
            "trackName": "Hello", "artistName": "Adele", "duration": 295.0,
            "instrumental": false, "plainLyrics": "Hello, it's me",
            "syncedLyrics": "[00:01.00]Hello, it's me"
        }))
        .into_response();
    }
    (
        StatusCode::NOT_FOUND,
        Json(json!({"code": 404, "name": "TrackNotFound"})),
    )
        .into_response()
}

async fn lrclib_search(State(seen): State<Seen>, uri: Uri) -> Response {
    remember(&seen, &uri);
    Json(json!([
        {"trackName": "Yellow", "artistName": "Coldplay", "duration": 300.0,
         "syncedLyrics": "[00:01.00]A different song", "instrumental": false},
        {"trackName": "Yellow", "artistName": "Coldplay", "duration": 269.0,
         "syncedLyrics": "[00:01.00]Look at the stars", "plainLyrics": "Look at the stars",
         "instrumental": false},
        {"trackName": "Yellow (Live)", "artistName": "Coldplay", "duration": 268.0,
         "syncedLyrics": "[00:01.00]Live", "instrumental": false}
    ]))
    .into_response()
}

async fn itunes(State(seen): State<Seen>, uri: Uri) -> Response {
    remember(&seen, &uri);
    Json(json!({"resultCount": 2, "results": [
        {"wrapperType": "track", "kind": "podcast", "collectionId": 173001861,
         "collectionName": "Dan Carlin's Hardcore History", "artistName": "Dan Carlin",
         "artworkUrl600": "https://example.invalid/hh600.jpg",
         "feedUrl": "https://example.invalid/hh.rss", "primaryGenreName": "History"},
        {"wrapperType": "track", "kind": "podcast", "collectionId": 2,
         "collectionName": "Hardcore Gaming", "artistName": "Someone",
         "artworkUrl100": "https://example.invalid/x/100x100bb.jpg"}
    ]}))
    .into_response()
}

#[tokio::test]
async fn listen_providers_read_their_services() {
    prism_media::polite::set_gap_override(Some(std::time::Duration::ZERO));
    let seen: Seen = Arc::default();
    let app = Router::new()
        .route("/1.0/catalog/products", get(audible))
        .route("/books/{asin}/chapters", get(chapters))
        .route("/api/get", get(lrclib_get))
        .route("/api/search", get(lrclib_search))
        .route("/search", get(itunes))
        .with_state(seen.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let srv = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    // Audible: title and author go into the search; a product with no title is dropped.
    let found = AudibleClient::new(Some(base.clone()))
        .search("Project Hail Mary", Some("Andy Weir"))
        .await
        .unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].asin, "B08G9PRS1K");
    assert_eq!(found[0].authors, vec!["Andy Weir".to_string()]);
    assert_eq!(found[0].narrators, vec!["Ray Porter".to_string()]);
    assert_eq!(
        (found[0].runtime_min, found[0].year),
        (Some(970), Some(2021))
    );

    // Audnexus chapters, and a book it doesn't know.
    let nexus = AudnexusClient::new(Some(base.clone()));
    let ch = nexus.chapters("B08G9PRS1K").await.unwrap().unwrap();
    assert_eq!(ch.chapters.len(), 2);
    assert_eq!(ch.chapters[1].start_offset_ms, 20_000);
    assert_eq!(ch.runtime_length_ms, Some(58_200_000));
    assert!(nexus.chapters("B000000000").await.unwrap().is_none());

    // LRCLIB: the exact lookup with album and length.
    let lrc = LrclibClient::new(Some(base.clone()));
    let hello = lrc
        .find("Adele", "Hello", Some("25"), Some(295_400))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(hello.synced.as_deref(), Some("[00:01.00]Hello, it's me"));
    // A miss falls back to the search, which takes the same name within two seconds only.
    let yellow = lrc
        .find("Coldplay", "Yellow", Some("Parachutes"), Some(268_600))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        yellow.synced.as_deref(),
        Some("[00:01.00]Look at the stars")
    );
    // Without a length the search can't tell recordings apart: nothing.
    assert_eq!(
        lrc.find("Coldplay", "Yellow", None, None).await.unwrap(),
        None
    );

    // iTunes podcasts: the only show holding every word, with its large artwork.
    let shows = ITunesClient::new(Some(base))
        .find_podcasts("Hardcore History")
        .await
        .unwrap();
    assert_eq!(shows.len(), 2);
    assert_eq!(
        shows[1].artwork_url.as_deref(),
        Some("https://example.invalid/x/1000x1000bb.jpg")
    );
    let show = judge_podcast("Hardcore History", &shows).unwrap();
    assert_eq!(show.name, "Dan Carlin's Hardcore History");
    assert_eq!(
        show.feed_url.as_deref(),
        Some("https://example.invalid/hh.rss")
    );

    let seen = seen.lock().unwrap().clone();
    assert!(
        seen[0].contains("title=Project+Hail+Mary") && seen[0].contains("author=Andy+Weir"),
        "{seen:?}"
    );
    assert!(seen.iter().any(|u| u.starts_with("/api/get?")
        && u.contains("album_name=25")
        && u.contains("duration=295")));
    assert!(seen.iter().any(|u| u.starts_with("/search?")
        && u.contains("media=podcast")
        && u.contains("entity=podcast")));
    srv.abort();
}
