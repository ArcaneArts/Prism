//! Passphrase-sealed files (`.prismbak` backups and `.prismkey` key escrow).
//!
//! Layout: a 48-byte prefix, then a PrismCrypt v1 stream (the same chunked AES-256-GCM format
//! as encrypted S3 objects) keyed by Argon2id(passphrase, salt).
//!
//! ```text
//! "PRSMSEAL" | version u8 | kind u8 | 0u16 | m_cost_kib u32 | t_cost u32 | p_cost u32
//!            | salt [16] | payload_len u64 | PrismCrypt header [64] | chunks…
//! ```
//!
//! The PrismCrypt header carries an HMAC under the derived key, so a wrong passphrase (or a
//! tampered KDF parameter) fails before any payload is read. Chunks are authenticated with their
//! index and a final-chunk flag, so truncation and reordering fail too.

use std::io::{Read, Write};

use anyhow::{anyhow, bail, Context, Result};
use argon2::{Algorithm, Argon2, Params, Version};
use prism_crypto::prismcrypt::{
    decrypt_chunk, encrypt_chunk, PrismCryptFileKey, PrismCryptHeader, PRISM_CRYPT_HEADER_LEN,
    PRISM_CRYPT_TAG_LEN,
};
use rand::RngCore;
use zeroize::Zeroizing;

pub const MAGIC: &[u8; 8] = b"PRSMSEAL";
const VERSION: u8 = 1;
const PREFIX_LEN: usize = 48;
const CHUNK: u32 = 1 << 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum SealKind {
    Backup = 1,
    Key = 2,
}

impl SealKind {
    fn from_u8(v: u8) -> Option<Self> {
        match v {
            1 => Some(Self::Backup),
            2 => Some(Self::Key),
            _ => None,
        }
    }
    fn noun(self) -> &'static str {
        match self {
            Self::Backup => "a Prism backup",
            Self::Key => "a Prism key escrow file",
        }
    }
}

/// Argon2id cost. The default (64 MiB, 3 passes) takes well under a second in a release build.
#[derive(Debug, Clone, Copy)]
pub struct KdfParams {
    pub m_cost_kib: u32,
    pub t_cost: u32,
    pub p_cost: u32,
}

impl Default for KdfParams {
    fn default() -> Self {
        Self {
            m_cost_kib: 64 * 1024,
            t_cost: 3,
            p_cost: 1,
        }
    }
}

impl KdfParams {
    /// Cheap parameters for tests only.
    pub fn fast() -> Self {
        Self {
            m_cost_kib: 1024,
            t_cost: 1,
            p_cost: 1,
        }
    }
}

fn derive_key(passphrase: &str, salt: &[u8; 16], p: KdfParams) -> Result<Zeroizing<[u8; 32]>> {
    let params = Params::new(p.m_cost_kib, p.t_cost, p.p_cost, Some(32))
        .map_err(|e| anyhow!("bad key-derivation parameters in file: {e}"))?;
    let mut out = Zeroizing::new([0u8; 32]);
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(passphrase.as_bytes(), salt, out.as_mut())
        .map_err(|e| anyhow!("key derivation failed: {e}"))?;
    Ok(out)
}

/// Seals `len` bytes from `input` into `output`.
pub fn seal(
    mut input: impl Read,
    len: u64,
    mut output: impl Write,
    passphrase: &str,
    kind: SealKind,
    kdf: KdfParams,
) -> Result<()> {
    if passphrase.is_empty() {
        bail!("the passphrase can't be empty");
    }
    let mut salt = [0u8; 16];
    rand::rngs::OsRng.fill_bytes(&mut salt);
    let key = derive_key(passphrase, &salt, kdf)?;
    let mut file_salt = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut file_salt);
    let fk = PrismCryptFileKey::from_parts(*key, file_salt, CHUNK)?;
    let header = fk.header();

    let mut prefix = [0u8; PREFIX_LEN];
    prefix[0..8].copy_from_slice(MAGIC);
    prefix[8] = VERSION;
    prefix[9] = kind as u8;
    prefix[12..16].copy_from_slice(&kdf.m_cost_kib.to_le_bytes());
    prefix[16..20].copy_from_slice(&kdf.t_cost.to_le_bytes());
    prefix[20..24].copy_from_slice(&kdf.p_cost.to_le_bytes());
    prefix[24..40].copy_from_slice(&salt);
    prefix[40..48].copy_from_slice(&len.to_le_bytes());
    output.write_all(&prefix)?;
    output.write_all(&header.raw)?;

    let chunks = len.div_ceil(CHUNK as u64).max(1);
    let mut buf = vec![0u8; CHUNK as usize];
    let mut left = len;
    for idx in 0..chunks {
        let n = left.min(CHUNK as u64) as usize;
        input
            .read_exact(&mut buf[..n])
            .context("input ended early while sealing")?;
        let ct = encrypt_chunk(&fk, &header, idx, idx + 1 == chunks, &buf[..n])?;
        output.write_all(&ct)?;
        left -= n as u64;
    }
    output.flush()?;
    Ok(())
}

/// Opens a sealed file, writing the payload to `output`. Returns the payload length.
pub fn unseal(
    mut input: impl Read,
    mut output: impl Write,
    passphrase: &str,
    expected: SealKind,
) -> Result<u64> {
    let mut prefix = [0u8; PREFIX_LEN];
    input
        .read_exact(&mut prefix)
        .context("file is too short to be a Prism sealed file")?;
    if &prefix[0..8] != MAGIC {
        bail!("not a Prism sealed file");
    }
    if prefix[8] != VERSION {
        bail!("unsupported sealed-file version {}", prefix[8]);
    }
    match SealKind::from_u8(prefix[9]) {
        Some(k) if k == expected => {}
        Some(k) => bail!("this is {}, not {}", k.noun(), expected.noun()),
        None => bail!("unknown sealed-file kind {}", prefix[9]),
    }
    let u32_at = |i: usize| u32::from_le_bytes(prefix[i..i + 4].try_into().unwrap());
    let kdf = KdfParams {
        m_cost_kib: u32_at(12),
        t_cost: u32_at(16),
        p_cost: u32_at(20),
    };
    let salt: [u8; 16] = prefix[24..40].try_into().unwrap();
    let len = u64::from_le_bytes(prefix[40..48].try_into().unwrap());
    let key = derive_key(passphrase, &salt, kdf)?;

    let mut raw_header = [0u8; PRISM_CRYPT_HEADER_LEN];
    input
        .read_exact(&mut raw_header)
        .context("file ends before its header")?;
    let header = PrismCryptHeader::parse_and_verify(&raw_header, &key)
        .map_err(|_| anyhow!("wrong passphrase, or the file is damaged"))?;
    let fk = PrismCryptFileKey::from_parts(*key, header.file_salt, header.chunk_size)?;

    let chunk = header.chunk_size as u64;
    let chunks = len.div_ceil(chunk).max(1);
    let mut buf = vec![0u8; header.chunk_size as usize + PRISM_CRYPT_TAG_LEN];
    let mut left = len;
    for idx in 0..chunks {
        let n = left.min(chunk) as usize + PRISM_CRYPT_TAG_LEN;
        input
            .read_exact(&mut buf[..n])
            .context("file is truncated")?;
        let pt = decrypt_chunk(&fk, &header, idx, idx + 1 == chunks, &buf[..n])
            .map_err(|_| anyhow!("the file is damaged (chunk {idx} failed authentication)"))?;
        output.write_all(&pt)?;
        left -= (n - PRISM_CRYPT_TAG_LEN) as u64;
    }
    let mut extra = [0u8; 1];
    if input.read(&mut extra)? != 0 {
        bail!("the file has trailing data after its last chunk");
    }
    output.flush()?;
    Ok(len)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roundtrip(len: usize) {
        let data: Vec<u8> = (0..len).map(|i| (i * 31 % 251) as u8).collect();
        let mut sealed = Vec::new();
        seal(&data[..], len as u64, &mut sealed, "pw", SealKind::Backup, KdfParams::fast()).unwrap();
        let mut out = Vec::new();
        unseal(&sealed[..], &mut out, "pw", SealKind::Backup).unwrap();
        assert_eq!(out, data);
    }

    #[test]
    fn roundtrips_across_chunk_boundaries() {
        for len in [0, 1, CHUNK as usize - 1, CHUNK as usize, CHUNK as usize + 1, 3 * CHUNK as usize + 7] {
            roundtrip(len);
        }
    }

    #[test]
    fn wrong_passphrase_kind_and_tampering_fail_cleanly() {
        let data = vec![7u8; 5000];
        let mut sealed = Vec::new();
        seal(&data[..], 5000, &mut sealed, "right", SealKind::Key, KdfParams::fast()).unwrap();

        let err = unseal(&sealed[..], Vec::new(), "wrong", SealKind::Key).unwrap_err();
        assert_eq!(err.to_string(), "wrong passphrase, or the file is damaged");

        let err = unseal(&sealed[..], Vec::new(), "right", SealKind::Backup).unwrap_err();
        assert!(err.to_string().contains("key escrow file, not a Prism backup"), "{err}");

        let mut flipped = sealed.clone();
        let last = flipped.len() - 20;
        flipped[last] ^= 1;
        assert!(unseal(&flipped[..], Vec::new(), "right", SealKind::Key).is_err());

        let truncated = &sealed[..sealed.len() - 1];
        assert!(unseal(truncated, Vec::new(), "right", SealKind::Key).is_err());

        let mut longer = sealed.clone();
        longer.push(0);
        assert!(unseal(&longer[..], Vec::new(), "right", SealKind::Key).is_err());

        let mut kdf_tamper = sealed.clone();
        kdf_tamper[16] ^= 1; // t_cost
        assert!(unseal(&kdf_tamper[..], Vec::new(), "right", SealKind::Key).is_err());
    }
}
