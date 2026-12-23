//! A failed COPY must never publish credentials or leave a partial database.
use std::path::Path;
use std::process::{Command, Output};

use prism_cli::pg::Database;

fn restore(backup: &Path, dest: &Path, url: Option<&str>) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_prism"));
    cmd.env_remove("DATABASE_URL");
    if let Some(url) = url {
        cmd.env("DATABASE_URL", url);
    }
    cmd.args(["backup", "restore"])
        .arg(backup)
        .arg("--data-dir")
        .arg(dest)
        .env("PRISM_PASSPHRASE", "fixture passphrase")
        .output()
        .unwrap()
}

#[tokio::test]
async fn failed_copy_rolls_back_and_can_be_retried() {
    let work = tempfile::tempdir().unwrap();
    let source = work.path().join("source");
    let db = Database::create_embedded(&source).await.unwrap();
    let pool = db.pool().await.unwrap();
    // Only this session satisfies the constraint. Its name used to fool the
    // exception for PostgreSQL 17's SET transaction_timeout on older servers.
    sqlx::raw_sql(
        "CREATE TABLE worker_config(worker_id text, display_name text, encrypted_private_key bytea);
         SET prism.source = 'yes';
         CREATE TABLE sample(value text CONSTRAINT transaction_timeout
             CHECK (current_setting('prism.source', true) IS NOT NULL));
         INSERT INTO sample VALUES ('private row'), ('SET transaction_timeout = 0;');",
    )
    .execute(&pool)
    .await
    .unwrap();
    let backup = work.path().join("worker.prismbak");
    let dest = work.path().join("restored");
    let create = || {
        let out = Command::new(env!("CARGO_BIN_EXE_prism"))
            .args(["backup", "create", "--fast-kdf", "--data-dir"])
            .arg(&source)
            .arg("-o")
            .arg(&backup)
            .env("DATABASE_URL", &db.url)
            .env("PRISM_MASTER_KEY_HEX", "ab".repeat(32))
            .env("PRISM_PASSPHRASE", "fixture passphrase")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    create();
    let managed = work.path().join("managed");
    let failed = restore(&backup, &managed, None);
    assert_eq!(failed.status.code(), Some(1));
    assert!(
        managed.read_dir().unwrap().next().is_none(),
        "failed managed restore blocked retry"
    );
    let external = std::env::var("PRISM_TEST_RESTORE_DATABASE_URL").ok();
    let target = match external {
        Some(url) => Database::open(&dest, Some(&url)).await.unwrap(),
        None => Database::create_embedded(&work.path().join("target"))
            .await
            .unwrap(),
    };
    let target_pool = target.pool().await.unwrap();
    let out = restore(&backup, &dest, Some(&target.url));
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "failed COPY reported success");
    assert!(err.contains("restore failed"), "{err}");
    assert!(!err.contains("private row"));
    assert!(!dest.join("master.key").exists());
    let empty: bool = sqlx::query_scalar("SELECT to_regclass('public.worker_config') IS NULL AND to_regclass('public.sample') IS NULL")
        .fetch_one(&target_pool).await.unwrap();
    assert!(empty, "partial restore left tables behind");

    sqlx::query("ALTER TABLE sample DROP CONSTRAINT transaction_timeout")
        .execute(&pool)
        .await
        .unwrap();
    std::fs::remove_file(&backup).unwrap();
    create();
    let restored = restore(&backup, &managed, None);
    assert!(
        restored.status.success(),
        "{}",
        String::from_utf8_lossy(&restored.stderr)
    );
    let again = restore(&backup, &dest, Some(&target.url));
    assert!(
        again.status.success(),
        "{}",
        String::from_utf8_lossy(&again.stderr)
    );
    let rows: Vec<String> =
        sqlx::query_scalar("SELECT value FROM sample ORDER BY value COLLATE \"C\"")
            .fetch_all(&target_pool)
            .await
            .unwrap();
    assert_eq!(rows, ["SET transaction_timeout = 0;", "private row"]);
    assert!(dest.join("master.key").is_file());
    target_pool.close().await;
    pool.close().await;
}
