//! Listen > Music shelves: album artists with their albums and tracks, and the playlists the
//! caller used most recently.

mod common;

use std::time::Duration;

use common::{write_mp3, Harness};
use prism_protocol::{
    ArtistDetailResponse, ArtistSummaryDto, GenreSummaryDto, ListenHomeResponse,
    ListeningStatsResponse, MediaItemSummaryDto, PlayHistoryEntryDto, PlaylistDetailResponse,
    PlaylistDto, UserActivityResponse,
};
use reqwest::StatusCode;
use serde_json::json;
use uuid::Uuid;

fn tagged(dir: &std::path::Path, file: &str, artist: &str, album: &str, title: &str, n: &str) {
    let genre = if artist.trim().eq_ignore_ascii_case("neon fields") {
        "Synthwave"
    } else {
        "Ambient; Chill"
    };
    write_mp3(
        &dir.join(file),
        &[
            ("genre", genre),
            ("artist", artist),
            ("album_artist", artist),
            ("album", album),
            ("title", title),
            ("track", n),
        ],
    );
}

#[tokio::test]
async fn listen_home_does_not_mix_shelves_across_a_scan() {
    scan_while_home_waits(
        "LOCK TABLE playlists IN ACCESS EXCLUSIVE MODE",
        "%FROM playlists p%",
    )
    .await;
    scan_while_home_waits(
        "LOCK TABLE playback_progress IN ACCESS EXCLUSIVE MODE",
        "%FROM playback_progress pp%",
    )
    .await;
}

async fn scan_while_home_waits(lock: &str, blocked_query: &str) {
    let media = tempfile::tempdir().unwrap();
    let worker = Harness::start(media.path(), None).await;
    let pool = worker.worker.state.db.pool();
    let mut barrier = pool.begin().await.unwrap();
    sqlx::query(lock).execute(&mut *barrier).await.unwrap();
    let blocker: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut *barrier)
        .await
        .unwrap();
    let scan = async {
        while !sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS (SELECT 1 FROM pg_stat_activity
             WHERE $1 = ANY(pg_blocking_pids(pid)) AND query LIKE $2)",
        )
        .bind(blocker)
        .bind(blocked_query)
        .fetch_one(pool)
        .await
        .unwrap()
        {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        tagged(
            media.path(),
            "01.mp3",
            "Neon Fields",
            "Night Drive",
            "Overpass",
            "1",
        );
        worker.scan().await;
        while !sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS (SELECT 1 FROM source_objects WHERE processing_state = 'ready')",
        )
        .fetch_one(pool)
        .await
        .unwrap()
        {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        barrier.commit().await.unwrap();
    };
    let before: ListenHomeResponse = tokio::time::timeout(Duration::from_secs(30), async {
        tokio::join!(worker.get("/api/v1/listen/home"), scan).0
    })
    .await
    .expect("Listen home and the scan should both complete");
    let after: ListenHomeResponse = worker.get("/api/v1/listen/home").await;
    worker.worker.shutdown().await;
    let counts = |home: &ListenHomeResponse| {
        (
            home.recent_albums.len(),
            home.recent_tracks.len(),
            home.artists.len(),
        )
    };
    assert_eq!(counts(&before), (0, 0, 0));
    assert_eq!(counts(&after), (1, 1, 1));
    assert_eq!(after.artists[0].track_count, 1);
    assert_eq!(
        after.recent_tracks[0].parent_id,
        Some(after.recent_albums[0].id)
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
    // Two episodes of one podcast and one of another: the show page lists a show's own.
    let shows = media.path().join("Podcasts");
    for (show, file, title) in [
        ("Rust Unpacked", "01.mp3", "Ownership Basics"),
        ("Rust Unpacked", "02.mp3", "Borrowing"),
        ("Systems Live", "01.mp3", "Storage Engines"),
    ] {
        std::fs::create_dir_all(shows.join(show)).unwrap();
        write_mp3(
            &shows.join(show).join(file),
            &[
                ("genre", "Podcast"),
                ("artist", show),
                ("album", show),
                ("title", title),
            ],
        );
    }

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

    // Browse: every artist, genres from the tags, and full lists by kind and genre.
    let artists: Vec<ArtistSummaryDto> = h.get("/api/v1/listen/artists").await;
    assert_eq!(artists.len(), 2);
    let genres: Vec<GenreSummaryDto> = h.get("/api/v1/listen/genres").await;
    let genre_names: Vec<_> = genres
        .iter()
        .map(|g| (g.name.as_str(), g.track_count))
        .collect();
    assert_eq!(
        genre_names,
        [("Synthwave", 3), ("Ambient", 1), ("Chill", 1)]
    );
    assert_eq!(genres[0].album_count, 2);
    let albums: Vec<MediaItemSummaryDto> = h.get("/api/v1/listen/items?kind=album").await;
    let album_titles: Vec<_> = albums.iter().map(|a| a.title.as_str()).collect();
    assert_eq!(album_titles, ["Day Drive", "Low Tide", "Night Drive"]);
    let synthwave: Vec<MediaItemSummaryDto> = h
        .get("/api/v1/listen/items?kind=track&genre=synthwave")
        .await;
    let titles: Vec<_> = synthwave.iter().map(|t| t.title.as_str()).collect();
    assert_eq!(titles, ["Overpass", "Sunroof", "Tunnel Lights"]);
    let bad = h
        .http
        .get(format!("{}/api/v1/listen/items?kind=movie", h.base))
        .bearer_auth(&h.token)
        .send()
        .await
        .unwrap();
    assert_eq!(bad.status(), StatusCode::BAD_REQUEST);

    let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
    let episodes = loop {
        let eps: Vec<MediaItemSummaryDto> = h
            .get("/api/v1/podcasts/episodes?show=rust%20unpacked")
            .await;
        if eps.len() == 2 {
            break eps;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "podcast ingest timed out: {eps:?}"
        );
        tokio::time::sleep(Duration::from_millis(250)).await;
    };
    let mut titles: Vec<_> = episodes.iter().map(|e| e.title.as_str()).collect();
    titles.sort_unstable();
    assert_eq!(titles, ["Borrowing", "Ownership Basics"]);
    assert!(episodes
        .iter()
        .all(|e| e.author_or_artist.as_deref() == Some("Rust Unpacked")));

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

async fn scan_tracks(media: &std::path::Path) -> (Harness, Vec<MediaItemSummaryDto>) {
    for (title, artist) in [("Amber", "Drift"), ("Blue", "Sea"), ("Coral", "Reef")] {
        tagged(media, &format!("{title}.mp3"), artist, title, title, "1");
    }
    let worker = Harness::start(media, None).await;
    worker.scan().await;
    let tracks = tokio::time::timeout(Duration::from_secs(60), async {
        loop {
            let tracks: Vec<MediaItemSummaryDto> =
                worker.get("/api/v1/listen/items?kind=track").await;
            if tracks.len() == 3 && tracks.iter().all(|track| track.parent_id.is_some()) {
                break tracks;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .unwrap();
    (worker, tracks)
}

#[tokio::test]
async fn history_and_stats_filter_plays_before_ranking_or_limiting() {
    let media = tempfile::tempdir().unwrap();
    let (worker, tracks) = scan_tracks(media.path()).await;
    let play = async |item_id: Uuid| {
        for position in [0, 60_000] {
            worker
                .put(
                    &format!("/api/v1/progress/{item_id}"),
                    json!({"position_ms":position, "percent_complete":0.5}),
                )
                .await;
        }
    };
    play(tracks[0].id).await;
    let kids = worker
        .post(
            "/api/v1/me/profiles",
            json!({"name":"Kids", "is_kids":true, "max_content_rating":"PG", "allow_unrated":true}),
        )
        .await;
    worker
        .post(
            "/api/v1/me/profiles/select",
            json!({"profile_id":kids["id"]}),
        )
        .await;
    play(tracks[1].id).await;
    play(tracks[2].id).await;
    sqlx::query("UPDATE media_items SET content_rating = 'R' WHERE id = $1")
        .bind(tracks[2].id)
        .execute(worker.worker.state.db.pool())
        .await
        .unwrap();
    let history: Vec<PlayHistoryEntryDto> = worker.get("/api/v1/me/history?limit=1").await;
    let stats: ListeningStatsResponse = worker.get("/api/v1/me/stats/listening?range=all").await;
    let activity: UserActivityResponse = worker.get("/api/v1/me/activity").await;
    let mut previews = Vec::new();
    for (field, operator) in [("play_count", "gte"), ("last_played_days_ago", "lt")] {
        let preview = worker
            .post(
                "/api/v1/playlists/smart/preview",
                json!({
                    "rules":{"rules":[{"field":field, "operator":operator, "value":1}]}
                }),
            )
            .await;
        previews.push(serde_json::from_value::<Vec<MediaItemSummaryDto>>(preview).unwrap());
    }
    worker
        .post(
            "/api/v1/me/profiles/select",
            json!({"profile_id":null, "password":"admin-password"}),
        )
        .await;
    let account: UserActivityResponse = worker.get("/api/v1/me/activity").await;
    let account_preview = worker
        .post(
            "/api/v1/playlists/smart/preview",
            json!({
                "rules":{"rules":[{"field":"play_count", "operator":"gte", "value":1}]}
            }),
        )
        .await;
    worker.worker.shutdown().await;
    assert_eq!((account.stats.plays, account.stats.listen_ms), (3, 180_000));
    assert_eq!(account_preview.as_array().unwrap().len(), 3);
    assert_eq!((stats.tracks_played, stats.minutes_listened), (1, 1));
    assert_eq!(
        (activity.stats.plays, activity.stats.listen_ms),
        (1, 60_000)
    );
    assert_eq!(activity.history.len(), 1);
    assert_eq!(activity.history[0].item.id, tracks[1].id);
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].item.id, tracks[1].id);
    assert_eq!(stats.top_tracks.len(), 1);
    assert_eq!(stats.top_tracks[0].item_id, Some(tracks[1].id));
    assert_eq!(stats.top_artists.len(), 1);
    assert_eq!(
        stats.top_artists[0].label,
        tracks[1].author_or_artist.as_deref().unwrap()
    );
    for preview in previews {
        assert_eq!(preview.len(), 1);
        assert_eq!(preview[0].id, tracks[1].id);
    }
}

#[tokio::test]
async fn playlist_totals_artwork_and_edits_follow_the_active_profile() {
    let media = tempfile::tempdir().unwrap();
    let (worker, tracks) = scan_tracks(media.path()).await;
    let pool = worker.worker.state.db.pool();
    let mut posters = Vec::new();
    for (item, rating) in [
        (tracks[0].id, "G"),
        (tracks[1].id, "R"),
        (tracks[2].parent_id.unwrap(), "R"),
    ] {
        let poster = Uuid::new_v4();
        sqlx::query("INSERT INTO content_artifacts (id, content_fingerprint, artifact_kind, mime_type, cache_path)
                     VALUES ($1, $1::uuid::text, 'poster', 'image/png', 'fixture')")
            .bind(poster).execute(pool).await.unwrap();
        sqlx::query(
            "UPDATE media_items SET poster_artifact_id = $2, content_rating = $3 WHERE id = $1",
        )
        .bind(item)
        .bind(poster)
        .bind(rating)
        .execute(pool)
        .await
        .unwrap();
        posters.push(poster);
    }
    sqlx::query("UPDATE media_items SET content_rating = 'G' WHERE id = $1")
        .bind(tracks[2].id)
        .execute(pool)
        .await
        .unwrap();
    let created: PlaylistDetailResponse = serde_json::from_value(worker.post("/api/v1/playlists", json!({
        "name":"Colors", "kind":"manual", "item_ids":[tracks[0].id, tracks[1].id, tracks[2].id, tracks[0].id]
    })).await).unwrap();
    let route = format!("/api/v1/playlists/{}", created.playlist.id);
    let ids: Vec<_> = created
        .entries
        .iter()
        .map(|entry| entry.entry_id.unwrap())
        .collect();
    let full: ListenHomeResponse = worker.get("/api/v1/listen/home").await;
    assert_eq!(full.recent_playlists[0].cover_artifact_ids, posters);
    let kids = worker
        .post(
            "/api/v1/me/profiles",
            json!({"name":"Kids", "is_kids":true, "max_content_rating":"PG", "allow_unrated":true}),
        )
        .await;
    worker
        .post(
            "/api/v1/me/profiles/select",
            json!({"profile_id":kids["id"]}),
        )
        .await;
    let home: ListenHomeResponse = worker.get("/api/v1/listen/home").await;
    let shelf = &home.recent_playlists[0];
    let playlists: Vec<PlaylistDto> = worker.get("/api/v1/playlists").await;
    let detail: PlaylistDetailResponse = worker.get(&route).await;
    assert_eq!(detail.entries.len(), 3);
    let duration = 2 * tracks[0].duration_ms.unwrap() + tracks[2].duration_ms.unwrap();
    let order = worker
        .http
        .put(format!("{}{route}/order", worker.base))
        .bearer_auth(&worker.token)
        .json(&json!({"entry_ids":[ids[2], ids[3], ids[0]]}))
        .send()
        .await
        .unwrap();
    let stale = worker
        .http
        .put(format!("{}{route}/order", worker.base))
        .bearer_auth(&worker.token)
        .json(&json!({"entry_ids":ids}))
        .send()
        .await
        .unwrap();
    let remove = worker
        .http
        .delete(format!("{}{route}/items/{}", worker.base, ids[1]))
        .bearer_auth(&worker.token)
        .send()
        .await
        .unwrap();
    worker
        .post(
            "/api/v1/me/profiles/select",
            json!({"profile_id":null, "password":"admin-password"}),
        )
        .await;
    let restored: PlaylistDetailResponse = worker.get(&route).await;
    worker.worker.shutdown().await;
    assert_eq!(shelf.cover_artifact_ids, posters[..1]);
    assert_eq!(order.status(), StatusCode::OK);
    assert_eq!(stale.status(), StatusCode::BAD_REQUEST);
    assert_eq!(remove.status(), StatusCode::NOT_FOUND);
    for playlist in [&shelf.playlist, &playlists[0], &detail.playlist] {
        assert_eq!(
            (playlist.item_count, playlist.total_duration_ms),
            (3, duration)
        );
    }
    assert_eq!(
        detail
            .entries
            .iter()
            .map(|entry| entry.position)
            .collect::<Vec<_>>(),
        [0, 1, 2]
    );
    assert_eq!(
        restored
            .entries
            .iter()
            .map(|entry| entry.entry_id.unwrap())
            .collect::<Vec<_>>(),
        [ids[2], ids[1], ids[3], ids[0]]
    );
}
