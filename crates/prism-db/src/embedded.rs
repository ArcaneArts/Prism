use std::fs::{self, OpenOptions};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use prism_core::{PrismError, Result};
use sqlx::postgres::PgPoolOptions;
use tracing::{info, warn};

const PG_SUPERUSER: &str = "prism";
const PG_DB_NAME: &str = "prism";

/// Manages a private embedded real PostgreSQL subprocess inside `<data_dir>/pgdata`.
pub struct EmbeddedPostgres {
    bin_dir: PathBuf,
    port: u16,
    child: Option<Child>,
}

impl EmbeddedPostgres {
    pub async fn start(data_dir: &Path) -> Result<(Self, String)> {
        let bin_dir = find_postgres_bin_dir()?;
        let pgdata_dir = data_dir.join("pgdata");
        fs::create_dir_all(data_dir)
            .map_err(|e| PrismError::Database(format!("failed to create data_dir: {e}")))?;

        let postgres = bin_dir.join("postgres");
        if !pgdata_dir.join("PG_VERSION").exists() {
            info!(pgdata = %pgdata_dir.display(), "initializing embedded PostgreSQL cluster");
            initialize_cluster(&bin_dir.join("initdb"), data_dir, &pgdata_dir)?;
        }

        let port = pick_free_port()?;
        let log_file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(data_dir.join("postgres.log"))
            .map_err(|e| PrismError::Database(format!("failed to open postgres.log: {e}")))?;
        let log_err = log_file
            .try_clone()
            .map_err(|e| PrismError::Database(format!("failed to clone log handle: {e}")))?;

        info!(port, pgdata = %pgdata_dir.display(), "starting embedded PostgreSQL subprocess");
        // The cluster is created with `--locale=C`. Started with an empty or unusable locale
        // (a launchd agent, a bare shell with `LANG=""`), macOS postgres stops at startup with
        // "postmaster became multithreaded during startup", so hand it a valid one.
        let child = Command::new(&postgres)
            .env("LC_ALL", "C")
            .arg("-D")
            .arg(&pgdata_dir)
            .arg("-h")
            .arg("127.0.0.1")
            .arg("-p")
            .arg(port.to_string())
            .arg("-c")
            .arg("unix_socket_directories=")
            .arg("-c")
            .arg("listen_addresses=127.0.0.1")
            .arg("-c")
            .arg("shared_buffers=32MB")
            .arg("-c")
            .arg("max_connections=100")
            .stdout(Stdio::from(log_file))
            .stderr(Stdio::from(log_err))
            .spawn()
            .map_err(|e| PrismError::Database(format!("failed to spawn postgres: {e}")))?;

        let mut instance = Self {
            bin_dir,
            port,
            child: Some(child),
        };

        let admin_url = format!("postgres://{PG_SUPERUSER}@127.0.0.1:{port}/postgres");
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            if let Some(child) = instance.child.as_mut() {
                if let Ok(Some(status)) = child.try_wait() {
                    return Err(PrismError::Database(format!(
                        "embedded postgres exited prematurely with {status}"
                    )));
                }
            }
            match PgPoolOptions::new()
                .max_connections(1)
                .acquire_timeout(Duration::from_millis(500))
                .connect(&admin_url)
                .await
            {
                Ok(pool) => {
                    let exists: Option<i32> =
                        sqlx::query_scalar("SELECT 1 FROM pg_database WHERE datname = $1")
                            .bind(PG_DB_NAME)
                            .fetch_optional(&pool)
                            .await
                            .map_err(|e| PrismError::Database(format!("check db failed: {e}")))?;

                    if exists.is_none() {
                        sqlx::query(&format!("CREATE DATABASE {PG_DB_NAME}"))
                            .execute(&pool)
                            .await
                            .map_err(|e| {
                                PrismError::Database(format!("create database failed: {e}"))
                            })?;
                    }
                    pool.close().await;
                    break;
                }
                Err(_) if Instant::now() < deadline => {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
                Err(e) => {
                    instance.stop_sync();
                    return Err(PrismError::Database(format!(
                        "embedded postgres did not become ready in time: {e}"
                    )));
                }
            }
        }

        let db_url = format!("postgres://{PG_SUPERUSER}@127.0.0.1:{port}/{PG_DB_NAME}");
        Ok((instance, db_url))
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn stop_sync(&mut self) {
        let Some(mut child) = self.child.take() else {
            return;
        };
        for (signal, seconds) in [("INT", 10), ("QUIT", 2)] {
            if child_exited(&mut child) {
                return;
            }
            let result = Command::new(self.bin_dir.join("pg_ctl"))
                .args(["kill", signal, &child.id().to_string()])
                .output();
            if !matches!(result, Ok(ref output) if output.status.success()) {
                warn!(
                    signal,
                    pid = child.id(),
                    "failed to signal embedded postgres"
                );
                continue;
            }
            let deadline = Instant::now() + Duration::from_secs(seconds);
            while Instant::now() < deadline {
                if child_exited(&mut child) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            warn!(
                signal,
                pid = child.id(),
                "embedded postgres shutdown timed out"
            );
        }
        let _ = child.kill();
        let _ = child.wait();
    }
}

fn initialize_cluster(initdb: &Path, data_dir: &Path, pgdata: &Path) -> Result<()> {
    // Keep owner-provided directories (including mount points) in place.
    // initdb itself enforces the empty-directory rule.
    if pgdata
        .try_exists()
        .map_err(|e| PrismError::Database(format!("failed to access pgdata: {e}")))?
    {
        return run_initdb(initdb, pgdata);
    }

    // PG_VERSION is written well before the cluster is usable. Only publish
    // a successful initdb, on the same volume, so an interruption is retryable.
    let mut builder = tempfile::Builder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(fs::Permissions::from_mode(0o700));
    }
    let staging = builder
        .prefix(".prism-initdb-")
        .tempdir_in(data_dir)
        .map_err(|e| {
            PrismError::Database(format!("failed to stage PostgreSQL initialization: {e}"))
        })?;
    run_initdb(initdb, staging.path())?;
    fs::rename(staging.path(), pgdata)
        .map_err(|e| PrismError::Database(format!("failed to publish PostgreSQL cluster: {e}")))?;
    let _ = staging.keep();
    Ok(())
}

fn run_initdb(initdb: &Path, destination: &Path) -> Result<()> {
    let out = Command::new(initdb)
        .arg("-D")
        .arg(destination)
        .arg("-U")
        .arg(PG_SUPERUSER)
        .arg("--auth=trust")
        .arg("--encoding=UTF8")
        .arg("--locale=C")
        .output()
        .map_err(|e| PrismError::Database(format!("failed to execute initdb: {e}")))?;
    if !out.status.success() {
        return Err(PrismError::Database(format!(
            "initdb failed ({}): {}",
            out.status,
            String::from_utf8_lossy(&out.stderr)
        )));
    }
    Ok(())
}

fn child_exited(child: &mut Child) -> bool {
    match child.try_wait() {
        Ok(status) => status.is_some(),
        Err(error) => {
            warn!(%error, pid = child.id(), "lost embedded postgres child handle");
            true
        }
    }
}

impl Drop for EmbeddedPostgres {
    fn drop(&mut self) {
        self.stop_sync();
    }
}

fn pick_free_port() -> Result<u16> {
    let listener = TcpListener::bind("127.0.0.1:0")
        .map_err(|e| PrismError::Database(format!("failed to bind ephemeral port: {e}")))?;
    Ok(listener
        .local_addr()
        .map_err(|e| PrismError::Database(format!("failed to get local_addr: {e}")))?
        .port())
}

/// The directory holding `postgres`, `initdb`, `pg_dump` and `pg_restore`.
pub fn find_postgres_bin_dir() -> Result<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();

    if let Ok(explicit) = std::env::var("PRISM_PG_BIN_DIR") {
        candidates.push(PathBuf::from(explicit));
    }

    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("postgres/bin"));
            candidates.push(dir.join("../Resources/postgres/bin"));
        }
    }

    if let Ok(path_var) = std::env::var("PATH") {
        for p in std::env::split_paths(&path_var) {
            candidates.push(p);
        }
    }

    candidates.push(PathBuf::from("/opt/homebrew/bin"));
    candidates.push(PathBuf::from("/usr/local/bin"));
    for ver in ["17", "16", "15", "14"] {
        candidates.push(PathBuf::from(format!(
            "/opt/homebrew/opt/postgresql@{ver}/bin"
        )));
        candidates.push(PathBuf::from(format!("/usr/lib/postgresql/{ver}/bin")));
    }

    for dir in candidates {
        if dir.join("postgres").exists()
            && dir.join("initdb").exists()
            && dir.join("pg_ctl").exists()
        {
            return Ok(dir);
        }
    }

    Err(PrismError::Database(
        "PostgreSQL binaries (postgres, initdb, pg_ctl) not found; install PostgreSQL or set PRISM_PG_BIN_DIR or DATABASE_URL".into(),
    ))
}
