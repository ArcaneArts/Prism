use std::borrow::Cow;

use prism_db::embedded::EmbeddedPostgres;
use sqlx::migrate::Migrator;
use sqlx::{Connection, PgConnection};

static ALL: Migrator = sqlx::migrate!("./migrations");

async fn upgrade(url: &str) {
    let mut connection = PgConnection::connect(url).await.unwrap();
    let mut transaction = connection.begin().await.unwrap();
    sqlx::raw_sql(
        "CREATE SCHEMA profile_sign_out_test;
         SET LOCAL search_path TO profile_sign_out_test, public;",
    )
    .execute(&mut *transaction)
    .await
    .unwrap();
    let through = |version| Migrator {
        migrations: Cow::Owned(
            ALL.iter()
                .filter(|entry| entry.version <= version)
                .cloned()
                .collect(),
        ),
        ..Migrator::DEFAULT
    };
    through(16).run(&mut *transaction).await.unwrap();
    sqlx::raw_sql(
        "SET LOCAL search_path TO profile_sign_out_test;
         INSERT INTO users (id, username, display_name, password_hash)
         VALUES (gen_random_uuid(), 'owner', 'Owner', 'test');
         INSERT INTO user_profiles (id, user_id, name, is_kids)
         SELECT gen_random_uuid(), id, 'Kids', TRUE FROM users;
         INSERT INTO sessions (id, family_id, user_id, refresh_token_hash, device_id, device_name,
                               platform, expires_at, active_profile_id)
         SELECT gen_random_uuid(), gen_random_uuid(), user_id, 'test', 'tablet', 'Tablet',
                'web', NOW() + INTERVAL '1 day', id FROM user_profiles;
         INSERT INTO device_codes (id, device_code_hash, user_code, device_id, device_name,
                                   platform, expires_at, approved_by, approved_profile_id, approved_at)
         SELECT gen_random_uuid(), 'test', 'ABCD-EFGH', 'tv', 'TV', 'android_tv',
                NOW() + INTERVAL '10 minutes', user_id, id, NOW() FROM user_profiles;",
    )
    .execute(&mut *transaction)
    .await
    .unwrap();
    through(17).run(&mut *transaction).await.unwrap();
    let bound: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM sessions s JOIN device_codes d ON d.approved_profile_id = s.active_profile_id
         WHERE s.revoked_at IS NULL AND d.consumed_at IS NULL",
    )
    .fetch_one(&mut *transaction)
    .await
    .unwrap();
    assert_eq!(bound, 1);
    let mut attempt = transaction.begin().await.unwrap();
    let error = sqlx::query("DELETE FROM user_profiles")
        .execute(&mut *attempt)
        .await
        .unwrap_err();
    assert!(error
        .as_database_error()
        .unwrap()
        .is_foreign_key_violation());
    attempt.rollback().await.unwrap();
    sqlx::raw_sql(
        "UPDATE sessions SET revoked_at = NOW(), active_profile_id = NULL;
         DELETE FROM user_profiles;",
    )
    .execute(&mut *transaction)
    .await
    .unwrap();
    let codes: i64 = sqlx::query_scalar("SELECT count(*) FROM device_codes")
        .fetch_one(&mut *transaction)
        .await
        .unwrap();
    assert_eq!(codes, 0);
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn upgrade_preserves_bindings_until_profile_deletion() {
    let data = tempfile::tempdir().unwrap();
    let (_postgres, url) = EmbeddedPostgres::start(data.path()).await.unwrap();
    upgrade(&url).await;
    if let Ok(url) = std::env::var("PRISM_TEST_EXTERNAL_PG_URL") {
        upgrade(&url).await;
    }
}
