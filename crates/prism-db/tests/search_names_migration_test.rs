use std::borrow::Cow;

use prism_db::embedded::EmbeddedPostgres;
use sqlx::migrate::Migrator;
use sqlx::{Connection, PgConnection};

static ALL: Migrator = sqlx::migrate!("./migrations");

async fn upgrade(url: &str) {
    let mut db = PgConnection::connect(url).await.unwrap();
    let mut tx = db.begin().await.unwrap();
    sqlx::raw_sql("CREATE SCHEMA search_upgrade; SET LOCAL search_path TO search_upgrade, public;")
        .execute(&mut *tx)
        .await
        .unwrap();
    let through = |version| Migrator {
        migrations: Cow::Owned(
            ALL.iter()
                .filter(|m| m.version <= version)
                .cloned()
                .collect(),
        ),
        ..Migrator::DEFAULT
    };
    through(27).run(&mut *tx).await.unwrap();
    // A populated catalog, and progress as the old 95 % rule left it.
    sqlx::raw_sql(
        "SET LOCAL search_path TO search_upgrade, public;
         INSERT INTO users (id, username, display_name, password_hash)
             VALUES (gen_random_uuid(), 'sam', 'Sam', 'unused');
         INSERT INTO libraries (id, name) VALUES (gen_random_uuid(), 'All');
         INSERT INTO media_items (id, library_id, item_kind, title, sort_title, original_title, duration_ms)
             SELECT gen_random_uuid(), l.id, v.kind, v.title, lower(v.title), v.original, v.ms
             FROM libraries l, (VALUES
                 ('audiobook', 'Long Book', NULL, 72000000), ('audiobook', 'Heard Book', NULL, 72000000),
                 ('audiobook', 'Part Way', NULL, 72000000), ('podcast_episode', 'Short Talk', NULL, 300000),
                 ('movie', 'Credits', 'Générique', 7200000), ('track', 'Halo', NULL, 200000),
                 ('album', 'Halos', NULL, NULL), ('ebook', 'Letters', NULL, NULL)) v(kind, title, original, ms);
         INSERT INTO playback_progress (user_id, item_id, position_ms, percent_complete, completed, play_count)
             SELECT u.id, i.id, v.at, 0.96, v.done, 1
             FROM users u, media_items i JOIN (VALUES
                 ('Long Book', 69120000, TRUE), ('Heard Book', 71950000, TRUE), ('Part Way', 1000, FALSE),
                 ('Short Talk', 288000, TRUE), ('Credits', 6700000, TRUE), ('Halo', 190000, TRUE)) v(title, at, done)
                 ON v.title = i.title;
         INSERT INTO music_track_details (item_id, artist_name, album_artist)
             SELECT id, 'Beyoncé', NULL FROM media_items WHERE item_kind = 'track';
         INSERT INTO music_album_details (item_id, artist_name)
             SELECT id, 'BEYONCÉ' FROM media_items WHERE item_kind = 'album';
         INSERT INTO audiobook_details (item_id, author, narrator)
             SELECT id, 'Łucja Ørsted', NULL FROM media_items WHERE item_kind = 'audiobook';
         INSERT INTO ebook_details (item_id, format, author)
             SELECT id, 'epub', 'O’Hara' FROM media_items WHERE item_kind = 'ebook';
         INSERT INTO podcast_episode_details (item_id, show_name)
             SELECT id, '日曜の夜' FROM media_items WHERE item_kind = 'podcast_episode';",
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    through(28).run(&mut *tx).await.unwrap();
    sqlx::query("SET LOCAL search_path TO search_upgrade, public")
        .execute(&mut *tx)
        .await
        .unwrap();

    let finished: Vec<String> = sqlx::query_scalar(
        "SELECT i.title FROM playback_progress p JOIN media_items i ON i.id = p.item_id
         WHERE p.completed ORDER BY i.title",
    )
    .fetch_all(&mut *tx)
    .await
    .unwrap();
    // Only the book with 48 minutes left is unfinished again; nothing else was touched.
    assert_eq!(finished, ["Credits", "Halo", "Heard Book", "Short Talk"]);
    let kept: (i64, i32) = sqlx::query_as(
        "SELECT p.position_ms, p.play_count FROM playback_progress p JOIN media_items i ON i.id = p.item_id
         WHERE i.title = 'Long Book'",
    )
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    assert_eq!(kept, (69_120_000, 1));

    let found: Vec<bool> = sqlx::query_scalar(
        "SELECT unnest(ARRAY[
             (SELECT bool_and(prism_search_key(artist_name) = 'beyonce') FROM music_track_details),
             (SELECT bool_and(prism_search_key(artist_name) = 'beyonce') FROM music_album_details),
             (SELECT bool_and(prism_search_key(author) = 'lucja orsted') FROM audiobook_details),
             (SELECT bool_and(prism_search_key(author) = 'o''hara') FROM ebook_details),
             (SELECT bool_and(prism_search_key(show_name) LIKE '%の夜%') FROM podcast_episode_details),
             (SELECT prism_search_key(original_title) = 'generique' FROM media_items WHERE title = 'Credits'),
             prism_search_key(NULL) IS NULL, prism_search_key('') = ''])",
    )
    .fetch_all(&mut *tx)
    .await
    .unwrap();
    assert_eq!(found, [true; 8]);
    // Each name can be looked up by index rather than by reading the table.
    sqlx::raw_sql("SET LOCAL enable_seqscan = off")
        .execute(&mut *tx)
        .await
        .unwrap();
    for (table, column) in [
        ("media_items", "title"),
        ("media_items", "original_title"),
        ("music_album_details", "artist_name"),
        ("music_track_details", "artist_name"),
        ("music_track_details", "album_artist"),
        ("audiobook_details", "author"),
        ("audiobook_details", "narrator"),
        ("ebook_details", "author"),
        ("podcast_episode_details", "show_name"),
    ] {
        let plan: Vec<String> = sqlx::query_scalar(&format!(
            "EXPLAIN SELECT 1 FROM {table} WHERE prism_search_key({column}) LIKE '%name%'"
        ))
        .fetch_all(&mut *tx)
        .await
        .unwrap();
        assert!(
            plan.iter().any(|line| line.contains("Bitmap Index Scan")),
            "{table}.{column}: {plan:?}"
        );
    }
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn a_populated_catalog_gets_name_search_and_its_unfinished_books_back() {
    let temp = tempfile::tempdir().unwrap();
    let (_postgres, url) = EmbeddedPostgres::start(temp.path()).await.unwrap();
    upgrade(&url).await;
    if let Ok(external) = std::env::var("PRISM_TEST_EXTERNAL_PG_URL") {
        upgrade(&external).await;
    }
}
