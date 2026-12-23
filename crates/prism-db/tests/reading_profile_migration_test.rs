use std::borrow::Cow;

use prism_db::embedded::EmbeddedPostgres;
use sqlx::migrate::Migrator;
use sqlx::{Connection, PgConnection};

static ALL: Migrator = sqlx::migrate!("./migrations");

async fn upgrade(url: &str) {
    let mut db = PgConnection::connect(url).await.unwrap();
    let mut tx = db.begin().await.unwrap();
    sqlx::raw_sql(
        "CREATE SCHEMA reading_upgrade; SET LOCAL search_path TO reading_upgrade, public;",
    )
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
    through(24).run(&mut *tx).await.unwrap();
    sqlx::raw_sql(
        "SET LOCAL search_path TO reading_upgrade;
         INSERT INTO users (id, username, display_name, password_hash)
             VALUES (gen_random_uuid(), 'sam', 'Sam', 'unused');
         INSERT INTO user_profiles (id, user_id, name) SELECT gen_random_uuid(), id, 'Reader' FROM users;
         INSERT INTO libraries (id, name) VALUES (gen_random_uuid(), 'Books');
         INSERT INTO media_items (id, library_id, item_kind, title, sort_title)
             SELECT gen_random_uuid(), id, 'ebook', 'Book', 'Book' FROM libraries;
         INSERT INTO annotations (id, user_id, profile_id, item_id, kind, locator_type, page_number, note_markdown)
             SELECT gen_random_uuid(), u.id, p.id, m.id, 'note', 'pdf_page', 1,
                    CASE WHEN p.id IS NULL THEN 'main' ELSE 'reader' END
             FROM users u CROSS JOIN media_items m CROSS JOIN
                  (SELECT id FROM user_profiles UNION ALL SELECT NULL::uuid) p;",
    ).execute(&mut *tx).await.unwrap();
    through(25).run(&mut *tx).await.unwrap();
    let notes = "SELECT note_markdown, profile_id IS NULL FROM annotations ORDER BY note_markdown";
    let before: Vec<(String, bool)> = sqlx::query_as(notes).fetch_all(&mut *tx).await.unwrap();
    assert_eq!(before, [("main".into(), true), ("reader".into(), false)]);
    sqlx::query("DELETE FROM user_profiles")
        .execute(&mut *tx)
        .await
        .unwrap();
    let after: Vec<(String, bool)> = sqlx::query_as(notes).fetch_all(&mut *tx).await.unwrap();
    assert_eq!(after, [("main".into(), true)]);
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn existing_notes_keep_their_owner_on_upgrade() {
    let temp = tempfile::tempdir().unwrap();
    let (_postgres, url) = EmbeddedPostgres::start(temp.path()).await.unwrap();
    upgrade(&url).await;
    if let Ok(external) = std::env::var("PRISM_TEST_EXTERNAL_PG_URL") {
        upgrade(&external).await;
    }
}
