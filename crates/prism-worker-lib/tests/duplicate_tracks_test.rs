//! A song stored twice (the same bytes in two places) shows once; a copy that differs shows too.

mod common;

use std::time::Duration;

use common::{write_mp3, Harness};
use prism_protocol::{
    ArtistDetailResponse, ArtistSummaryDto, GenreSummaryDto, ListenHomeResponse,
    MediaItemDetailDto, MediaItemSummaryDto, PlaylistDetailResponse,
};
use serde_json::json;
use uuid::Uuid;

const TAGS: &[(&str, &str)] = &[
    ("artist", "Neon Fields"),
    ("album_artist", "Neon Fields"),
    ("album", "Night Drive"),
    ("title", "Overpass"),
    ("track", "1"),
    ("genre", "Synthwave"),
];

async fn select_kids(worker: &Harness) {
    let profile = worker
        .post(
            "/api/v1/me/profiles",
            json!({
                "name":"Kids", "is_kids":true, "max_content_rating":"PG", "allow_unrated":true
            }),
        )
        .await;
    let selected = worker
        .post(
            "/api/v1/me/profiles/select",
            json!({"profile_id":profile["id"]}),
        )
        .await;
    assert_eq!(selected["active_profile_id"], profile["id"]);
}

async fn expect_copy(worker: &Harness, expected: Uuid, playlist: Uuid, original: &[u8]) {
    let tracks: Vec<MediaItemSummaryDto> = worker.get("/api/v1/listen/items?kind=track").await;
    assert_eq!(
        tracks.iter().map(|track| track.id).collect::<Vec<_>>(),
        [expected]
    );
    let results: Vec<MediaItemSummaryDto> = worker.get("/api/v1/search?q=overpass").await;
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].id, expected);
    let artist: ArtistDetailResponse = worker.get("/api/v1/listen/artist?name=Neon%20Fields").await;
    assert_eq!(artist.artist.track_count, 1);
    assert_eq!(artist.tracks.len(), 1);
    assert_eq!(artist.tracks[0].id, expected);
    let smart: PlaylistDetailResponse = worker.get(&format!("/api/v1/playlists/{playlist}")).await;
    assert_eq!(smart.entries.len(), 1);
    assert_eq!(smart.entries[0].item.id, expected);
    let detail: MediaItemDetailDto = worker.get(&format!("/api/v1/items/{expected}")).await;
    let response = worker
        .http
        .get(format!(
            "{}/api/v1/stream/{}",
            worker.base, detail.files[0].id
        ))
        .bearer_auth(&worker.token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    assert_eq!(response.bytes().await.unwrap().as_ref(), original);
}

#[tokio::test]
async fn a_detached_or_restricted_copy_cannot_hide_the_playable_track() {
    let media = tempfile::tempdir().unwrap();
    let backup = tempfile::tempdir().unwrap();
    let path = media.path().join("Overpass.mp3");
    let copy = backup.path().join("Overpass.mp3");
    write_mp3(&path, TAGS);
    std::fs::copy(&path, &copy).unwrap();
    let original = std::fs::read(&path).unwrap();
    let worker = Harness::start(media.path(), None).await;
    let second = worker
        .post(
            "/api/v1/admin/sources",
            json!({
                "name":"Backup", "driver_kind":"local_fs", "root_path_or_prefix":backup.path(),
                "access_mode":"read_only", "watch_enabled":false
            }),
        )
        .await;
    let mut sources = worker.library.sources.clone();
    let mut attachment = sources[0].clone();
    attachment.source_id = serde_json::from_value(second["id"].clone()).unwrap();
    attachment.priority = 1;
    sources.push(attachment);
    let route = format!("/api/v1/admin/libraries/{}/sources", worker.library.id);
    worker.put(&route, json!({"sources":sources})).await;
    for source in &sources {
        worker
            .post(
                &format!("/api/v1/admin/sources/{}/scan", source.source_id),
                json!({}),
            )
            .await;
    }
    let pool = worker.worker.state.db.pool();
    let copies: Vec<(Uuid, Uuid)> = tokio::time::timeout(Duration::from_secs(60), async {
        loop {
            let rows = sqlx::query_as(
                "SELECT mi.id, so.source_id FROM media_items mi
                 JOIN media_files mf ON mf.item_id = mi.id JOIN source_objects so ON so.id = mf.source_object_id
                 WHERE mi.item_kind = 'track' AND so.processing_state = 'ready' ORDER BY mi.id",
            ).fetch_all(pool).await.unwrap();
            if rows.len() == 2 {
                break rows;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }).await.unwrap();
    let smart = worker.post("/api/v1/playlists", json!({
        "name":"Road", "kind":"smart",
        "smart_rules":{"match_mode":"all", "rules":[{"field":"title", "operator":"contains", "value":"Overpass"}]}
    })).await;
    let playlist = serde_json::from_value(smart["playlist"]["id"].clone()).unwrap();
    let (first, first_source) = copies[0];
    let (other, _) = copies[1];
    expect_copy(&worker, first, playlist, &original).await;
    let remaining: Vec<_> = sources
        .iter()
        .filter(|source| source.source_id != first_source)
        .collect();
    worker.put(&route, json!({"sources": remaining})).await;
    expect_copy(&worker, other, playlist, &original).await;
    // Reattachment schedules a scan. Prove it finds the file again before
    // simulating a separate loss, or that scan can clear our missing flag.
    sqlx::query("UPDATE source_objects SET is_missing = TRUE WHERE source_id = $1")
        .bind(first_source)
        .execute(pool)
        .await
        .unwrap();
    worker.put(&route, json!({"sources":sources})).await;
    tokio::time::timeout(Duration::from_secs(30), async {
        while sqlx::query_scalar::<_, bool>(
            "SELECT is_missing FROM source_objects WHERE source_id = $1",
        )
        .bind(first_source)
        .fetch_one(pool)
        .await
        .unwrap()
        {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("reattaching the source should rediscover the original");
    expect_copy(&worker, first, playlist, &original).await;
    for (missing, expected) in [(true, other), (false, first)] {
        sqlx::query("UPDATE source_objects SET is_missing = $1 WHERE source_id = $2")
            .bind(missing)
            .bind(first_source)
            .execute(pool)
            .await
            .unwrap();
        expect_copy(&worker, expected, playlist, &original).await;
    }
    sqlx::query("UPDATE media_items SET content_rating = 'R' WHERE id = $1")
        .bind(first)
        .execute(pool)
        .await
        .unwrap();
    select_kids(&worker).await;
    expect_copy(&worker, other, playlist, &original).await;
    worker.worker.shutdown().await;
    assert_eq!(std::fs::read(path).unwrap(), original);
    assert_eq!(std::fs::read(copy).unwrap(), original);
}

#[tokio::test]
async fn hidden_music_does_not_appear_in_artist_genre_or_album_counts() {
    let media = tempfile::tempdir().unwrap();
    write_mp3(&media.path().join("Overpass.mp3"), TAGS);
    let worker = Harness::start(media.path(), None).await;
    worker.scan().await;
    let album = tokio::time::timeout(Duration::from_secs(60), async {
        loop {
            let home: ListenHomeResponse = worker.get("/api/v1/listen/home").await;
            if home
                .artists
                .first()
                .is_some_and(|artist| artist.track_count == 1)
            {
                break home.recent_albums[0].id;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .unwrap();
    let genres: Vec<GenreSummaryDto> = worker.get("/api/v1/listen/genres").await;
    assert_eq!(genres[0].track_count, 1);
    let pool = worker.worker.state.db.pool();
    sqlx::query("UPDATE media_items SET content_rating = 'R' WHERE item_kind = 'track'")
        .execute(pool)
        .await
        .unwrap();
    select_kids(&worker).await;
    let detail: MediaItemDetailDto = worker.get(&format!("/api/v1/items/{album}")).await;
    let visible: ArtistDetailResponse =
        worker.get("/api/v1/listen/artist?name=Neon%20Fields").await;
    assert!(visible.tracks.is_empty());
    let genres: Vec<GenreSummaryDto> = worker.get("/api/v1/listen/genres").await;
    sqlx::query("UPDATE media_items SET content_rating = 'R' WHERE id = $1")
        .bind(album)
        .execute(pool)
        .await
        .unwrap();
    let hidden: ListenHomeResponse = worker.get("/api/v1/listen/home").await;
    let artists: Vec<ArtistSummaryDto> = worker.get("/api/v1/listen/artists").await;
    let hidden_genres: Vec<GenreSummaryDto> = worker.get("/api/v1/listen/genres").await;
    let response = worker
        .http
        .get(format!(
            "{}/api/v1/listen/artist?name=Neon%20Fields",
            worker.base
        ))
        .bearer_auth(&worker.token)
        .send()
        .await
        .unwrap();
    worker.worker.shutdown().await;
    assert_eq!(
        (
            detail.child_count,
            visible.artist.track_count,
            genres[0].track_count
        ),
        (0, 0, 0)
    );
    assert!(hidden.recent_albums.is_empty() && hidden.artists.is_empty());
    assert!(artists.is_empty() && hidden_genres.is_empty());
    assert_eq!(response.status(), reqwest::StatusCode::NOT_FOUND);
}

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
