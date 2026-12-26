//! Timing probe for the worker's hot read paths over a large synthetic library. Ignored by default;
//! run it on demand to get before/after numbers for a performance change:
//!
//! ```sh
//! cargo test -p prism-worker-lib --release --test perf_probe_test -- --ignored --nocapture
//! ```
//!
//! It seeds the catalog straight into the embedded PostgreSQL (thousands of movies, episodes,
//! tracks, audiobooks and books, each with a file, and some listening and watching progress), then
//! calls each endpoint `RUNS` times after a warm-up and prints p50 / p95 / max. It asserts nothing
//! about speed; it only fails if an endpoint fails.

mod common;

use std::time::{Duration, Instant};

use common::Harness;
use serde_json::Value;
use sqlx::PgPool;
use uuid::Uuid;

const MOVIES: i32 = 4000;
const SERIES: i32 = 200;
const SEASONS: i32 = 3;
const EPISODES: i32 = 10;
const ALBUMS: i32 = 600;
const TRACKS: i32 = 12;
const AUDIOBOOKS: i32 = 300;
const EBOOKS: i32 = 1500;
const PODCAST_EPISODES: i32 = 800;
const RUNS: usize = 25;

async fn exec(pool: &PgPool, sql: &str, lib: Uuid, src: Uuid) {
    sqlx::query(sql)
        .bind(lib)
        .bind(src)
        .execute(pool)
        .await
        .unwrap_or_else(|e| panic!("{e}\n{sql}"));
}

/// Seeds every kind into the library, each playable item with one ready file, plus some progress.
async fn seed(pool: &PgPool, lib: Uuid, src: Uuid, user: Uuid) {
    let item = |kind: &str, tab: &str, count: i32, title: &str| {
        format!(
            "INSERT INTO media_items (id, library_id, item_kind, client_tab, identification_state, title, sort_title, year, duration_ms, content_rating, added_at)
             SELECT gen_random_uuid(), $1, '{kind}', '{tab}', 'identified', '{title} ' || g, lower('{title} ' || g), 1950 + g % 75, 3600000, 'PG', NOW() - make_interval(mins => g)
             FROM generate_series(1, {count}) g WHERE $2::uuid IS NOT NULL"
        )
    };
    exec(pool, &item("movie", "watch", MOVIES, "Starlight"), lib, src).await;
    exec(pool, "INSERT INTO movie_details (item_id, runtime_ms) SELECT id, 6000000 FROM media_items WHERE library_id = $1 AND item_kind = 'movie' AND $2::uuid IS NOT NULL", lib, src).await;
    exec(pool, &item("series", "watch", SERIES, "Harbor"), lib, src).await;
    exec(pool, "INSERT INTO series_details (item_id) SELECT id FROM media_items WHERE library_id = $1 AND item_kind = 'series' AND $2::uuid IS NOT NULL", lib, src).await;
    exec(pool, &format!(
        "INSERT INTO media_items (id, library_id, parent_id, item_kind, client_tab, identification_state, title, sort_title)
         SELECT gen_random_uuid(), $1, s.id, 'season', 'watch', 'identified', 'Season ' || n, 'season ' || n
         FROM media_items s, generate_series(1, {SEASONS}) n WHERE s.library_id = $1 AND s.item_kind = 'series' AND $2::uuid IS NOT NULL"), lib, src).await;
    exec(pool, "INSERT INTO season_details (item_id, season_number) SELECT id, substring(title from 8)::int FROM media_items WHERE library_id = $1 AND item_kind = 'season' AND $2::uuid IS NOT NULL", lib, src).await;
    exec(pool, &format!(
        "INSERT INTO media_items (id, library_id, parent_id, item_kind, client_tab, identification_state, title, sort_title, duration_ms, content_rating)
         SELECT gen_random_uuid(), $1, s.id, 'episode', 'watch', 'identified', 'Episode ' || n, 'episode ' || n, 2400000, 'PG'
         FROM media_items s, generate_series(1, {EPISODES}) n WHERE s.library_id = $1 AND s.item_kind = 'season' AND $2::uuid IS NOT NULL"), lib, src).await;
    exec(pool,
        "INSERT INTO episode_details (item_id, season_number, episode_number)
         SELECT e.id, sd.season_number, substring(e.title from 9)::int FROM media_items e JOIN season_details sd ON sd.item_id = e.parent_id
         WHERE e.library_id = $1 AND e.item_kind = 'episode' AND $2::uuid IS NOT NULL", lib, src).await;
    exec(pool, &item("album", "listen", ALBUMS, "Apogee"), lib, src).await;
    exec(pool, "INSERT INTO music_album_details (item_id, artist_name) SELECT id, 'Artist ' || (abs(hashtext(title)) % 150) FROM media_items WHERE library_id = $1 AND item_kind = 'album' AND $2::uuid IS NOT NULL", lib, src).await;
    exec(pool, &format!(
        "INSERT INTO media_items (id, library_id, parent_id, item_kind, client_tab, identification_state, title, sort_title, duration_ms, content_rating)
         SELECT gen_random_uuid(), $1, a.id, 'track', 'listen', 'identified', 'Track ' || n, 'track ' || n, 200000, 'PG'
         FROM media_items a, generate_series(1, {TRACKS}) n WHERE a.library_id = $1 AND a.item_kind = 'album' AND $2::uuid IS NOT NULL"), lib, src).await;
    exec(pool,
        "INSERT INTO music_track_details (item_id, artist_name, track_number, disc_number)
         SELECT t.id, ad.artist_name, substring(t.title from 7)::int, 1 FROM media_items t JOIN music_album_details ad ON ad.item_id = t.parent_id
         WHERE t.library_id = $1 AND t.item_kind = 'track' AND $2::uuid IS NOT NULL", lib, src).await;
    exec(
        pool,
        &item("audiobook", "listen", AUDIOBOOKS, "Long Road"),
        lib,
        src,
    )
    .await;
    exec(pool, "INSERT INTO audiobook_details (item_id) SELECT id FROM media_items WHERE library_id = $1 AND item_kind = 'audiobook' AND $2::uuid IS NOT NULL", lib, src).await;
    exec(
        pool,
        &item("podcast_episode", "listen", PODCAST_EPISODES, "Daily"),
        lib,
        src,
    )
    .await;
    exec(pool,
        "INSERT INTO podcast_episode_details (item_id, show_name) SELECT id, 'Show ' || (abs(hashtext(title)) % 20) FROM media_items WHERE library_id = $1 AND item_kind = 'podcast_episode' AND $2::uuid IS NOT NULL", lib, src).await;
    exec(pool, &item("ebook", "read", EBOOKS, "Tome"), lib, src).await;
    exec(pool, "INSERT INTO ebook_details (item_id, format) SELECT id, 'epub' FROM media_items WHERE library_id = $1 AND item_kind = 'ebook' AND $2::uuid IS NOT NULL", lib, src).await;
    // One ready file per playable item.
    exec(pool,
        "WITH playable AS (
             SELECT id, gen_random_uuid() AS obj FROM media_items
             WHERE library_id = $1 AND item_kind IN ('movie', 'episode', 'track', 'audiobook', 'podcast_episode', 'ebook')
         ), objs AS (
             INSERT INTO source_objects (id, source_id, relative_path, storage_key, filename, size_bytes, processing_state)
             SELECT obj, $2, 'seed/' || obj, 'seed/' || obj, obj::text, 1000000, 'ready' FROM playable RETURNING id
         )
         INSERT INTO media_files (id, item_id, source_object_id, role, container)
         SELECT gen_random_uuid(), p.id, p.obj, 'primary', 'mp4' FROM playable p", lib, src).await;
    // Progress on a few hundred things, so continue-watching and recent shelves have work to do.
    sqlx::query(
        "INSERT INTO playback_progress (user_id, item_id, position_ms, percent_complete, completed, last_played_at)
         SELECT $1, id, 60000, 0.3, (row_number() OVER ()) % 3 = 0, NOW() - make_interval(mins => (row_number() OVER ())::int)
         FROM (SELECT id FROM media_items WHERE item_kind IN ('movie', 'episode', 'track', 'audiobook', 'podcast_episode') ORDER BY random() LIMIT 600) x",
    )
    .bind(user)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query("ANALYZE").execute(pool).await.unwrap();
}

fn pct(sorted: &[Duration], p: f64) -> f64 {
    let i = ((sorted.len() as f64 - 1.0) * p).round() as usize;
    sorted[i].as_secs_f64() * 1000.0
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "timing probe; run with --ignored --nocapture"]
async fn perf_probe_hot_paths() {
    let media = tempfile::tempdir().unwrap();
    let h = Harness::start(media.path(), None).await;
    let pool = h.worker.state.db.pool().clone();
    let me: Value = h.get("/api/v1/auth/me").await;
    let user = Uuid::parse_str(me["id"].as_str().unwrap()).unwrap();
    let started = Instant::now();
    seed(&pool, h.library.id, h.source.id, user).await;
    let items: i64 = sqlx::query_scalar("SELECT count(*) FROM media_items")
        .fetch_one(&pool)
        .await
        .unwrap();
    println!(
        "seeded {items} items in {:.1}s",
        started.elapsed().as_secs_f64()
    );

    let paths = [
        "/api/v1/watch/home",
        "/api/v1/watch/movies",
        "/api/v1/watch/movies?sort=added&unwatched=true",
        "/api/v1/listen/home",
        "/api/v1/listen/artists",
        "/api/v1/listen/items?kind=album",
        "/api/v1/listen/items?kind=track",
        "/api/v1/read/home",
        "/api/v1/search?q=starlight",
        "/api/v1/search?q=ep",
        "/api/v1/search?q=artist%207",
        "/api/v1/search?q=harbor",
        "/api/v1/car/browse?node=root",
        "/api/v1/car/browse?node=recent",
        "/api/v1/car/browse?node=albums",
    ];
    println!(
        "{:<48} {:>9} {:>9} {:>9} {:>9}",
        "endpoint", "p50 ms", "p95 ms", "max ms", "KiB"
    );
    for path in paths {
        let url = format!("{}{path}", h.base);
        let mut size = 0usize;
        for _ in 0..3 {
            let resp = h.http.get(&url).bearer_auth(&h.token).send().await.unwrap();
            assert!(resp.status().is_success(), "{path}: {}", resp.status());
            size = resp.bytes().await.unwrap().len();
        }
        let mut times = Vec::with_capacity(RUNS);
        for _ in 0..RUNS {
            let t = Instant::now();
            let resp = h.http.get(&url).bearer_auth(&h.token).send().await.unwrap();
            assert!(resp.status().is_success(), "{path}: {}", resp.status());
            resp.bytes().await.unwrap();
            times.push(t.elapsed());
        }
        times.sort();
        println!(
            "{path:<48} {:>9.1} {:>9.1} {:>9.1} {:>9.1}",
            pct(&times, 0.5),
            pct(&times, 0.95),
            pct(&times, 1.0),
            size as f64 / 1024.0
        );
    }
    h.worker.shutdown().await;
}
