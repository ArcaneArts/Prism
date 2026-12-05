//! An album with no cover of its own shows its track's artwork: here a song carrying embedded art
//! is matched onto a catalog release that has no cover.

mod common;

use std::process::Command;
use std::time::Duration;

use axum::routing::get;
use axum::{Json, Router};
use common::Harness;
use prism_protocol::{MediaItemDetailDto, MediaItemSummaryDto};
use serde_json::json;

/// A one-second silent MP3 with a small embedded cover and no tags.
fn mp3_with_cover(dir: &std::path::Path, name: &str) {
    let cover = dir.join("cover.png");
    let ok = Command::new("ffmpeg")
        .args([
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "color=c=red:s=64x64",
            "-frames:v",
            "1",
        ])
        .arg(&cover)
        .status()
        .expect("run ffmpeg");
    assert!(ok.success());
    let ok = Command::new("ffmpeg")
        .args([
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "anullsrc=r=44100:cl=mono",
            "-i",
        ])
        .arg(&cover)
        .args([
            "-t",
            "1",
            "-map",
            "0:a",
            "-map",
            "1:v",
            "-map_metadata",
            "-1",
            "-c:v",
            "png",
            "-id3v2_version",
            "3",
            "-metadata:s:v",
            "title=Album cover",
            "-metadata:s:v",
            "comment=Cover (front)",
            "-disposition:v",
            "attached_pic",
        ])
        .arg(dir.join(name))
        .status()
        .expect("run ffmpeg");
    assert!(ok.success());
    std::fs::remove_file(cover).unwrap();
}

/// MusicBrainz stand-in: one confident recording on a release the cover archive has nothing for
/// (every other path, the cover archive included, is a 404).
async fn start_mock() -> String {
    let app = Router::new().route(
        "/recording",
        get(|| async {
            Json(json!({ "recordings": [{
                "id": "rec-edro", "title": "Subliminal", "length": 1200, "score": 100,
                "artist-credit": [{"name": "EDRO", "joinphrase": ""}],
                "releases": [{"id": "rel-edro", "title": "Subliminal (Deluxe)", "date": "2017-08-30"}]
            }]}))
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    format!("http://{addr}")
}

#[tokio::test]
async fn an_album_without_a_cover_shows_its_tracks_art() {
    let media = tempfile::tempdir().unwrap();
    let music = media.path().join("Music/Downloads Mix");
    std::fs::create_dir_all(&music).unwrap();
    mp3_with_cover(&music, "- EDRO - Subliminal [Premiere]_1504125383286.mp3");

    let mock = start_mock().await;
    let h = Harness::start(media.path(), Some(&mock)).await;
    h.scan().await;

    // Matched onto the release, which becomes a new album.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
    let (track, album) = loop {
        let albums: Vec<MediaItemSummaryDto> = h
            .get(&format!(
                "/api/v1/libraries/{}/items?kind=album",
                h.library.id
            ))
            .await;
        let tracks: Vec<MediaItemSummaryDto> = h
            .get(&format!(
                "/api/v1/libraries/{}/items?kind=track",
                h.library.id
            ))
            .await;
        if let (Some(album), Some(track)) = (
            albums
                .into_iter()
                .find(|a| a.title == "Subliminal (Deluxe)"),
            tracks.into_iter().next(),
        ) {
            if track.parent_id == Some(album.id) {
                break (track, album);
            }
        }
        assert!(tokio::time::Instant::now() < deadline, "match timed out");
        tokio::time::sleep(Duration::from_millis(250)).await;
    };

    let track: MediaItemDetailDto = h.get(&format!("/api/v1/items/{}", track.id)).await;
    let art = track.summary.poster_artifact_id;
    assert!(art.is_some(), "the track keeps its embedded art");
    assert_eq!(
        album.poster_artifact_id, art,
        "the album shows the track's art"
    );
    h.worker.shutdown().await;
}
