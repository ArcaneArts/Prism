//! A song stored twice (the same bytes in two places) shows once; a copy that differs shows too.

mod common;

use std::time::Duration;

use common::{write_mp3, Harness};
use prism_protocol::{ArtistDetailResponse, MediaItemSummaryDto};

const TAGS: &[(&str, &str)] = &[
    ("artist", "Neon Fields"),
    ("album_artist", "Neon Fields"),
    ("album", "Night Drive"),
    ("title", "Overpass"),
    ("track", "1"),
];

#[tokio::test]
async fn identical_copies_of_a_song_show_once() {
    let media = tempfile::tempdir().unwrap();
    let music = media.path().join("Music");
    let copies = media.path().join("Backup");
    std::fs::create_dir_all(&music).unwrap();
    std::fs::create_dir_all(&copies).unwrap();
    write_mp3(&music.join("01 Overpass.mp3"), TAGS);
    std::fs::copy(music.join("01 Overpass.mp3"), copies.join("Overpass.mp3")).unwrap();
    // Same song, different bytes (another tag): not a copy.
    let mut edited = TAGS.to_vec();
    edited.push(("comment", "remaster"));
    write_mp3(&copies.join("Overpass (Remaster).mp3"), &edited);

    let h = Harness::start(media.path(), None).await;
    h.scan().await;
    let pool = h.worker.state.db.pool().clone();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
    loop {
        let (tracks, unfinished): (i64, i64) = sqlx::query_as(
            "SELECT (SELECT COUNT(*) FROM media_items WHERE item_kind = 'track'),
                    (SELECT COUNT(*) FROM source_objects WHERE processing_state <> 'ready')",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        if tracks == 3 && unfinished == 0 {
            break;
        }
        assert!(tokio::time::Instant::now() < deadline, "ingest timed out");
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    // The catalog keeps every file; only the lists fold the copy away.
    let same: i64 = sqlx::query_scalar(
        "SELECT COUNT(DISTINCT content_fingerprint) FROM source_objects
         WHERE filename IN ('01 Overpass.mp3', 'Overpass.mp3')",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(same, 1, "the copy should fingerprint the same");

    let artist: ArtistDetailResponse = h.get("/api/v1/listen/artist?name=Neon%20Fields").await;
    assert_eq!(artist.tracks.len(), 2, "one copy plus the remaster");
    assert_eq!(artist.artist.track_count, 2);
    assert_eq!(artist.albums.len(), 1);

    let album_id = artist.albums[0].id;
    let children: Vec<MediaItemSummaryDto> =
        h.get(&format!("/api/v1/items/{album_id}/children")).await;
    assert_eq!(children.len(), 2);

    let tracks: Vec<MediaItemSummaryDto> = h.get("/api/v1/listen/items?kind=track").await;
    assert_eq!(tracks.len(), 2);
    h.worker.shutdown().await;
}
