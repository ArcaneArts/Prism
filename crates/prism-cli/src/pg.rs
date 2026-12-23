//! Finding a worker's PostgreSQL and running `pg_dump` / `pg_restore` against it.

use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use prism_db::embedded::{find_postgres_bin_dir, EmbeddedPostgres};
use sqlx::postgres::PgPoolOptions;
use sqlx::PgPool;

/// A connection to a worker's database. An embedded cluster that wasn't running is started for
/// the duration of the command and stopped on drop.
pub struct Database {
    pub url: String,
    pub source: Source,
    _temp: Option<EmbeddedPostgres>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    External,
    /// The worker's embedded cluster, already running (a live backup).
    EmbeddedLive,
    /// The worker's embedded cluster, started by this command.
    EmbeddedStarted,
}

impl Source {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::External => "external",
            Self::EmbeddedLive => "embedded (running)",
            Self::EmbeddedStarted => "embedded",
        }
    }
}

impl Database {
    pub async fn open(data_dir: &Path, database_url: Option<&str>) -> Result<Self> {
        if let Some(url) = database_url.filter(|u| !u.trim().is_empty()) {
            return Ok(Self {
                url: url.trim().to_string(),
                source: Source::External,
                _temp: None,
            });
        }
        let pgdata = data_dir.join("pgdata");
        if !pgdata.join("PG_VERSION").exists() {
            bail!(
                "{} has no embedded database (no pgdata/PG_VERSION); pass --database-url for an external one",
                data_dir.display()
            );
        }
        // A running worker's cluster: postmaster.pid's fourth line is its port.
        if let Ok(pid_file) = std::fs::read_to_string(pgdata.join("postmaster.pid")) {
            if let Some(port) = pid_file.lines().nth(3).and_then(|l| l.trim().parse::<u16>().ok()) {
                let url = format!("postgres://prism@127.0.0.1:{port}/prism");
                if connect(&url).await.is_ok() {
                    return Ok(Self {
                        url,
                        source: Source::EmbeddedLive,
                        _temp: None,
                    });
                }
            }
        }
        let (pg, url) = EmbeddedPostgres::start(data_dir)
            .await
            .map_err(|e| anyhow!("couldn't start the embedded database: {e}"))?;
        Ok(Self {
            url,
            source: Source::EmbeddedStarted,
            _temp: Some(pg),
        })
    }

    /// Creates a fresh embedded cluster in `data_dir` (initdb + an empty `prism` database).
    pub async fn create_embedded(data_dir: &Path) -> Result<Self> {
        let (pg, url) = EmbeddedPostgres::start(data_dir)
            .await
            .map_err(|e| anyhow!("couldn't create the embedded database: {e}"))?;
        Ok(Self {
            url,
            source: Source::EmbeddedStarted,
            _temp: Some(pg),
        })
    }

    pub async fn pool(&self) -> Result<PgPool> {
        connect(&self.url).await
    }
}

async fn connect(url: &str) -> Result<PgPool> {
    PgPoolOptions::new()
        .max_connections(2)
        .acquire_timeout(Duration::from_secs(3))
        .connect(url)
        .await
        .with_context(|| format!("couldn't connect to {}", redact(url)))
}

/// Hides a password in a connection URL for messages.
pub fn redact(url: &str) -> String {
    match url::Url::parse(url) {
        Ok(mut u) if u.password().is_some() => {
            let _ = u.set_password(Some("***"));
            u.to_string()
        }
        _ => url.to_string(),
    }
}

fn tool(name: &str) -> Result<PathBuf> {
    let dir = find_postgres_bin_dir().map_err(|e| anyhow!("{e}"))?;
    Ok(dir.join(name))
}

pub fn tool_version(name: &str) -> Result<String> {
    let out = Command::new(tool(name)?)
        .arg("--version")
        .output()
        .with_context(|| format!("couldn't run {name}"))?;
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// `pg_dump --format=custom` of the whole database into `out`.
pub fn dump(url: &str, out: &Path) -> Result<()> {
    let output = Command::new(tool("pg_dump")?)
        .arg("--format=custom")
        .arg("--no-owner")
        .arg("--no-privileges")
        .arg("--file")
        .arg(out)
        .arg("--dbname")
        .arg(url)
        .output()
        .context("couldn't run pg_dump")?;
    if !output.status.success() {
        bail!(
            "pg_dump failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(())
}

/// Lists a dump's table of contents (proves the archive is readable). Returns the entry count.
pub fn list(dump_file: &Path) -> Result<usize> {
    let output = Command::new(tool("pg_restore")?)
        .arg("--list")
        .arg(dump_file)
        .output()
        .context("couldn't run pg_restore")?;
    if !output.status.success() {
        bail!(
            "the database dump is unreadable: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter(|l| !l.starts_with(';') && !l.trim().is_empty())
        .count())
}

/// Restore schema and data together. Only a successful process can publish the backup.
pub fn restore(url: &str, dump_file: &Path) -> Result<()> {
    let output = Command::new(tool("pg_restore")?)
        .env("LC_ALL", "C")
        .args(["--no-owner", "--no-privileges"])
        .args(["--single-transaction", "--dbname", url])
        .arg(dump_file)
        .output()
        .context("couldn't run pg_restore")?;
    if output.status.success() {
        return Ok(());
    }
    // PostgreSQL 17 clients issue this SET even for a dump from a 16 server.
    // Retry the aborted transaction without that one statement. Never infer
    // success by filtering errors (which can include private rows).
    if output.status.code() == Some(1)
        && String::from_utf8_lossy(&output.stderr)
            .lines()
            .any(|line| line == "Command was: SET transaction_timeout = 0;")
    {
        return restore_without_transaction_timeout(url, dump_file);
    }
    bail!("database restore failed (pg_restore, {}). Check the target PostgreSQL log, permissions and available space.", output.status)
}

fn restore_without_transaction_timeout(url: &str, dump_file: &Path) -> Result<()> {
    // Finish generating the script before executing it. A truncated pipe must
    // never let psql commit a prefix of the dump. Keep the plaintext private.
    let mut script = tempfile::tempfile()?;
    let status = Command::new(tool("pg_restore")?)
        .args(["--no-owner", "--no-privileges", "--file=-"])
        .arg(dump_file)
        .stdout(script.try_clone()?)
        .stderr(Stdio::null())
        .status()
        .context("couldn't generate a compatible restore script")?;
    if !status.success() {
        bail!("database restore failed (pg_restore, {status}). Check the archive and temporary disk space.");
    }
    // Change just the generated setting before the first SQL object. The same
    // text inside a function or COPY row is user data.
    script.rewind()?;
    let mut header = Vec::new();
    (&mut script).take(4096).read_to_end(&mut header)?;
    let mut offset = 0;
    for line in header.split_inclusive(|b| *b == b'\n') {
        let text = line.trim_ascii();
        if text == b"SET transaction_timeout = 0;" {
            break;
        }
        if !text.is_empty()
            && !text.starts_with(b"--")
            && !text.starts_with(b"\\restrict ")
            && !text.starts_with(b"SET ")
        {
            bail!("database restore failed: unexpected pg_restore header");
        }
        offset += line.len();
    }
    if offset == header.len() {
        bail!("database restore failed: pg_restore header missing transaction_timeout");
    }
    script.seek(SeekFrom::Start(offset as u64))?;
    script.write_all(b"--")?;
    script.rewind()?;
    let status = Command::new(tool("psql")?)
        .args([
            "--no-psqlrc",
            "--set=ON_ERROR_STOP=on",
            "--single-transaction",
            "--dbname",
            url,
            "--file=-",
        ])
        .stdin(script)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .context("couldn't run psql for an older PostgreSQL server")?;
    if !status.success() {
        bail!("database restore failed (psql, {status}). Check the target PostgreSQL log, permissions and available space.");
    }
    Ok(())
}
