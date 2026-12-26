//! Every title of a large library can be reached: each full list is walked a page at a time and
//! holds every title the profile may see once, and none it may not.

mod common;

use std::collections::BTreeSet;

use common::{catalog::seed, Harness};
use serde_json::{json, Value};
use sqlx::PgPool;
use uuid::Uuid;

/// Each full list, how its rows are told apart, and the items it should hold (`mi`, before limits).
const LISTS: [(&str, &str, &str); 9] = [
    (
        "/api/v1/watch/items?kind=series",
        "id",
        "mi.item_kind = 'series'",
    ),
    (
        "/api/v1/watch/items?kind=podcast_episode",
        "id",
        "mi.item_kind = 'podcast_episode' AND mi.client_tab = 'watch'",
    ),
    (
        "/api/v1/listen/items?kind=album",
        "id",
        "mi.item_kind = 'album'",
    ),
    (
        "/api/v1/listen/items?kind=track",
        "id",
        "mi.item_kind = 'track'",
    ),
    (
        "/api/v1/listen/items?kind=audiobook",
        "id",
        "mi.item_kind = 'audiobook'",
    ),
    (
        "/api/v1/listen/items?kind=podcast_episode",
        "id",
        "mi.item_kind = 'podcast_episode' AND mi.client_tab = 'listen'",
    ),
    ("/api/v1/read/items?", "id", "mi.item_kind = 'ebook'"),
    (
        "/api/v1/read/items?format=comic",
        "id",
        "mi.item_kind = 'ebook' AND mi.id IN (SELECT item_id FROM ebook_details WHERE format IN ('cbz', 'cbr', 'cb7'))",
    ),
    (
        "/api/v1/podcasts/episodes?show=Long%20Runner",
        "id",
        "mi.id IN (SELECT item_id FROM podcast_episode_details WHERE show_name = 'Long Runner')",
    ),
];

/// Spreads the seeded kinds over what the lists tell apart, files whole batches at one moment, as
/// a scan does, and rates every seventh title R.
async fn arrange(pool: &PgPool) {
    for sql in [
        "UPDATE media_items SET client_tab = 'watch'
         WHERE item_kind = 'podcast_episode' AND substring(title from 7)::int % 2 = 0",
        "UPDATE podcast_episode_details SET is_video = TRUE, show_name = 'Long Runner'
         WHERE item_id IN (SELECT id FROM media_items WHERE client_tab = 'watch')",
        "UPDATE ebook_details d SET format = (ARRAY['epub', 'pdf', 'cbz', 'cbr'])[1 + substring(mi.title from 6)::int % 4]
         FROM media_items mi WHERE mi.id = d.item_id",
        "UPDATE media_items SET added_at = date_trunc('day', added_at)",
        "UPDATE media_items SET content_rating = 'R'
         WHERE item_kind <> 'episode' AND item_kind <> 'season' AND abs(hashtext(id::text)) % 7 = 0",
        "ANALYZE",
    ] {
        sqlx::query(sql).execute(pool).await.unwrap_or_else(|e| panic!("{e}\n{sql}"));
    }
}

/// Every row of a list of `count`, asking for a page at a time until a short one.
async fn walk(h: &Harness, list: &str, key: &str, count: usize) -> Vec<String> {
    assert!(count > 100, "{list}: only {count}");
    // Several pages, within what the worker sends at once.
    let limit = (count / 4 + 1).min(1000);
    let mut seen = Vec::new();
    loop {
        let sep = if list.ends_with('?') { "" } else { "&" };
        let page: Vec<Value> = h
            .get(&format!("{list}{sep}offset={}&limit={limit}", seen.len()))
            .await;
        assert!(page.len() <= limit, "{list}: {} in a page", page.len());
        seen.extend(page.iter().map(|v| v[key].as_str().unwrap().to_string()));
        if page.len() < limit {
            return seen;
        }
    }
}

fn assert_whole(list: &str, seen: Vec<String>, expected: BTreeSet<String>) {
    let unique: BTreeSet<String> = seen.iter().cloned().collect();
    assert_eq!(unique.len(), seen.len(), "{list}: a title came twice");
    assert_eq!(
        unique.difference(&expected).count(),
        0,
        "{list}: a title that shouldn't show"
    );
    assert_eq!(unique.len(), expected.len(), "{list}: titles missing");
}

async fn check_lists(h: &Harness, pool: &PgPool, limit: &str) {
    for (list, key, filter) in LISTS {
        let expected: Vec<String> = sqlx::query_scalar(&format!(
            "SELECT mi.id::text FROM media_items mi WHERE {filter} AND {limit}"
        ))
        .fetch_all(pool)
        .await
        .unwrap();
        assert_whole(
            list,
            walk(h, list, key, expected.len()).await,
            expected.into_iter().collect(),
        );
    }
    let artists: Vec<String> = sqlx::query_scalar(&format!(
        "SELECT DISTINCT d.artist_name FROM music_album_details d
         JOIN media_items mi ON mi.id = d.item_id WHERE {limit}"
    ))
    .fetch_all(pool)
    .await
    .unwrap();
    let list = "/api/v1/listen/artists?";
    assert_whole(
        list,
        walk(h, list, "name", artists.len()).await,
        artists.into_iter().collect(),
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn every_page_of_every_list_holds_each_visible_title_once() {
    let media = tempfile::tempdir().unwrap();
    let h = Harness::start(media.path(), None).await;
    let pool = h.worker.state.db.pool().clone();
    let me: Value = h.get("/api/v1/auth/me").await;
    let user = Uuid::parse_str(me["id"].as_str().unwrap()).unwrap();
    seed(&pool, h.library.id, h.source.id, user).await;
    arrange(&pool).await;
    // Artists by the hundred.
    sqlx::query("UPDATE music_album_details SET artist_name = 'Artist ' || (abs(hashtext(item_id::text)) % 400)")
        .execute(&pool)
        .await
        .unwrap();

    check_lists(&h, &pool, "TRUE").await;
    let read: Value = h.get("/api/v1/read/home").await;
    assert_eq!(
        read["book_counts"],
        json!({"all": 1500, "epub": 375, "pdf": 375, "comic": 750})
    );

    let kid = h
        .post(
            "/api/v1/me/profiles",
            json!({"name": "Child", "is_kids": true, "max_content_rating": "PG", "allow_unrated": false}),
        )
        .await;
    h.post(
        "/api/v1/me/profiles/select",
        json!({"profile_id": kid["id"]}),
    )
    .await;
    check_lists(&h, &pool, "mi.content_rating = 'PG'").await;
    let visible: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM media_items WHERE item_kind = 'ebook' AND content_rating = 'PG'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let read: Value = h.get("/api/v1/read/home").await;
    assert!(visible < 1500);
    assert_eq!(
        read["book_counts"]["all"], visible,
        "counts follow the profile"
    );
    h.worker.shutdown().await;
}

fn ids(list: &Value) -> Vec<Uuid> {
    list.as_array()
        .unwrap()
        .iter()
        .map(|v| Uuid::parse_str(v["id"].as_str().unwrap()).unwrap())
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_half_read_book_stays_on_currently_reading_however_old_it_is() {
    let media = tempfile::tempdir().unwrap();
    let h = Harness::start(media.path(), None).await;
    let pool = h.worker.state.db.pool().clone();
    let me: Value = h.get("/api/v1/auth/me").await;
    let user = Uuid::parse_str(me["id"].as_str().unwrap()).unwrap();
    seed(&pool, h.library.id, h.source.id, user).await;
    let book = |title: &'static str| {
        let pool = pool.clone();
        async move {
            sqlx::query_scalar::<_, Uuid>("SELECT id FROM media_items WHERE title = $1")
                .bind(title)
                .fetch_one(&pool)
                .await
                .unwrap()
        }
    };
    // Titles count from the newest: these two were added long before the newest hundred.
    let (oldest, older, done) = (
        book("Tome 1500").await,
        book("Tome 1400").await,
        book("Tome 1300").await,
    );
    let opened = json!({"page_number": 1, "total_pages": 10});
    for (id, percent, completed, locator, minutes) in [
        (oldest, 0.4, false, None, 5),
        // Opened at its first page: a place, though no progress yet.
        (older, 0.0, false, Some(&opened), 1),
        (done, 1.0, true, None, 0),
    ] {
        sqlx::query(
            "INSERT INTO playback_progress (user_id, item_id, position_ms, percent_complete, completed, ebook_locator, last_played_at)
             VALUES ($1, $2, 0, $3, $4, $5, NOW() - make_interval(mins => $6))",
        )
        .bind(user)
        .bind(id)
        .bind(percent)
        .bind(completed)
        .bind(locator)
        .bind(minutes)
        .execute(&pool)
        .await
        .unwrap();
    }
    let read: Value = h.get("/api/v1/read/home").await;
    assert_eq!(
        ids(&read["currently_reading"]),
        [older, oldest],
        "most recently read first"
    );
    assert!(read["currently_reading"][1]["progress"].is_object());

    // Another profile has its own books, and a restricted one never sees a title it may not open.
    sqlx::query("UPDATE media_items SET content_rating = 'R' WHERE id = $1")
        .bind(oldest)
        .execute(&pool)
        .await
        .unwrap();
    let kid = h
        .post(
            "/api/v1/me/profiles",
            json!({"name": "Child", "is_kids": true, "max_content_rating": "PG", "allow_unrated": false}),
        )
        .await;
    let profile = Uuid::parse_str(kid["id"].as_str().unwrap()).unwrap();
    sqlx::query(
        "INSERT INTO playback_progress (user_id, profile_id, item_id, percent_complete)
         VALUES ($1, $2, $3, 0.2), ($1, $2, $4, 0.2)",
    )
    .bind(user)
    .bind(profile)
    .bind(oldest)
    .bind(done)
    .execute(&pool)
    .await
    .unwrap();
    h.post("/api/v1/me/profiles/select", json!({"profile_id": profile}))
        .await;
    let read: Value = h.get("/api/v1/read/home").await;
    assert_eq!(ids(&read["currently_reading"]), [done]);
    h.worker.shutdown().await;
}
