use std::fs::{self, OpenOptions};
use std::io::{Read, Seek, SeekFrom};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use prism_core::{PrismError, Result};
use sqlx::{Connection, PgConnection};
use tracing::{info, warn};

const PG_SUPERUSER: &str = "prism";
const PG_DB_NAME: &str = "prism";
/// After a power cut PostgreSQL replays its log before it accepts connections, which takes minutes
/// on a slow disk. If it can't start it exits, and that ends the wait at once.
const STARTUP_LIMIT: Duration = Duration::from_secs(600);
const CONNECT_LIMIT: Duration = Duration::from_secs(10);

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

        if !pgdata_dir.join("PG_VERSION").exists() {
            info!(pgdata = %pgdata_dir.display(), "initializing embedded PostgreSQL cluster");
            initialize_cluster(&bin_dir.join("initdb"), data_dir, &pgdata_dir)?;
        }

        // The OS cannot reserve our ephemeral port across PostgreSQL's bind.
        // Only retry an actual collision, never an arbitrary startup failure.
        for _ in 0..3 {
            let port = pick_free_port()?;
            if let Some(instance) = Self::launch(&bin_dir, data_dir, &pgdata_dir, port).await? {
                let url = format!("postgres://{PG_SUPERUSER}@127.0.0.1:{port}/{PG_DB_NAME}");
                return Ok((instance, url));
            }
            warn!(port, "managed database port was taken during startup");
        }
        Err(PrismError::Database(
            "could not acquire a private PostgreSQL port after three attempts. See postgres.log in the worker data directory".into(),
        ))
    }

    /// None means another listener took the selected port.
    async fn launch(
        bin_dir: &Path,
        data_dir: &Path,
        pgdata_dir: &Path,
        port: u16,
    ) -> Result<Option<Self>> {
        let launch_id = prism_core::new_id().to_string();
        let log_path = data_dir.join("postgres.log");
        let log_file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&log_path)
            .map_err(|e| PrismError::Database(format!("failed to open postgres.log: {e}")))?;
        let log_start = log_file.metadata().ok().map(|meta| meta.len());
        let log_err = log_file
            .try_clone()
            .map_err(|e| PrismError::Database(format!("failed to clone log handle: {e}")))?;

        info!(port, pgdata = %pgdata_dir.display(), "starting embedded PostgreSQL subprocess");
        // The cluster is created with `--locale=C`. Started with an empty or unusable locale
        // (a launchd agent, a bare shell with `LANG=""`), macOS postgres stops at startup with
        // "postmaster became multithreaded during startup", so hand it a valid one.
        let postgres = std::path::absolute(bin_dir.join("postgres"))
            .map_err(|e| PrismError::Database(format!("failed to resolve postgres: {e}")))?;
        let child = Command::new(postgres)
            .env("LC_ALL", "C")
            .current_dir(pgdata_dir)
            .arg("-D")
            .arg(cluster_path(pgdata_dir))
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
            .arg("-c")
            .arg(format!("prism.launch_id={launch_id}"))
            .stdout(Stdio::from(log_file))
            .stderr(Stdio::from(log_err))
            .spawn()
            .map_err(|e| PrismError::Database(format!("failed to spawn postgres: {e}")))?;

        let mut instance = Self {
            bin_dir: bin_dir.to_owned(),
            port,
            child: Some(child),
        };

        let admin_url = format!("postgres://{PG_SUPERUSER}@127.0.0.1:{port}/postgres");
        let deadline = Instant::now() + STARTUP_LIMIT;
        let mut recovering = false;
        loop {
            if let Some(child) = instance.child.as_mut() {
                if let Ok(Some(status)) = child.try_wait() {
                    let recent = log_start
                        .and_then(|offset| startup_log(&log_path, offset).ok())
                        .unwrap_or_default();
                    if recent.contains("could not bind IPv4 address")
                        && recent.contains("Address already in use")
                    {
                        return Ok(None);
                    }
                    let reason = if recent.contains("could not create shared memory segment") {
                        "PostgreSQL could not allocate shared memory"
                    } else if recent.contains("lock file \"postmaster.pid\" already exists") {
                        "another PostgreSQL process may be using this data directory"
                    } else {
                        "check the PostgreSQL startup diagnostics"
                    };
                    return Err(PrismError::Database(format!(
                        "embedded postgres exited prematurely with {status}: {reason}. See postgres.log in the worker data directory"
                    )));
                }
            }
            let attempt =
                tokio::time::timeout(CONNECT_LIMIT, PgConnection::connect(&admin_url)).await;
            let error = match attempt {
                Ok(Ok(mut connection)) => {
                    // A different PostgreSQL server can already be accepting
                    // connections while our child is still trying to bind.
                    let (owner, exists): (Option<String>, bool) = sqlx::query_as(
                        "SELECT current_setting('prism.launch_id', true),
                                EXISTS (SELECT 1 FROM pg_database WHERE datname = $1)",
                    )
                    .bind(PG_DB_NAME)
                    .fetch_one(&mut connection)
                    .await
                    .map_err(|e| PrismError::Database(format!("check db failed: {e}")))?;
                    if owner.as_deref() != Some(launch_id.as_str()) {
                        return Ok(None);
                    }
                    if !exists {
                        sqlx::query(&format!("CREATE DATABASE {PG_DB_NAME}"))
                            .execute(&mut connection)
                            .await
                            .map_err(|e| {
                                PrismError::Database(format!("create database failed: {e}"))
                            })?;
                    }
                    let _ = connection.close().await;
                    break;
                }
                Ok(Err(error)) => {
                    let starting = error
                        .as_database_error()
                        .is_some_and(|e| e.code().as_deref() == Some("57P03"));
                    if starting && !recovering {
                        recovering = true;
                        info!(
                            "PostgreSQL is still starting, probably recovering from an unclean stop"
                        );
                    }
                    error.to_string()
                }
                Err(_) => "it accepted a connection but did not answer".into(),
            };
            if Instant::now() >= deadline {
                instance.stop_sync();
                return Err(PrismError::Database(format!(
                    "embedded postgres did not become ready in time: {error}"
                )));
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }

        Ok(Some(instance))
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

// PostgreSQL reopens global/pg_control by absolute path at every checkpoint.
// Use a name that still points at the same directory after a rename, even if
// a different cluster has taken its old place. Otherwise let postgres resolve
// its initial working directory as usual.
fn cluster_path(_pgdata: &Path) -> PathBuf {
    #[cfg(target_os = "linux")]
    if fs::read_link("/proc/self/cwd").is_ok() {
        return PathBuf::from("/proc/self/cwd");
    }
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::fs::MetadataExt;
        if let Ok(dir) = fs::metadata(_pgdata) {
            let path = PathBuf::from(format!("/.vol/{}/{}", dir.dev(), dir.ino()));
            if fs::metadata(&path).is_ok_and(|m| m.dev() == dir.dev() && m.ino() == dir.ino()) {
                return path;
            }
        }
    }
    PathBuf::from(".")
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

// Classify this attempt only. PostgreSQL logs may contain paths, SQL or
// credentials, so never forward the raw text to clients or the worker log.
fn startup_log(path: &Path, offset: u64) -> std::io::Result<String> {
    let mut log = fs::File::open(path)?;
    log.seek(SeekFrom::Start(offset))?;
    let mut bytes = Vec::new();
    log.take(16 * 1024).read_to_end(&mut bytes)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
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
    // 18 comes last. Where an older one is installed too, that one made the database, and 18 can't open it.
    for ver in ["17", "16", "15", "14", "18"] {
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
