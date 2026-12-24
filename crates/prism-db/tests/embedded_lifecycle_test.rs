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

#[tokio::test]
async fn a_slow_host_can_still_connect() {
    let root = tempfile::tempdir().unwrap();
    drop(EmbeddedPostgres::start(root.path()).await.unwrap());
    // PostgreSQL waits this many seconds before it answers each new connection.
    let config = root.path().join("pgdata/postgresql.auto.conf");
    std::fs::write(config, "pre_auth_delay = 1\n").unwrap();
    let (_slow, url) = EmbeddedPostgres::start(root.path()).await.unwrap();
    let began = std::time::Instant::now();
    PgConnection::connect(&url).await.unwrap();
    assert!(began.elapsed() >= std::time::Duration::from_secs(1));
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

#[tokio::test]
async fn existing_data_directory_is_never_replaced_or_emptied() {
    let root = tempfile::tempdir().unwrap();
    let pgdata = root.path().join("pgdata");
    std::fs::create_dir(&pgdata).unwrap();
    let marker = pgdata.join("owner-file");
    std::fs::write(&marker, b"keep").unwrap();
    assert!(EmbeddedPostgres::start(root.path()).await.is_err());
    assert_eq!(std::fs::read(&marker).unwrap(), b"keep");
    std::fs::remove_file(&marker).unwrap();

    #[cfg(unix)]
    let inode = std::os::unix::fs::MetadataExt::ino(&pgdata.metadata().unwrap());
    let (db, _) = EmbeddedPostgres::start(root.path()).await.unwrap();
    #[cfg(unix)]
    assert_eq!(
        std::os::unix::fs::MetadataExt::ino(&pgdata.metadata().unwrap()),
        inode
    );
    drop(db);
    assert!(pgdata.join("global/pg_control").is_file());
    assert!(!pgdata.join("postmaster.pid").exists());
}
