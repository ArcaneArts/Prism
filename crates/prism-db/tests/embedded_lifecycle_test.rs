use prism_db::embedded::EmbeddedPostgres;
use sqlx::PgConnection;
use sqlx::{Connection, Executor};

#[tokio::test]
async fn rejected_second_start_leaves_the_running_database_alone() {
    let root = tempfile::tempdir().unwrap();
    let (mut first, url) = EmbeddedPostgres::start(root.path()).await.unwrap();
    let mut connection = PgConnection::connect(&url).await.unwrap();
    connection
        .execute("CREATE TABLE marker AS SELECT 42 AS value")
        .await
        .unwrap();
    assert!(EmbeddedPostgres::start(root.path()).await.is_err());
    let saved = sqlx::query_scalar::<_, i32>("SELECT value FROM marker")
        .fetch_one(&mut connection)
        .await
        .unwrap();
    assert_eq!(saved, 42);
    connection.close().await.unwrap();
    first.stop_sync();
    let (_restarted, url) = EmbeddedPostgres::start(root.path()).await.unwrap();
    first.stop_sync();
    let mut connection = PgConnection::connect(&url).await.unwrap();
    let restored = sqlx::query_scalar::<_, i32>("SELECT value FROM marker")
        .fetch_one(&mut connection)
        .await
        .unwrap();
    assert_eq!(restored, saved);
}

#[cfg(unix)]
#[tokio::test]
async fn drop_stops_the_child_even_if_the_cluster_moves() {
    let root = tempfile::tempdir().unwrap();
    let (instance, _) = EmbeddedPostgres::start(root.path()).await.unwrap();
    let moved = root.path().join("moved");
    std::fs::rename(root.path().join("pgdata"), &moved).unwrap();
    drop(instance);
    assert!(!moved.join("postmaster.pid").exists());
    let log = std::fs::read_to_string(root.path().join("postgres.log")).unwrap();
    assert!(log.contains("received fast shutdown request"), "{log}");
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn losing_the_temp_directory_does_not_leak_a_shared_memory_slot() {
    let root = tempfile::tempdir().unwrap();
    let (instance, _) = EmbeddedPostgres::start(root.path()).await.unwrap();
    let pid_file = std::fs::read_to_string(root.path().join("pgdata/postmaster.pid")).unwrap();
    let pid = pid_file.lines().next().unwrap();
    let segment = pid_file
        .lines()
        .nth(6)
        .unwrap()
        .split_whitespace()
        .nth(1)
        .unwrap();
    let allocated = || {
        let output = std::process::Command::new("ipcs")
            .args(["-m", "-a"])
            .output()
            .unwrap();
        assert!(output.status.success());
        String::from_utf8(output.stdout)
            .unwrap()
            .lines()
            .any(|row| {
                let fields: Vec<_> = row.split_whitespace().collect();
                fields.get(1) == Some(&segment) && fields.get(10) == Some(&pid)
            })
    };
    assert!(allocated(), "missing segment {segment} for {pid}");
    root.close().unwrap();
    drop(instance);
    assert!(!allocated(), "leaked segment {segment} for {pid}");
}
