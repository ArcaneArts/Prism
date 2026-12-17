//! Migration 0013 (per-profile state) on a database that already has data: every progress, rating
//! and preference row survives and belongs to the account's main profile, which is where it was
//! visible before. A kids profile starts with none of it.

use std::borrow::Cow;

use prism_db::embedded::EmbeddedPostgres;
use prism_db::repos::profiles::ProfileScope;
use prism_db::repos::{catalog, playlists, users};
use prism_db::PrismDb;
use sqlx::migrate::Migrator;
use sqlx::postgres::PgPoolOptions;
use uuid::Uuid;

static ALL: Migrator = sqlx::migrate!("./migrations");

#[tokio::test]
async fn migrating_keeps_every_row_on_the_main_profile() {
    let tmp = tempfile::tempdir().unwrap();
    let (pg, url) = EmbeddedPostgres::start(tmp.path()).await.unwrap();

    // The schema as it was before Phase 6.
    let before = Migrator {
        migrations: Cow::Owned(
            ALL.migrations
                .iter()
                .filter(|m| m.version <= 12)
                .cloned()
                .collect(),
        ),
        ignore_missing: false,
        locking: true,
        no_tx: false,
    };
    let pool = PgPoolOptions::new().connect(&url).await.unwrap();
    before.run(&pool).await.unwrap();

    let user = Uuid::new_v4();
    let kids = Uuid::new_v4();
    let library = Uuid::new_v4();
    let items: Vec<Uuid> = (0..3).map(|_| Uuid::new_v4()).collect();
    sqlx::query("INSERT INTO users (id, username, display_name, password_hash) VALUES ($1, 'ana', 'Ana', 'x')")
        .bind(user)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO user_profiles (id, user_id, name, is_kids) VALUES ($1, $2, 'Kids', TRUE)")
        .bind(kids)
        .bind(user)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO libraries (id, name) VALUES ($1, 'Films')")
        .bind(library)
        .execute(&pool)
        .await
        .unwrap();
    for (n, item) in items.iter().enumerate() {
        sqlx::query(
            "INSERT INTO media_items (id, library_id, item_kind, title, sort_title) VALUES ($1, $2, 'movie', $3, $3)",
        )
        .bind(item)
        .bind(library)
        .bind(format!("Film {n}"))
        .execute(&pool)
        .await
        .unwrap();
    }
    for (n, item) in items.iter().take(2).enumerate() {
        sqlx::query(
            "INSERT INTO playback_progress (user_id, item_id, position_ms, percent_complete, play_count, completed, updated_at)
             VALUES ($1, $2, $3, 0.5, 2, $4, '2026-03-04T05:06:07Z')",
        )
        .bind(user)
        .bind(item)
        .bind(1000 * (n as i64 + 1))
        .bind(n == 1)
        .execute(&pool)
        .await
        .unwrap();
    }
    sqlx::query("INSERT INTO user_item_ratings (user_id, item_id, rating, favorite) VALUES ($1, $2, 4, TRUE)")
        .bind(user)
        .bind(items[0])
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO user_item_prefs (user_id, item_id, playback_rate, skip_silence) VALUES ($1, $2, 1.5, TRUE)")
        .bind(user)
        .bind(items[2])
        .execute(&pool)
        .await
        .unwrap();
    pool.close().await;

    // Opening it the normal way applies 0013 and everything after.
    let db = PrismDb::connect(tmp.path(), Some(&url)).await.unwrap();
    let pool = db.pool();
    let main = ProfileScope::main(user);
    let kid = ProfileScope::new(user, Some(kids));

    let progress = catalog::list_progress_for_items(pool, main, &items).await.unwrap();
    assert_eq!(progress.len(), 2, "both progress rows survive");
    for row in &progress {
        assert_eq!(row.play_count, 2);
        assert_eq!(
            row.client_updated_at.to_rfc3339(),
            "2026-03-04T05:06:07+00:00",
            "existing rows count as written when they were last updated"
        );
    }
    let first = progress.iter().find(|p| p.item_id == items[0]).unwrap();
    assert_eq!((first.position_ms, first.completed), (1000, false));
    let second = progress.iter().find(|p| p.item_id == items[1]).unwrap();
    assert_eq!((second.position_ms, second.completed), (2000, true));
    assert_eq!(
        playlists::get_item_rating(pool, main, items[0]).await.unwrap(),
        Some((Some(4), true))
    );
    let prefs = users::get_user_item_prefs(pool, main, items[2]).await.unwrap();
    assert_eq!((prefs.playback_rate, prefs.skip_silence), (Some(1.5), true));

    // The kids profile starts clean.
    assert!(catalog::list_progress_for_items(pool, kid, &items).await.unwrap().is_empty());
    assert_eq!(playlists::get_item_rating(pool, kid, items[0]).await.unwrap(), None);
    let kid_prefs = users::get_user_item_prefs(pool, kid, items[2]).await.unwrap();
    assert_eq!((kid_prefs.playback_rate, kid_prefs.skip_silence), (None, false));

    let (rows,): (i64,) = sqlx::query_as(
        "SELECT (SELECT COUNT(*) FROM playback_progress WHERE profile_id IS NULL)
              + (SELECT COUNT(*) FROM user_item_ratings WHERE profile_id IS NULL)
              + (SELECT COUNT(*) FROM user_item_prefs WHERE profile_id IS NULL)",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(rows, 4, "no row lost or moved off the main profile");

    db.shutdown().await;
    drop(pg);
}
