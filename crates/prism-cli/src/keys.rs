//! `prism-cli keys export | import | show`: escrow for the Worker KEK.
//!
//! The KEK lives in `<data dir>/master.key` as 64 hex characters (or comes from
//! `PRISM_MASTER_KEY_HEX`). It wraps every per-file S3 key, the S3 credentials, the worker's
//! signing key and provider API keys. Without it, encrypted S3 files are unreadable.

use std::fs::{self, File};
use std::io::{BufReader, BufWriter};
use std::path::Path;

use anyhow::{anyhow, bail, Context, Result};
use chrono::{DateTime, Utc};
use prism_crypto::KeyWrapper;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::seal::{self, KdfParams, SealKind};

#[derive(Serialize, Deserialize)]
struct Escrow {
    format: u32,
    created_at: DateTime<Utc>,
    master_key_hex: String,
    fingerprint: String,
}

/// The key's hex, from `explicit` (flag or env) or `<data_dir>/master.key`, validated.
pub fn read_master_key(data_dir: &Path, explicit: Option<&str>) -> Result<String> {
    let hex = match explicit.filter(|h| !h.trim().is_empty()) {
        Some(h) => h.trim().to_string(),
        None => {
            let path = data_dir.join("master.key");
            fs::read_to_string(&path)
                .with_context(|| format!("couldn't read {}", path.display()))?
                .trim()
                .to_string()
        }
    };
    KeyWrapper::from_hex(&hex).map_err(|e| anyhow!("{e}"))?;
    Ok(hex.to_ascii_lowercase())
}

/// A short, safe-to-print identifier for a key: the first 8 bytes of its BLAKE3 hash.
pub fn fingerprint(key_hex: &str) -> Result<String> {
    let raw = Zeroizing::new(hex::decode(key_hex.trim()).context("the key isn't hex")?);
    let h = blake3::hash(&raw);
    let hex = hex::encode(&h.as_bytes()[..8]);
    Ok(hex
        .as_bytes()
        .chunks(4)
        .map(|c| std::str::from_utf8(c).unwrap())
        .collect::<Vec<_>>()
        .join("-"))
}

pub fn export(
    data_dir: &Path,
    explicit: Option<&str>,
    out: &Path,
    passphrase: &str,
    kdf: KdfParams,
) -> Result<String> {
    if out.exists() {
        bail!("{} already exists", out.display());
    }
    let key_hex = Zeroizing::new(read_master_key(data_dir, explicit)?);
    let fp = fingerprint(&key_hex)?;
    let payload = Zeroizing::new(serde_json::to_vec(&Escrow {
        format: 1,
        created_at: Utc::now(),
        master_key_hex: key_hex.to_string(),
        fingerprint: fp.clone(),
    })?);
    let file = File::create(out).with_context(|| format!("couldn't create {}", out.display()))?;
    seal::seal(
        &payload[..],
        payload.len() as u64,
        BufWriter::new(file),
        passphrase,
        SealKind::Key,
        kdf,
    )?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(out, fs::Permissions::from_mode(0o600));
    }
    Ok(fp)
}

pub enum Imported {
    Written(String),
    AlreadyPresent(String),
}

pub fn import(file: &Path, passphrase: &str, data_dir: &Path, force: bool) -> Result<Imported> {
    let mut payload = Zeroizing::new(Vec::new());
    seal::unseal(
        BufReader::new(File::open(file).with_context(|| format!("couldn't open {}", file.display()))?),
        &mut *payload,
        passphrase,
        SealKind::Key,
    )?;
    let escrow: Escrow = serde_json::from_slice(&payload).context("the escrow file is unreadable")?;
    let key_hex = Zeroizing::new(escrow.master_key_hex);
    KeyWrapper::from_hex(&key_hex).map_err(|e| anyhow!("{e}"))?;
    let fp = fingerprint(&key_hex)?;
    if fp != escrow.fingerprint {
        bail!("the escrow file's key doesn't match its fingerprint");
    }

    let path = data_dir.join("master.key");
    if let Ok(existing) = read_master_key(data_dir, None) {
        if existing == key_hex.to_ascii_lowercase() {
            return Ok(Imported::AlreadyPresent(fp));
        }
        if !force {
            bail!(
                "{} already holds a different key ({}); pass --force to replace it",
                path.display(),
                fingerprint(&existing)?
            );
        }
    }
    fs::create_dir_all(data_dir)?;
    fs::write(&path, key_hex.as_bytes())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o600));
    }
    Ok(Imported::Written(fp))
}
