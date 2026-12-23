//! Summary cards carry the Listen and Read fields (artist, album, author, narrator, show, format)
//! and the caller's progress, filled for a whole list at once. This pins each kind's fields on
//! the endpoints that list them: Listen and Read home, search, an item's children and a playlist.

mod common;

use common::Harness;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

struct Seeded {
    album: Uuid,
    track: Uuid,
    audiobook: Uuid,
    podcast: Uuid,
    ebook: Uuid,
    series: Uuid,
    season: Uuid,
    episode: Uuid,
}

async fn exec(pool: &PgPool, sql: &str, binds: &[Uuid]) {
    let mut q = sqlx::query(sql);
    for b in binds {
        q = q.bind(*b);
    }
    q.execute(pool)
        .await
        .unwrap_or_else(|e| panic!("{e}\n{sql}"));
}

async fn item(
    pool: &PgPool,
    lib: Uuid,
    parent: Option<Uuid>,
    kind: &str,
    tab: &str,
    title: &str,
) -> Uuid {
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO media_items (id, library_id, parent_id, item_kind, client_tab, identification_state, title, sort_title, duration_ms)
         VALUES ($1, $2, $3, $4, $5, 'identified', $6, $6, 60000)",
    )
    .bind(id)
    .bind(lib)
    .bind(parent)
    .bind(kind)
    .bind(tab)
    .bind(title)
    .execute(pool)
    .await
    .unwrap();
    id
}

async fn seed(pool: &PgPool, lib: Uuid, src: Uuid, user: Uuid) -> Seeded {
    let album = item(pool, lib, None, "album", "listen", "Zephyr Album").await;
    exec(
        pool,
        "INSERT INTO music_album_details (item_id, artist_name) VALUES ($1, 'Album Artist')",
        &[album],
    )
    .await;
    let track = item(pool, lib, Some(album), "track", "listen", "Zephyr Track").await;
    // No track artist: the album artist stands in.
    exec(pool, "INSERT INTO music_track_details (item_id, album_artist, album_name, track_number, disc_number) VALUES ($1, 'Album Artist', 'Zephyr Album', 3, 2)", &[track]).await;
    let audiobook = item(pool, lib, None, "audiobook", "listen", "Zephyr Audiobook").await;
    exec(pool, "INSERT INTO audiobook_details (item_id, author, narrator) VALUES ($1, 'Book Author', 'Book Narrator')", &[audiobook]).await;
    let podcast = item(
        pool,
        lib,
        None,
        "podcast_episode",
        "listen",
        "Zephyr Podcast",
    )
    .await;
    exec(pool, "INSERT INTO podcast_episode_details (item_id, show_name, season_number, episode_number, is_video) VALUES ($1, 'The Show', 1, 5, false)", &[podcast]).await;
    let ebook = item(pool, lib, None, "ebook", "read", "Zephyr Ebook").await;
    exec(pool, "INSERT INTO ebook_details (item_id, format, author, series_name, has_drm) VALUES ($1, 'pdf', 'Ebook Author', 'The Series', true)", &[ebook]).await;
    let series = item(pool, lib, None, "series", "watch", "Zephyr Series").await;
    exec(
        pool,
        "INSERT INTO series_details (item_id) VALUES ($1)",
        &[series],
    )
    .await;
    let season = item(pool, lib, Some(series), "season", "watch", "Season 2").await;
    exec(
        pool,
        "INSERT INTO season_details (item_id, season_number) VALUES ($1, 2)",
        &[season],
    )
    .await;
    let episode = item(
        pool,
        lib,
        Some(season),
        "episode",
        "watch",
        "Zephyr Episode",
    )
    .await;
    exec(
        pool,
        "INSERT INTO episode_details (item_id, season_number, episode_number) VALUES ($1, 2, 7)",
        &[episode],
    )
    .await;
    for id in [track, audiobook, podcast, ebook, episode] {
        let obj = Uuid::new_v4();
        exec(pool,
            "INSERT INTO source_objects (id, source_id, relative_path, storage_key, filename, size_bytes, processing_state)
             VALUES ($1, $2, 'seed/' || $1::text, 'seed/' || $1::text, $1::text, 1000, 'ready')",
            &[obj, src]).await;
        exec(pool,
            "INSERT INTO media_files (id, item_id, source_object_id, role, container) VALUES (gen_random_uuid(), $1, $2, 'primary', 'mp4')",
            &[id, obj]).await;
    }
    for (id, pct) in [(track, 0.25), (ebook, 0.4)] {
        sqlx::query(
            "INSERT INTO playback_progress (user_id, item_id, position_ms, percent_complete, completed, last_played_at)
             VALUES ($1, $2, 15000, $3, false, NOW())",
        )
        .bind(user)
        .bind(id)
        .bind(pct)
        .execute(pool)
        .await
        .unwrap();
    }
    Seeded {
        album,
        track,
        audiobook,
        podcast,
        ebook,
        series,
        season,
        episode,
    }
}

fn find(list: &Value, id: Uuid) -> &Value {
    list.as_array()
        .unwrap()
        .iter()
        .find(|v| v["id"] == id.to_string())
        .unwrap_or_else(|| panic!("{id} missing from {list}"))
}

fn check(v: &Value, s: &Seeded) {
    let id = Uuid::parse_str(v["id"].as_str().unwrap()).unwrap();
    let f = |k: &str| v[k].clone();
    if id == s.album {
        assert_eq!(f("author_or_artist"), "Album Artist");
    } else if id == s.track {
        assert_eq!(f("author_or_artist"), "Album Artist", "{v}");
        assert_eq!(f("subtitle"), "Zephyr Album");
        assert_eq!(
            (f("season_number"), f("episode_number")),
            (json!(2), json!(3))
        );
        assert_eq!(f("progress")["percent_complete"], 0.25);
    } else if id == s.audiobook {
        assert_eq!(f("author_or_artist"), "Book Author");
        assert_eq!(f("subtitle"), "Book Narrator");
        assert!(f("progress").is_null());
    } else if id == s.podcast {
        assert_eq!(f("author_or_artist"), "The Show");
        assert_eq!(f("is_video_podcast"), false);
        assert_eq!(
            (f("season_number"), f("episode_number")),
            (json!(1), json!(5))
        );
    } else if id == s.ebook {
        assert_eq!(f("author_or_artist"), "Ebook Author");
        assert_eq!(f("subtitle"), "The Series");
        assert_eq!(f("ebook_format"), "pdf");
        assert_eq!(f("has_drm"), true);
        assert_eq!(f("progress")["percent_complete"], 0.4);
    } else if id == s.episode {
        assert_eq!(
            (f("season_number"), f("episode_number")),
            (json!(2), json!(7))
        );
        assert!(f("author_or_artist").is_null());
    } else if id == s.season {
        assert_eq!(f("season_number"), 2);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn summaries_carry_each_kinds_fields_in_every_list() {
    let media = tempfile::tempdir().unwrap();
    let h = Harness::start(media.path(), None).await;
    let pool = h.worker.state.db.pool().clone();
    let me: Value = h.get("/api/v1/auth/me").await;
    let user = Uuid::parse_str(me["id"].as_str().unwrap()).unwrap();
    let s = seed(&pool, h.library.id, h.source.id, user).await;

    let listen: Value = h.get("/api/v1/listen/home").await;
    check(find(&listen["continue_listening"], s.track), &s);
    check(find(&listen["recent_albums"], s.album), &s);
    check(find(&listen["recent_tracks"], s.track), &s);
    check(find(&listen["recent_audiobooks"], s.audiobook), &s);
    check(find(&listen["recent_audio_podcasts"], s.podcast), &s);
    // The shelves keep their own order and lengths after the shared lookup.
    assert_eq!(listen["recent_albums"].as_array().unwrap().len(), 1);
    assert_eq!(listen["recent_tracks"].as_array().unwrap().len(), 1);

    let read: Value = h.get("/api/v1/read/home").await;
    check(find(&read["all_books"], s.ebook), &s);
    check(find(&read["currently_reading"], s.ebook), &s);
    check(find(&read["recent_pdfs"], s.ebook), &s);
    assert!(read["recent_epubs"].as_array().unwrap().is_empty());

    // Search results now carry the same fields as the shelves.
    let found: Value = h.get("/api/v1/search?q=zephyr").await;
    for id in [
        s.album,
        s.track,
        s.audiobook,
        s.podcast,
        s.ebook,
        s.series,
        s.episode,
    ] {
        check(find(&found, id), &s);
    }

    let album_children: Value = h.get(&format!("/api/v1/items/{}/children", s.album)).await;
    check(find(&album_children, s.track), &s);
    let seasons: Value = h.get(&format!("/api/v1/items/{}/children", s.series)).await;
    check(find(&seasons, s.season), &s);
    let episodes: Value = h.get(&format!("/api/v1/items/{}/children", s.season)).await;
    check(find(&episodes, s.episode), &s);

    // A playlist keeps its entry order, and entries come back enriched.
    let pl: Value = h
        .post(
            "/api/v1/playlists",
            json!({"name": "Mix", "kind": "manual", "item_ids": [s.podcast, s.track, s.audiobook]}),
        )
        .await;
    let pl_id = pl["playlist"]["id"].as_str().unwrap().to_string();
    let detail: Value = h.get(&format!("/api/v1/playlists/{pl_id}")).await;
    let entries = detail["entries"].as_array().unwrap();
    let order: Vec<&str> = entries
        .iter()
        .map(|e| e["item"]["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        order,
        [
            s.podcast.to_string(),
            s.track.to_string(),
            s.audiobook.to_string()
        ]
    );
    for e in entries {
        check(&e["item"], &s);
    }
    h.worker.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn home_shelves_preserve_progress_episode_numbers_and_profile_limits() {
    let media = tempfile::tempdir().unwrap();
    let h = Harness::start(media.path(), None).await;
    let pool = h.worker.state.db.pool().clone();
    let me: Value = h.get("/api/v1/auth/me").await;
    let user = Uuid::parse_str(me["id"].as_str().unwrap()).unwrap();
    let s = seed(&pool, h.library.id, h.source.id, user).await;
    let movie = item(&pool, h.library.id, None, "movie", "watch", "Family").await;
    let video = item(
        &pool,
        h.library.id,
        None,
        "podcast_episode",
        "watch",
        "News",
    )
    .await;
    exec(
        &pool,
        "UPDATE media_items SET content_rating = CASE WHEN id = $1 THEN 'PG' ELSE 'R' END",
        &[movie],
    )
    .await;
    exec(&pool,
        "INSERT INTO playback_progress (user_id, item_id, position_ms, percent_complete, completed, last_played_at)
         VALUES ($1, $2, 12000, 0.2, false, NOW()), ($1, $3, 30000, 0.5, false, NOW())",
        &[user, movie, s.episode]).await;

    let watch: Value = h.get("/api/v1/watch/home").await;
    let resume = &watch["continue_watching"];
    check(find(resume, s.episode), &s);
    assert_eq!(find(resume, s.episode)["progress"]["position_ms"], 30000);
    for shelf in [resume, &watch["recent_movies"]] {
        assert_eq!(find(shelf, movie)["progress"]["position_ms"], 12000);
    }
    find(&watch["recent_video_podcasts"], video);
    let library = format!("/api/v1/libraries/{}/items", h.library.id);
    let items: Value = h.get(&library).await;
    check(find(&items, s.episode), &s);
    check(find(&items, s.track), &s);

    let kid = h
        .post(
            "/api/v1/me/profiles",
            json!({
                "name":"Child", "is_kids":true, "max_content_rating":"PG", "allow_unrated":false
            }),
        )
        .await;
    let selected = h
        .post(
            "/api/v1/me/profiles/select",
            json!({"profile_id":kid["id"]}),
        )
        .await;
    assert_eq!(selected["active_profile_id"], kid["id"]);
    let watch: Value = h.get("/api/v1/watch/home").await;
    assert!(find(&watch["recent_movies"], movie)["progress"].is_null());
    for key in [
        "continue_watching",
        "recent_series",
        "recent_video_podcasts",
    ] {
        assert_eq!(watch[key], json!([]), "{key}");
    }
    let listen: Value = h.get("/api/v1/listen/home").await;
    for key in [
        "recent_albums",
        "recent_tracks",
        "recent_audiobooks",
        "recent_audio_podcasts",
    ] {
        assert_eq!(listen[key], json!([]), "{key}");
    }
    let read: Value = h.get("/api/v1/read/home").await;
    assert_eq!(read["all_books"], json!([]));
    for path in [
        format!("{library}?kind=ebook"),
        "/api/v1/listen/items?kind=album".into(),
    ] {
        assert_eq!(h.get::<Value>(&path).await, json!([]), "{path}");
    }
    h.worker.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn listen_resume_limits_apply_to_each_kind_after_visibility_and_progress_filters() {
    let media = tempfile::tempdir().unwrap();
    let h = Harness::start(media.path(), None).await;
    let pool = h.worker.state.db.pool();
    let me: Value = h.get("/api/v1/auth/me").await;
    let user = Uuid::parse_str(me["id"].as_str().unwrap()).unwrap();
    let s = seed(pool, h.library.id, h.source.id, user).await;
    let kid = h
        .post(
            "/api/v1/me/profiles",
            json!({"name":"Child", "is_kids":true, "max_content_rating":"PG", "allow_unrated":true}),
        )
        .await;
    let profile = Uuid::parse_str(kid["id"].as_str().unwrap()).unwrap();
    exec(
        pool,
        "INSERT INTO playback_progress (user_id, profile_id, item_id, position_ms)
         VALUES ($1, $2, $3, 13000)",
        &[user, profile, s.audiobook],
    )
    .await;
    // Twenty-one unfinished episodes, followed by a completed, a reset and a restricted one.
    exec(
        pool,
        "WITH episodes AS (
            INSERT INTO media_items (id, library_id, item_kind, client_tab, title, sort_title, content_rating)
            SELECT gen_random_uuid(), $1, 'podcast_episode', 'listen', n::text, n::text,
                   CASE WHEN n = 24 THEN 'R' ELSE 'PG' END
            FROM generate_series(1, 24) n RETURNING id, title::int AS n
         )
         INSERT INTO playback_progress (user_id, profile_id, item_id, position_ms, completed, last_played_at)
         SELECT $2, $3, id, CASE WHEN n = 23 THEN 0 ELSE 1000 END, n = 22,
                NOW() + make_interval(secs => n) FROM episodes",
        &[h.library.id, user, profile],
    )
    .await;
    let home = format!("/api/v1/listen/home?library_id={}", h.library.id);
    let parent: Value = h.get(&home).await;
    assert_eq!(parent["continue_listening"].as_array().unwrap().len(), 1);
    check(find(&parent["continue_listening"], s.track), &s);
    h.post("/api/v1/me/profiles/select", json!({"profile_id": profile}))
        .await;
    let child: Value = h.get(&home).await;
    let rows = child["continue_listening"].as_array().unwrap();
    assert_eq!(rows.len(), 21);
    for (row, number) in rows.iter().zip((2..=21).rev()) {
        assert_eq!(row["title"], number.to_string());
    }
    assert_eq!(rows[20]["id"], s.audiobook.to_string());
    assert_eq!(rows[20]["progress"]["position_ms"], 13000);
    h.worker.shutdown().await;
}
