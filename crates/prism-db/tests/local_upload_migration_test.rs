use std::borrow::Cow;

use prism_db::embedded::EmbeddedPostgres;
use sqlx::migrate::Migrator;
use sqlx::{Connection, PgConnection};
use uuid::Uuid;

static ALL: Migrator = sqlx::migrate!("./migrations");

fn through(version: i64) -> Migrator {
    Migrator {
        migrations: Cow::Owned(
            ALL.iter()
                .filter(|entry| entry.version <= version)
                .cloned()
                .collect(),
        ),
        ..Migrator::DEFAULT
    }
}

async fn upgrade(url: &str) {
    let mut connection = PgConnection::connect(url).await.unwrap();
    let mut transaction = connection.begin().await.unwrap();
    sqlx::raw_sql(
        "CREATE SCHEMA local_upload_test; SET LOCAL search_path TO local_upload_test, public;",
    )
    .execute(&mut *transaction)
    .await
    .unwrap();
    through(19).run(&mut *transaction).await.unwrap();
    sqlx::raw_sql(
        "SET LOCAL search_path TO local_upload_test;
         INSERT INTO users (id, username, display_name, password_hash) VALUES (gen_random_uuid(), 'member', 'Member', 'unused');
         INSERT INTO sources (id, name, driver_kind, root_path_or_prefix, canonical_locator)
         VALUES (gen_random_uuid(), 'Drive', 'local_fs', '/media', '/media');",
    ).execute(&mut *transaction).await.unwrap();
    let upload = sqlx::query_scalar::<_, Uuid>(
        "INSERT INTO upload_sessions (id, user_id, target_source_id, relative_path, storage_key,
             plaintext_size_bytes, received_bytes, state, staging_handle, expires_at)
         SELECT gen_random_uuid(), users.id, sources.id, 'Film.mp4', 'Film.mp4', 8, 4, 'uploading', 'old.part', NOW() + INTERVAL '1 day'
         FROM users CROSS JOIN sources RETURNING id",
    ).fetch_one(&mut *transaction).await.unwrap();
    through(20).run(&mut *transaction).await.unwrap();
    let session = sqlx::query_as::<_, (Uuid, String, i64, String, Option<Vec<u8>>)>(
        "SELECT id, staging_handle, received_bytes, state, local_publication_digest FROM upload_sessions",
    ).fetch_one(&mut *transaction).await.unwrap();
    assert_eq!(
        session,
        (upload, "old.part".into(), 4, "uploading".into(), None)
    );
    let digest = sqlx::query_scalar::<_, Vec<u8>>(
        "UPDATE upload_sessions SET local_publication_digest = $1 WHERE id = $2 RETURNING local_publication_digest",
    ).bind(vec![7u8; 32]).bind(upload).fetch_one(&mut *transaction).await.unwrap();
    assert_eq!(digest, vec![7; 32]);
    sqlx::query(
        "INSERT INTO upload_sessions (id, user_id, target_source_id, relative_path, storage_key,
             plaintext_size_bytes, received_bytes, state, expires_at)
         SELECT gen_random_uuid(), user_id, target_source_id, 'Old.mp4', 'Old.mp4', 8, 8, 'completed', expires_at
         FROM upload_sessions",
    ).execute(&mut *transaction).await.unwrap();
    through(21).run(&mut *transaction).await.unwrap();
    let sessions = sqlx::query_as::<_, (String, i64, Option<Vec<u8>>, Option<Uuid>)>(
        "SELECT state, received_bytes, local_publication_digest, receipt.upload_id
         FROM upload_sessions LEFT JOIN upload_completions receipt ON receipt.upload_id = upload_sessions.id
         ORDER BY state",
    ).fetch_all(&mut *transaction).await.unwrap();
    assert_eq!(
        sessions,
        vec![
            ("completed".into(), 8, None, None),
            ("uploading".into(), 4, Some(digest), None),
        ]
    );
    let invalid = sqlx::query("UPDATE upload_sessions SET local_publication_digest = $1")
        .bind(vec![7u8; 31])
        .execute(&mut *transaction)
        .await
        .unwrap_err();
    assert!(invalid.as_database_error().unwrap().is_check_violation());
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn upgrade_preserves_uploads_without_inventing_digests_or_receipts() {
    let data = tempfile::tempdir().unwrap();
    let (_postgres, url) = EmbeddedPostgres::start(data.path()).await.unwrap();
    upgrade(&url).await;
    if let Ok(url) = std::env::var("PRISM_TEST_EXTERNAL_PG_URL") {
        upgrade(&url).await;
    }
}
