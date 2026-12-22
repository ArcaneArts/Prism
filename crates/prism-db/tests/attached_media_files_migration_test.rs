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
        "CREATE SCHEMA attachment_test;
         SET LOCAL search_path TO attachment_test, public;",
    )
    .execute(&mut *transaction)
    .await
    .unwrap();
    through(17).run(&mut *transaction).await.unwrap();
    sqlx::raw_sql(
        "SET LOCAL search_path TO attachment_test;
         INSERT INTO libraries (id, name) VALUES (gen_random_uuid(), 'A'), (gen_random_uuid(), 'B');
         INSERT INTO sources (id, name, driver_kind, root_path_or_prefix, canonical_locator)
         VALUES (gen_random_uuid(), 'Shared', 'local_fs', '/media', '/media');
         INSERT INTO library_sources (library_id, source_id)
         SELECT libraries.id, sources.id FROM libraries CROSS JOIN sources WHERE libraries.name = 'B';
         INSERT INTO source_objects (id, source_id, relative_path, storage_key, filename)
         SELECT gen_random_uuid(), id, 'Orbit.mkv', 'Orbit.mkv', 'Orbit.mkv' FROM sources;
         INSERT INTO media_items (id, library_id, item_kind, title, sort_title)
         SELECT gen_random_uuid(), id, 'movie', 'Orbit', 'orbit' FROM libraries;
         INSERT INTO media_files (id, item_id, source_object_id)
         SELECT gen_random_uuid(), media_items.id, source_objects.id FROM media_items CROSS JOIN source_objects;",
    )
    .execute(&mut *transaction)
    .await
    .unwrap();
    let inventory = sqlx::query_as::<_, (Uuid, Uuid, Uuid)>(
        "SELECT mf.id, mf.item_id, mf.source_object_id FROM media_files mf
         JOIN media_items mi ON mi.id = mf.item_id JOIN libraries lib ON lib.id = mi.library_id
         ORDER BY lib.name",
    )
    .fetch_all(&mut *transaction)
    .await
    .unwrap();
    assert_eq!(inventory.len(), 2);
    through(18).run(&mut *transaction).await.unwrap();
    let visible = || {
        sqlx::query_as::<_, (Uuid, Uuid, Uuid)>(
            "SELECT mf.id, mf.item_id, mf.source_object_id FROM attached_media_files mf
         JOIN libraries lib ON lib.id = mf.library_id ORDER BY lib.name",
        )
    };
    assert_eq!(
        visible().fetch_all(&mut *transaction).await.unwrap(),
        inventory[1..]
    );
    sqlx::query("UPDATE media_files SET channels = 6 WHERE id = $1")
        .bind(inventory[1].0)
        .execute(&mut *transaction)
        .await
        .unwrap();
    through(19).run(&mut *transaction).await.unwrap();
    assert_eq!(
        sqlx::query_as::<_, (Uuid, i32)>("SELECT id, channels FROM attached_media_files")
            .fetch_all(&mut *transaction)
            .await
            .unwrap(),
        vec![(inventory[1].0, 6)]
    );
    sqlx::query(
        "INSERT INTO library_sources (library_id, source_id)
         SELECT libraries.id, sources.id FROM libraries CROSS JOIN sources WHERE libraries.name = 'A'",
    )
    .execute(&mut *transaction)
    .await
    .unwrap();
    assert_eq!(
        visible().fetch_all(&mut *transaction).await.unwrap(),
        inventory
    );
    through(21).run(&mut *transaction).await.unwrap();
    through(22).run(&mut *transaction).await.unwrap();
    assert_eq!(
        visible().fetch_all(&mut *transaction).await.unwrap(),
        inventory
    );
    let exclusions =
        || sqlx::query_scalar::<_, i64>("SELECT count(*) FROM release_sample_exclusions");
    assert_eq!(exclusions().fetch_one(&mut *transaction).await.unwrap(), 0);
    sqlx::query(
        "INSERT INTO release_sample_exclusions (source_object_id, library_id, size_bytes)
         SELECT source_objects.id, libraries.id, 1024 FROM source_objects CROSS JOIN libraries",
    )
    .execute(&mut *transaction)
    .await
    .unwrap();
    assert_eq!(exclusions().fetch_one(&mut *transaction).await.unwrap(), 2);
    sqlx::query("DELETE FROM libraries WHERE name = 'A'")
        .execute(&mut *transaction)
        .await
        .unwrap();
    assert_eq!(exclusions().fetch_one(&mut *transaction).await.unwrap(), 1);
    sqlx::query("DELETE FROM source_objects WHERE id = $1")
        .bind(inventory[1].2)
        .execute(&mut *transaction)
        .await
        .unwrap();
    assert_eq!(exclusions().fetch_one(&mut *transaction).await.unwrap(), 0);
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn upgrade_preserves_files_and_exposes_only_attached_libraries() {
    let data = tempfile::tempdir().unwrap();
    let (_postgres, url) = EmbeddedPostgres::start(data.path()).await.unwrap();
    upgrade(&url).await;
    if let Ok(url) = std::env::var("PRISM_TEST_EXTERNAL_PG_URL") {
        upgrade(&url).await;
    }
}
