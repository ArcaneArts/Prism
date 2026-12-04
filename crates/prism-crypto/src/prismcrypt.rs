use std::ops::Range;

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Key, Nonce};
use hmac::{Hmac, Mac};
use prism_core::{CipherSuite, PrismError, Result};
use rand::RngCore;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use zeroize::{Zeroize, ZeroizeOnDrop};

type HmacSha256 = Hmac<Sha256>;

pub const PRISM_CRYPT_MAGIC: &[u8; 8] = b"PRSMENC1";
pub const PRISM_CRYPT_VERSION: u8 = 0x01;
pub const PRISM_CRYPT_HEADER_LEN: usize = 64;
pub const PRISM_CRYPT_TAG_LEN: usize = 16;
pub const PRISM_CRYPT_DEFAULT_CHUNK_SIZE: u32 = 65_536;
const NONCE_DOMAIN: &[u8] = b"prismcrypt-v1-nonce";

/// Per-file unique AES-256-GCM key & salt for an encrypted S3 object.
#[derive(Clone, Zeroize, ZeroizeOnDrop)]
pub struct PrismCryptFileKey {
    pub key: [u8; 32],
    pub salt: [u8; 32],
    pub chunk_size: u32,
}

impl PrismCryptFileKey {
    pub fn generate(chunk_size: u32) -> Result<Self> {
        if chunk_size == 0 {
            return Err(PrismError::Crypto("chunk_size must be > 0".into()));
        }
        let mut key = [0u8; 32];
        let mut salt = [0u8; 32];
        rand::rngs::OsRng.fill_bytes(&mut key);
        rand::rngs::OsRng.fill_bytes(&mut salt);
        Ok(Self {
            key,
            salt,
            chunk_size,
        })
    }

    pub fn from_parts(key: [u8; 32], salt: [u8; 32], chunk_size: u32) -> Result<Self> {
        if chunk_size == 0 {
            return Err(PrismError::Crypto("chunk_size must be > 0".into()));
        }
        Ok(Self {
            key,
            salt,
            chunk_size,
        })
    }

    pub fn header(&self) -> PrismCryptHeader {
        PrismCryptHeader::build(self)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrismCryptHeader {
    pub raw: [u8; PRISM_CRYPT_HEADER_LEN],
    pub cipher_suite: CipherSuite,
    pub chunk_size: u32,
    pub file_salt: [u8; 32],
}

impl PrismCryptHeader {
    pub fn build(file_key: &PrismCryptFileKey) -> Self {
        let mut raw = [0u8; PRISM_CRYPT_HEADER_LEN];
        raw[0..8].copy_from_slice(PRISM_CRYPT_MAGIC);
        raw[8] = PRISM_CRYPT_VERSION;
        raw[9] = CipherSuite::Aes256GcmV1.code();
        raw[10..14].copy_from_slice(&file_key.chunk_size.to_le_bytes());
        raw[14..16].copy_from_slice(&0u16.to_le_bytes());
        raw[16..48].copy_from_slice(&file_key.salt);

        let mac = compute_header_mac(&file_key.key, &raw[0..48]);
        raw[48..64].copy_from_slice(&mac);

        Self {
            raw,
            cipher_suite: CipherSuite::Aes256GcmV1,
            chunk_size: file_key.chunk_size,
            file_salt: file_key.salt,
        }
    }

    pub fn parse_and_verify(raw_slice: &[u8], file_key: &[u8; 32]) -> Result<Self> {
        if raw_slice.len() != PRISM_CRYPT_HEADER_LEN {
            return Err(PrismError::Crypto(
                "invalid PrismCrypt header length".into(),
            ));
        }
        let mut raw = [0u8; PRISM_CRYPT_HEADER_LEN];
        raw.copy_from_slice(raw_slice);

        if &raw[0..8] != PRISM_CRYPT_MAGIC {
            return Err(PrismError::Crypto("invalid PrismCrypt magic".into()));
        }
        if raw[8] != PRISM_CRYPT_VERSION {
            return Err(PrismError::Crypto(format!(
                "unsupported PrismCrypt version: {}",
                raw[8]
            )));
        }
        let cipher_suite = CipherSuite::from_code(raw[9])
            .ok_or_else(|| PrismError::Crypto(format!("unsupported cipher suite: {}", raw[9])))?;
        let chunk_size = u32::from_le_bytes(raw[10..14].try_into().unwrap());
        if chunk_size == 0 {
            return Err(PrismError::Crypto(
                "invalid zero chunk_size in header".into(),
            ));
        }
        let mut file_salt = [0u8; 32];
        file_salt.copy_from_slice(&raw[16..48]);

        let expected_mac = compute_header_mac(file_key, &raw[0..48]);
        let mac_ok: bool = expected_mac.ct_eq(&raw[48..64]).into();
        if !mac_ok {
            return Err(PrismError::Crypto(
                "PrismCrypt header MAC verification failed".into(),
            ));
        }

        Ok(Self {
            raw,
            cipher_suite,
            chunk_size,
            file_salt,
        })
    }
}

fn compute_header_mac(file_key: &[u8; 32], header_prefix_48: &[u8]) -> [u8; 16] {
    let mut mac = <HmacSha256 as Mac>::new_from_slice(file_key).expect("HMAC accepts 32-byte key");
    mac.update(header_prefix_48);
    let full = mac.finalize().into_bytes();
    let mut out = [0u8; 16];
    out.copy_from_slice(&full[0..16]);
    out
}

/// Derives a unique 12-byte AES-GCM nonce for `(file_salt, chunk_index)` using SHA-256
/// (100% natively compatible with browser WebCrypto `crypto.subtle.digest("SHA-256", ...)`).
pub fn derive_chunk_nonce(file_salt: &[u8; 32], chunk_index: u64) -> [u8; 12] {
    let mut hasher = Sha256::new();
    hasher.update(NONCE_DOMAIN);
    hasher.update(file_salt);
    hasher.update(chunk_index.to_le_bytes());
    let digest = hasher.finalize();
    let mut nonce = [0u8; 12];
    nonce.copy_from_slice(&digest[0..12]);
    nonce
}

fn build_chunk_aad(
    header_raw: &[u8; PRISM_CRYPT_HEADER_LEN],
    chunk_index: u64,
    is_final: bool,
) -> [u8; 73] {
    let mut aad = [0u8; PRISM_CRYPT_HEADER_LEN + 8 + 1];
    aad[0..64].copy_from_slice(header_raw);
    aad[64..72].copy_from_slice(&chunk_index.to_le_bytes());
    aad[72] = u8::from(is_final);
    aad
}

pub fn encrypt_chunk(
    file_key: &PrismCryptFileKey,
    header: &PrismCryptHeader,
    chunk_index: u64,
    is_final: bool,
    plaintext: &[u8],
) -> Result<Vec<u8>> {
    if plaintext.len() > file_key.chunk_size as usize {
        return Err(PrismError::Crypto(
            "plaintext chunk exceeds configured chunk_size".into(),
        ));
    }
    let cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(&file_key.key));
    let nonce_bytes = derive_chunk_nonce(&file_key.salt, chunk_index);
    let aad = build_chunk_aad(&header.raw, chunk_index, is_final);
    cipher
        .encrypt(
            Nonce::from_slice(&nonce_bytes),
            Payload {
                msg: plaintext,
                aad: &aad,
            },
        )
        .map_err(|e| PrismError::Crypto(format!("AES-256-GCM encrypt failed: {e}")))
}

pub fn decrypt_chunk(
    file_key: &PrismCryptFileKey,
    header: &PrismCryptHeader,
    chunk_index: u64,
    is_final: bool,
    ciphertext_with_tag: &[u8],
) -> Result<Vec<u8>> {
    if ciphertext_with_tag.len() < PRISM_CRYPT_TAG_LEN {
        return Err(PrismError::Crypto(
            "ciphertext chunk shorter than auth tag".into(),
        ));
    }
    let cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(&file_key.key));
    let nonce_bytes = derive_chunk_nonce(&file_key.salt, chunk_index);
    let aad = build_chunk_aad(&header.raw, chunk_index, is_final);
    cipher
        .decrypt(
            Nonce::from_slice(&nonce_bytes),
            Payload {
                msg: ciphertext_with_tag,
                aad: &aad,
            },
        )
        .map_err(|_| {
            PrismError::Crypto(format!(
                "AES-256-GCM authentication failed at chunk {chunk_index}"
            ))
        })
}

/// Computes exact ciphertext byte length for a plaintext file of `plaintext_size` bytes.
pub fn ciphertext_size_for_plaintext(plaintext_size: u64, chunk_size: u32) -> u64 {
    let h = PRISM_CRYPT_HEADER_LEN as u64;
    let t = PRISM_CRYPT_TAG_LEN as u64;
    let p = chunk_size as u64;
    if plaintext_size == 0 {
        h + t
    } else {
        let chunks = plaintext_size.div_ceil(p);
        h + plaintext_size + chunks * t
    }
}

/// Computes exact plaintext byte length from an encrypted object's ciphertext size in O(1).
pub fn plaintext_size_for_ciphertext(ciphertext_size: u64, chunk_size: u32) -> Result<u64> {
    let h = PRISM_CRYPT_HEADER_LEN as u64;
    let t = PRISM_CRYPT_TAG_LEN as u64;
    let stride = chunk_size as u64 + t;
    if ciphertext_size < h + t {
        return Err(PrismError::Crypto(
            "ciphertext file too short to contain header and final chunk tag".into(),
        ));
    }
    let body = ciphertext_size - h;
    let rem = body % stride;
    if rem != 0 && rem < t {
        return Err(PrismError::Crypto(
            "corrupt ciphertext size: partial trailing chunk smaller than auth tag".into(),
        ));
    }
    let chunks = body.div_ceil(stride);
    Ok(body - chunks * t)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CiphertextRangePlan {
    pub first_chunk: u64,
    pub last_chunk: u64,
    pub total_chunks: u64,
    pub ciphertext_range: Range<u64>,
    pub leading_plaintext_offset: usize,
    pub expected_plaintext_len: usize,
}

/// Maps a plaintext byte range `[start, end)` to the exact chunk-aligned ciphertext byte range.
pub fn map_plaintext_range_to_ciphertext(
    plaintext_range: Range<u64>,
    chunk_size: u32,
    ciphertext_size: u64,
) -> Result<CiphertextRangePlan> {
    let plaintext_total = plaintext_size_for_ciphertext(ciphertext_size, chunk_size)?;
    if plaintext_range.start > plaintext_range.end || plaintext_range.end > plaintext_total {
        return Err(PrismError::BadRequest(format!(
            "requested range {:?} exceeds plaintext length {plaintext_total}",
            plaintext_range
        )));
    }
    let h = PRISM_CRYPT_HEADER_LEN as u64;
    let p = chunk_size as u64;
    let stride = p + PRISM_CRYPT_TAG_LEN as u64;
    let total_chunks = (ciphertext_size - h).div_ceil(stride);

    if plaintext_range.start == plaintext_range.end {
        return Ok(CiphertextRangePlan {
            first_chunk: 0,
            last_chunk: 0,
            total_chunks,
            ciphertext_range: h..h,
            leading_plaintext_offset: 0,
            expected_plaintext_len: 0,
        });
    }

    let first_chunk = plaintext_range.start / p;
    let last_chunk = (plaintext_range.end - 1) / p;
    let ct_start = h + first_chunk * stride;
    let ct_end = ciphertext_size.min(h + (last_chunk + 1) * stride);
    let leading_plaintext_offset = (plaintext_range.start - first_chunk * p) as usize;
    let expected_plaintext_len = (plaintext_range.end - plaintext_range.start) as usize;

    Ok(CiphertextRangePlan {
        first_chunk,
        last_chunk,
        total_chunks,
        ciphertext_range: ct_start..ct_end,
        leading_plaintext_offset,
        expected_plaintext_len,
    })
}

/// Encrypts an entire byte slice into `PrismCrypt v1` format.
pub fn encrypt_all(file_key: &PrismCryptFileKey, plaintext: &[u8]) -> Result<Vec<u8>> {
    let header = file_key.header();
    let expected_len = ciphertext_size_for_plaintext(plaintext.len() as u64, file_key.chunk_size);
    let mut out = Vec::with_capacity(expected_len as usize);
    out.extend_from_slice(&header.raw);

    if plaintext.is_empty() {
        let ct = encrypt_chunk(file_key, &header, 0, true, &[])?;
        out.extend_from_slice(&ct);
        return Ok(out);
    }

    let chunk_size = file_key.chunk_size as usize;
    let total_chunks = plaintext.len().div_ceil(chunk_size);
    for (idx, chunk) in plaintext.chunks(chunk_size).enumerate() {
        let is_final = idx + 1 == total_chunks;
        let ct = encrypt_chunk(file_key, &header, idx as u64, is_final, chunk)?;
        out.extend_from_slice(&ct);
    }
    Ok(out)
}

/// Decrypts an entire `PrismCrypt v1` buffer.
pub fn decrypt_all(file_key: &PrismCryptFileKey, ciphertext: &[u8]) -> Result<Vec<u8>> {
    if ciphertext.len() < PRISM_CRYPT_HEADER_LEN + PRISM_CRYPT_TAG_LEN {
        return Err(PrismError::Crypto("ciphertext buffer too short".into()));
    }
    let header =
        PrismCryptHeader::parse_and_verify(&ciphertext[0..PRISM_CRYPT_HEADER_LEN], &file_key.key)?;
    let plaintext_len = plaintext_size_for_ciphertext(ciphertext.len() as u64, header.chunk_size)?;
    if plaintext_len == 0 {
        // Still authenticate the empty final chunk!
        let _ = decrypt_chunk(
            file_key,
            &header,
            0,
            true,
            &ciphertext[PRISM_CRYPT_HEADER_LEN..],
        )?;
        return Ok(Vec::new());
    }
    let plan = map_plaintext_range_to_ciphertext(
        0..plaintext_len,
        header.chunk_size,
        ciphertext.len() as u64,
    )?;
    let body_slice =
        &ciphertext[plan.ciphertext_range.start as usize..plan.ciphertext_range.end as usize];
    decrypt_range_from_slice(file_key, &header, &plan, body_slice)
}

/// Decrypts the chunk-aligned `ciphertext_chunks` fetched according to `plan` and returns
/// the exact requested plaintext byte slice.
pub fn decrypt_range_from_slice(
    file_key: &PrismCryptFileKey,
    header: &PrismCryptHeader,
    plan: &CiphertextRangePlan,
    ciphertext_chunks: &[u8],
) -> Result<Vec<u8>> {
    if plan.expected_plaintext_len == 0 {
        return Ok(Vec::new());
    }
    let expected_ct_len = (plan.ciphertext_range.end - plan.ciphertext_range.start) as usize;
    if ciphertext_chunks.len() != expected_ct_len {
        return Err(PrismError::Crypto(format!(
            "ciphertext slice length mismatch: got {}, expected {expected_ct_len}",
            ciphertext_chunks.len()
        )));
    }
    let stride = header.chunk_size as usize + PRISM_CRYPT_TAG_LEN;
    let mut assembled =
        Vec::with_capacity(plan.expected_plaintext_len + header.chunk_size as usize);

    let mut offset = 0usize;
    for chunk_idx in plan.first_chunk..=plan.last_chunk {
        let is_final = chunk_idx + 1 == plan.total_chunks;
        let remaining = ciphertext_chunks.len() - offset;
        let this_ct_len = if is_final {
            remaining
        } else {
            stride.min(remaining)
        };
        let ct_chunk = &ciphertext_chunks[offset..offset + this_ct_len];
        let pt = decrypt_chunk(file_key, header, chunk_idx, is_final, ct_chunk)?;
        assembled.extend_from_slice(&pt);
        offset += this_ct_len;
    }

    let start = plan.leading_plaintext_offset;
    let end = start + plan.expected_plaintext_len;
    if end > assembled.len() {
        return Err(PrismError::Crypto(
            "decrypted chunk assembly shorter than requested range".into(),
        ));
    }
    Ok(assembled[start..end].to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn boundary_sizes_roundtrip_and_tamper_detection() {
        let chunk_size = 1024;
        for size in [0usize, 1, 15, 16, 1023, 1024, 1025, 2048, 4099] {
            let fk = PrismCryptFileKey::generate(chunk_size).unwrap();
            let plain: Vec<u8> = (0..size)
                .map(|i| (i.wrapping_mul(31) % 251) as u8)
                .collect();
            let enc = encrypt_all(&fk, &plain).unwrap();
            assert_eq!(
                enc.len() as u64,
                ciphertext_size_for_plaintext(size as u64, chunk_size)
            );
            assert_eq!(
                plaintext_size_for_ciphertext(enc.len() as u64, chunk_size).unwrap(),
                size as u64
            );
            let dec = decrypt_all(&fk, &enc).unwrap();
            assert_eq!(dec, plain);

            // Flip a byte in header -> fail
            let mut bad_hdr = enc.clone();
            bad_hdr[10] ^= 0x01;
            assert!(decrypt_all(&fk, &bad_hdr).is_err());

            // Flip a byte in ciphertext/tag -> fail
            let mut bad_body = enc.clone();
            let last = bad_body.len() - 1;
            bad_body[last] ^= 0x80;
            assert!(decrypt_all(&fk, &bad_body).is_err());

            // Truncate final chunk -> fail
            if size > chunk_size as usize {
                let truncated =
                    &enc[..PRISM_CRYPT_HEADER_LEN + chunk_size as usize + PRISM_CRYPT_TAG_LEN];
                assert!(decrypt_all(&fk, truncated).is_err());
            }
        }
    }

    #[test]
    fn chunk_swap_is_rejected() {
        let fk = PrismCryptFileKey::generate(64).unwrap();
        let plain = vec![42u8; 160]; // 3 chunks
        let mut enc = encrypt_all(&fk, &plain).unwrap();
        let stride = 64 + PRISM_CRYPT_TAG_LEN;
        let c0 = enc[PRISM_CRYPT_HEADER_LEN..PRISM_CRYPT_HEADER_LEN + stride].to_vec();
        let c1 = enc[PRISM_CRYPT_HEADER_LEN + stride..PRISM_CRYPT_HEADER_LEN + 2 * stride].to_vec();
        enc[PRISM_CRYPT_HEADER_LEN..PRISM_CRYPT_HEADER_LEN + stride].copy_from_slice(&c1);
        enc[PRISM_CRYPT_HEADER_LEN + stride..PRISM_CRYPT_HEADER_LEN + 2 * stride]
            .copy_from_slice(&c0);
        assert!(decrypt_all(&fk, &enc).is_err());
    }

    proptest! {
        #[test]
        fn random_access_seek_matches_plaintext_slice(
            plain in proptest::collection::vec(any::<u8>(), 0..10_000),
            chunk_size in prop_oneof![Just(64u32), Just(257u32), Just(1024u32), Just(4096u32)],
            raw_a in 0usize..10_000,
            raw_b in 0usize..10_000,
        ) {
            let fk = PrismCryptFileKey::generate(chunk_size).unwrap();
            let enc = encrypt_all(&fk, &plain).unwrap();
            let header = PrismCryptHeader::parse_and_verify(&enc[0..PRISM_CRYPT_HEADER_LEN], &fk.key).unwrap();

            let len = plain.len();
            let (start, end) = if len == 0 {
                (0usize, 0usize)
            } else {
                let a = raw_a % (len + 1);
                let b = raw_b % (len + 1);
                if a <= b { (a, b) } else { (b, a) }
            };

            let plan = map_plaintext_range_to_ciphertext(
                start as u64..end as u64,
                chunk_size,
                enc.len() as u64,
            ).unwrap();
            let slice = &enc[plan.ciphertext_range.start as usize..plan.ciphertext_range.end as usize];
            let decrypted = decrypt_range_from_slice(&fk, &header, &plan, slice).unwrap();
            prop_assert_eq!(decrypted, &plain[start..end]);
        }
    }
}
