//! Listen > Music shelves: album artists with their albums and tracks, and the playlists the
//! caller used most recently.

mod common;

use std::time::Duration;

use common::{write_mp3, Harness};
use prism_protocol::{ArtistDetailResponse, ListenHomeResponse, PlaylistDetailResponse};
use reqwest::StatusCode;
use serde_json::json;

fn tagged(dir: &std::path::Path, file: &str, artist: &str, album: &str, title: &str, n: &str) {
    write_mp3(
        &dir.join(file),
        &[
            ("artist", artist),
            ("album_artist", artist),
            ("album", album),
            ("title", title),
            ("track", n),
        ],
    );
}

#[tokio::test]
async fn music_home_lists_artists_and_recently_used_playlists() {
    let media = tempfile::tempdir().unwrap();
    let music = media.path().join("Music");
    std::fs::create_dir_all(&music).unwrap();
    tagged(
        &music,
        "01.mp3",
        "Neon Fields",
        "Night Drive",
        "Overpass",
        "1",
    );
    tagged(
        &music,
        "02.mp3",
        "Neon Fields",
        "Night Drive",
        "Tunnel Lights",
        "2",
    );
    tagged(
        &music,
        "03.mp3",
        "neon fields ",
        "Day Drive",
        "Sunroof",
        "1",
    );
    tagged(&music, "04.mp3", "Quiet Harbor", "Low Tide", "Buoy", "1");

    // Catalogs point nowhere: this test needs no network.
    let h = Harness::start(media.path(), None).await;
    h.scan().await;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
    let home = loop {
        let home: ListenHomeResponse = h.get("/api/v1/listen/home").await;
        if home.artists.iter().map(|a| a.track_count).sum::<i64>() == 4 {
            break home;
        }
        assert!(tokio::time::Instant::now() < deadline, "ingest timed out");
        tokio::time::sleep(Duration::from_millis(250)).await;
    };

    // One entry per artist however the name is cased or padded, the busiest first.
    let names: Vec<_> = home
        .artists
        .iter()
        .map(|a| a.name.trim().to_lowercase())
        .collect();
    assert_eq!(names, ["neon fields", "quiet harbor"]);
    assert_eq!(
        (home.artists[0].album_count, home.artists[0].track_count),
        (2, 3)
    );
    assert!(home.recent_playlists.is_empty());

    let detail: ArtistDetailResponse = h.get("/api/v1/listen/artist?name=NEON%20FIELDS").await;
    assert_eq!(detail.albums.len(), 2);
    let mut titles: Vec<_> = detail.tracks.iter().map(|t| t.title.as_str()).collect();
    titles.sort();
    assert_eq!(titles, ["Overpass", "Sunroof", "Tunnel Lights"]);
    let missing = h
        .http
        .get(format!("{}/api/v1/listen/artist?name=Nobody", h.base))
        .bearer_auth(&h.token)
        .send()
        .await
        .unwrap();
    assert_eq!(missing.status(), StatusCode::NOT_FOUND);

    // Two playlists; playing the older one moves it to the front.
    let ids: Vec<_> = detail.tracks.iter().map(|t| t.id).collect();
    let mut playlists = Vec::new();
    for name in ["First", "Second"] {
        let created: PlaylistDetailResponse = serde_json::from_value(
            h.post(
                "/api/v1/playlists",
                json!({"name": name, "kind": "manual", "item_ids": ids}),
            )
            .await,
        )
        .unwrap();
        playlists.push(created.playlist.id);
    }
    let home: ListenHomeResponse = h.get("/api/v1/listen/home").await;
    let order: Vec<_> = home
        .recent_playlists
        .iter()
        .map(|p| p.playlist.name.as_str())
        .collect();
    assert_eq!(order, ["Second", "First"]);

    tokio::time::sleep(Duration::from_millis(20)).await;
    let played = h
        .http
        .post(format!(
            "{}/api/v1/playlists/{}/played",
            h.base, playlists[0]
        ))
        .bearer_auth(&h.token)
        .send()
        .await
        .unwrap();
    assert_eq!(played.status(), StatusCode::NO_CONTENT);
    let home: ListenHomeResponse = h.get("/api/v1/listen/home").await;
    let order: Vec<_> = home
        .recent_playlists
        .iter()
        .map(|p| p.playlist.name.as_str())
        .collect();
    assert_eq!(order, ["First", "Second"]);

    let unknown = h
        .http
        .post(format!(
            "{}/api/v1/playlists/{}/played",
            h.base,
            uuid::Uuid::new_v4()
        ))
        .bearer_auth(&h.token)
        .send()
        .await
        .unwrap();
    assert_eq!(unknown.status(), StatusCode::NOT_FOUND);
    h.worker.shutdown().await;
}
