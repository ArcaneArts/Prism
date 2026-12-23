//! `prism-cli backup create | verify | restore`.
//!
//! A backup is a tar archive sealed with a passphrase (see [`crate::seal`]):
//!
//! - `manifest.json`: what's inside, with a BLAKE3 hash and size per entry;
//! - `master.key`: the Worker KEK (hex), without which encrypted S3 files can't be read;
//! - `database.dump`: `pg_dump --format=custom` of the worker's database;
//! - `artifacts/…`: artwork, uploaded pictures and trickplay (unless `--no-artifacts`).

use std::fs::{self, File};
use std::io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};
use chrono::{DateTime, Utc};
use prism_crypto::KeyWrapper;
use serde::{Deserialize, Serialize};

use crate::keys::{fingerprint, read_master_key};
use crate::pg::{self, Database};
use crate::seal::{self, KdfParams, SealKind};

const FORMAT: u32 = 1;

#[derive(Debug, Serialize, Deserialize)]
pub struct Manifest {
    pub format: u32,
    pub created_at: DateTime<Utc>,
    pub prism_version: String,
    pub worker_id: Option<String>,
    pub worker_name: Option<String>,
    pub database: String,
    pub pg_dump: String,
    pub kek_fingerprint: String,
    pub entries: Vec<Entry>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Entry {
    pub path: String,
    pub size: u64,
    pub blake3: String,
}

pub struct CreateOptions<'a> {
    pub data_dir: &'a Path,
    pub database_url: Option<&'a str>,
    pub master_key_hex: Option<&'a str>,
    pub out: &'a Path,
    pub passphrase: &'a str,
    pub artifacts: bool,
    pub kdf: KdfParams,
}

pub struct CreateReport {
    pub manifest: Manifest,
    pub bytes: u64,
}

pub async fn create(o: CreateOptions<'_>) -> Result<CreateReport> {
    if o.out.exists() {
        bail!("{} already exists", o.out.display());
    }
    let key_hex = read_master_key(o.data_dir, o.master_key_hex)?;
    let kek = KeyWrapper::from_hex(&key_hex).map_err(|e| anyhow!("{e}"))?;

    let db = Database::open(o.data_dir, o.database_url).await?;
    let pool = db.pool().await?;
    // The key must open this database's secrets, or the backup can't restore encrypted files.
    let row: Option<(String, String, Vec<u8>)> = sqlx::query_as(
        "SELECT worker_id, display_name, encrypted_private_key FROM worker_config LIMIT 1",
    )
    .fetch_optional(&pool)
    .await
    .context("couldn't read worker_config (is this a Prism database?)")?;
    let (worker_id, worker_name) = match row {
        Some((id, name, blob)) => {
            kek.unwrap(&blob).map_err(|_| {
                anyhow!("this master key doesn't open this database's secrets; it belongs to another worker")
            })?;
            (Some(id), Some(name))
        }
        None => (None, None),
    };
    pool.close().await;

    let staging = private_dir(".prism-backup-", parent_dir(o.out))
        .context("couldn't create a staging folder next to the output")?;
    let dump_path = staging.path().join("database.dump");
    pg::dump(&db.url, &dump_path)?;
    drop(db);

    let mut entries = vec![
        entry_for_bytes("master.key", key_hex.as_bytes()),
        entry_for_file("database.dump", &dump_path)?,
    ];
    let artifacts_dir = o.data_dir.join("artifacts");
    let mut artifact_files = Vec::new();
    if o.artifacts && artifacts_dir.is_dir() {
        for e in walkdir::WalkDir::new(&artifacts_dir).sort_by_file_name() {
            let e = e?;
            if e.file_type().is_file() {
                let rel = e.path().strip_prefix(o.data_dir)?.to_string_lossy().replace('\\', "/");
                entries.push(entry_for_file(&rel, e.path())?);
                artifact_files.push((rel, e.path().to_path_buf()));
            }
        }
    }
    let manifest = Manifest {
        format: FORMAT,
        created_at: Utc::now(),
        prism_version: env!("CARGO_PKG_VERSION").to_string(),
        worker_id,
        worker_name,
        database: Database::describe(o.database_url).to_string(),
        pg_dump: pg::tool_version("pg_dump").unwrap_or_default(),
        kek_fingerprint: fingerprint(&key_hex)?,
        entries,
    };

    let tar_path = staging.path().join("backup.tar");
    {
        let mut tar = tar::Builder::new(BufWriter::new(File::create(&tar_path)?));
        append_bytes(&mut tar, "manifest.json", &serde_json::to_vec_pretty(&manifest)?)?;
        append_bytes(&mut tar, "master.key", key_hex.as_bytes())?;
        tar.append_path_with_name(&dump_path, "database.dump")?;
        for (rel, path) in &artifact_files {
            tar.append_path_with_name(path, rel)?;
        }
        tar.into_inner()?.flush()?;
    }

    let len = fs::metadata(&tar_path)?.len();
    let tmp_out = staging.path().join("sealed");
    {
        let input = BufReader::new(File::open(&tar_path)?);
        let output = BufWriter::new(File::create(&tmp_out)?);
        seal::seal(input, len, output, o.passphrase, SealKind::Backup, o.kdf)?;
    }
    fs::rename(&tmp_out, o.out)
        .or_else(|_| fs::copy(&tmp_out, o.out).map(|_| ()))
        .with_context(|| format!("couldn't write {}", o.out.display()))?;
    restrict(o.out);
    Ok(CreateReport {
        bytes: fs::metadata(o.out)?.len(),
        manifest,
    })
}

/// An opened backup: the tar unpacked into a private temp folder.
pub struct Opened {
    pub manifest: Manifest,
    pub dir: tempfile::TempDir,
}

/// Decrypts, unpacks and checks every entry against the manifest.
pub fn open(path: &Path, passphrase: &str, scratch: &Path) -> Result<Opened> {
    let dir = private_dir(".prism-restore-", scratch)
        .context("couldn't create a temp folder")?;
    let tar_path = dir.path().join("backup.tar");
    {
        let input = BufReader::new(
            File::open(path).with_context(|| format!("couldn't open {}", path.display()))?,
        );
        let output = BufWriter::new(File::create(&tar_path)?);
        seal::unseal(input, output, passphrase, SealKind::Backup)?;
    }
    let root = dir.path().join("content");
    fs::create_dir_all(&root)?;
    let mut file = File::open(&tar_path)?;
    file.seek(SeekFrom::Start(0))?;
    let mut archive = tar::Archive::new(BufReader::new(file));
    for e in archive.entries()? {
        let mut e = e?;
        if !e.header().entry_type().is_file() && !e.header().entry_type().is_dir() {
            bail!("the backup contains a link or special file");
        }
        // unpack_in refuses paths that escape `root`.
        if !e.unpack_in(&root)? {
            bail!("the backup contains an unsafe path");
        }
    }
    fs::remove_file(&tar_path)?;

    let manifest: Manifest = serde_json::from_slice(
        &fs::read(root.join("manifest.json")).context("the backup has no manifest")?,
    )
    .context("the backup's manifest is unreadable")?;
    if manifest.format != FORMAT {
        bail!("unsupported backup format {}", manifest.format);
    }
    for e in &manifest.entries {
        let p = root.join(&e.path);
        let got = entry_for_file(&e.path, &p).with_context(|| format!("{} is missing", e.path))?;
        if got.size != e.size || got.blake3 != e.blake3 {
            bail!("{} doesn't match the manifest", e.path);
        }
    }
    let key_hex = fs::read_to_string(root.join("master.key"))?;
    if fingerprint(&key_hex)? != manifest.kek_fingerprint {
        bail!("master.key doesn't match the manifest");
    }
    Ok(Opened { manifest, dir })
}

impl Opened {
    pub fn root(&self) -> PathBuf {
        self.dir.path().join("content")
    }
}

pub struct VerifyReport {
    pub manifest: Manifest,
    pub dump_entries: usize,
}

pub fn verify(path: &Path, passphrase: &str) -> Result<VerifyReport> {
    let opened = open(path, passphrase, &std::env::temp_dir())?;
    let dump_entries = pg::list(&opened.root().join("database.dump"))?;
    Ok(VerifyReport {
        manifest: opened.manifest,
        dump_entries,
    })
}

pub struct RestoreOptions<'a> {
    pub backup: &'a Path,
    pub passphrase: &'a str,
    pub data_dir: &'a Path,
    pub database_url: Option<&'a str>,
}

pub async fn restore(o: RestoreOptions<'_>) -> Result<Manifest> {
    if o.data_dir.exists() && fs::read_dir(o.data_dir)?.next().is_some() {
        bail!(
            "{} isn't empty; restore into a new folder",
            o.data_dir.display()
        );
    }
    fs::create_dir_all(o.data_dir)?;
    // Stage on the destination volume. A failed restore drops the new
    // cluster with the unpacked files, leaving the empty folder reusable.
    let opened = open(o.backup, o.passphrase, o.data_dir)?;
    let root = opened.root();
    let external = o.database_url.filter(|url| !url.trim().is_empty());
    let db = match external {
        Some(url) => Database::open(o.data_dir, Some(url)).await?,
        None => Database::create_embedded(opened.dir.path()).await?,
    };
    let pool = db.pool().await?;
    let tables: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM information_schema.tables WHERE table_schema = 'public'",
    )
    .fetch_one(&pool)
    .await?;
    pool.close().await;
    if tables > 0 {
        bail!("the target database isn't empty ({tables} tables); restore into an empty one");
    }
    pg::restore(&db.url, &root.join("database.dump"))?;
    drop(db);

    if external.is_none() {
        fs::rename(opened.dir.path().join("pgdata"), o.data_dir.join("pgdata"))?;
    }
    let artifacts = root.join("artifacts");
    if artifacts.is_dir() {
        fs::rename(artifacts, o.data_dir.join("artifacts"))?;
    }
    let key_path = root.join("master.key");
    restrict(&key_path);
    fs::rename(key_path, o.data_dir.join("master.key"))?;
    Ok(opened.manifest)
}

impl Database {
    fn describe(database_url: Option<&str>) -> &'static str {
        if database_url.is_some_and(|u| !u.trim().is_empty()) {
            "external"
        } else {
            "embedded"
        }
    }
}

fn private_dir(prefix: &str, parent: &Path) -> std::io::Result<tempfile::TempDir> {
    let mut builder = tempfile::Builder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(fs::Permissions::from_mode(0o700));
    }
    builder.prefix(prefix).tempdir_in(parent)
}

fn parent_dir(p: &Path) -> &Path {
    match p.parent() {
        Some(d) if !d.as_os_str().is_empty() => d,
        _ => Path::new("."),
    }
}

fn restrict(p: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(p, fs::Permissions::from_mode(0o600));
    }
}

fn append_bytes<W: Write>(tar: &mut tar::Builder<W>, name: &str, data: &[u8]) -> Result<()> {
    let mut h = tar::Header::new_gnu();
    h.set_size(data.len() as u64);
    h.set_mode(0o600);
    h.set_mtime(Utc::now().timestamp() as u64);
    h.set_cksum();
    tar.append_data(&mut h, name, data)?;
    Ok(())
}

fn entry_for_bytes(path: &str, data: &[u8]) -> Entry {
    Entry {
        path: path.to_string(),
        size: data.len() as u64,
        blake3: blake3::hash(data).to_hex().to_string(),
    }
}

fn entry_for_file(path: &str, file: &Path) -> Result<Entry> {
    let mut hasher = blake3::Hasher::new();
    let mut f = File::open(file)?;
    let mut buf = vec![0u8; 1 << 16];
    let mut size = 0u64;
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        size += n as u64;
    }
    Ok(Entry {
        path: path.to_string(),
        size,
        blake3: hasher.finalize().to_hex().to_string(),
    })
}
