//! A large synthetic library, written straight into the database: every kind, each playable item
//! with a file, and some listening and watching progress.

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

async fn exec(pool: &PgPool, sql: &str, lib: Uuid, src: Uuid) {
    sqlx::query(sql)
        .bind(lib)
        .bind(src)
        .execute(pool)
        .await
        .unwrap_or_else(|e| panic!("{e}\n{sql}"));
}

/// Seeds every kind into the library, each playable item with one ready file, plus some progress.
pub async fn seed(pool: &PgPool, lib: Uuid, src: Uuid, user: Uuid) {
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
