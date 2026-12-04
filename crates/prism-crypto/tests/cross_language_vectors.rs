//! Cross-language `PrismCrypt v1` test vectors.
//!
//! The Rust implementation is the reference. This test regenerates the vectors in memory and
//! asserts they match `packages/mobile-native/test-vectors/prismcrypt_v1_vectors.json`
//! byte-for-byte, so the Swift (iOS) and Kotlin (Android) native decryptors are always verified
//! against what Rust actually produces.
//!
//! Regenerate after an intentional format change with:
//! `PRISM_REGEN_VECTORS=1 cargo test -p prism-crypto --test cross_language_vectors`

use std::path::PathBuf;

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use prism_crypto::{
    ciphertext_size_for_plaintext, decrypt_all, decrypt_range_from_slice, derive_chunk_nonce,
    encrypt_all, map_plaintext_range_to_ciphertext, PrismCryptFileKey, PrismCryptHeader,
    PRISM_CRYPT_HEADER_LEN,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

/// Deterministic plaintext pattern shared with the Swift and Kotlin test suites:
/// `byte[i] = (i * 31 + 7) mod 251`.
fn pattern_plaintext(len: usize) -> Vec<u8> {
    (0..len).map(|i| ((i * 31 + 7) % 251) as u8).collect()
}

fn vector_key(seed: u8) -> [u8; 32] {
    std::array::from_fn(|i| seed.wrapping_add(i as u8))
}

fn vector_salt(seed: u8) -> [u8; 32] {
    std::array::from_fn(|i| seed.wrapping_mul(3).wrapping_add((i as u8).wrapping_mul(7)))
}

fn build_vector(name: &str, seed: u8, chunk_size: u32, plaintext_len: usize) -> Value {
    let key = vector_key(seed);
    let salt = vector_salt(seed);
    let fk = PrismCryptFileKey::from_parts(key, salt, chunk_size).unwrap();
    let plaintext = pattern_plaintext(plaintext_len);
    let ciphertext = encrypt_all(&fk, &plaintext).unwrap();
    assert_eq!(
        ciphertext.len() as u64,
        ciphertext_size_for_plaintext(plaintext_len as u64, chunk_size)
    );
    assert_eq!(decrypt_all(&fk, &ciphertext).unwrap(), plaintext);

    let header =
        PrismCryptHeader::parse_and_verify(&ciphertext[..PRISM_CRYPT_HEADER_LEN], &fk.key).unwrap();
    let total_chunks = if plaintext_len == 0 {
        1
    } else {
        plaintext_len.div_ceil(chunk_size as usize) as u64
    };
    let nonces: Vec<Value> = (0..total_chunks.min(4))
        .map(|idx| json!({ "chunk_index": idx, "nonce_hex": hex::encode(derive_chunk_nonce(&salt, idx)) }))
        .collect();

    let mut ranges = Vec::new();
    if plaintext_len > 0 {
        let p = plaintext_len as u64;
        let c = chunk_size as u64;
        let mut candidates = vec![
            (0, 1),
            (0, p),
            (p - 1, p),
            (p / 3, (2 * p / 3).max(p / 3 + 1)),
        ];
        if p > c {
            candidates.push((c - 1, c + 1));
            candidates.push((c, p));
        }
        candidates.sort_unstable();
        candidates.dedup();
        for (start, end) in candidates {
            let plan =
                map_plaintext_range_to_ciphertext(start..end, chunk_size, ciphertext.len() as u64)
                    .unwrap();
            let slice = &ciphertext
                [plan.ciphertext_range.start as usize..plan.ciphertext_range.end as usize];
            let decrypted = decrypt_range_from_slice(&fk, &header, &plan, slice).unwrap();
            assert_eq!(decrypted, &plaintext[start as usize..end as usize]);
            ranges.push(json!({
                "plaintext_start": start,
                "plaintext_end": end,
                "first_chunk": plan.first_chunk,
                "last_chunk": plan.last_chunk,
                "total_chunks": plan.total_chunks,
                "ciphertext_start": plan.ciphertext_range.start,
                "ciphertext_end": plan.ciphertext_range.end,
                "leading_plaintext_offset": plan.leading_plaintext_offset,
            }));
        }
    }

    json!({
        "name": name,
        "chunk_size": chunk_size,
        "key_b64": STANDARD.encode(key),
        "salt_b64": STANDARD.encode(salt),
        "plaintext_size": plaintext_len,
        "plaintext_sha256_hex": hex::encode(Sha256::digest(&plaintext)),
        "ciphertext_size": ciphertext.len(),
        "ciphertext_sha256_hex": hex::encode(Sha256::digest(&ciphertext)),
        "header_hex": hex::encode(header.raw),
        "nonces": nonces,
        "ranges": ranges,
        "ciphertext_b64": STANDARD.encode(&ciphertext),
    })
}

fn generate_vectors() -> Value {
    json!({
        "format": "PrismCrypt v1",
        "generator": "crates/prism-crypto/tests/cross_language_vectors.rs",
        "plaintext_pattern": "byte[i] = (i * 31 + 7) mod 251",
        "vectors": [
            build_vector("empty_file", 1, 1024, 0),
            build_vector("single_byte", 2, 1024, 1),
            build_vector("exact_one_chunk", 3, 1024, 1024),
            build_vector("one_chunk_plus_one", 4, 1024, 1025),
            build_vector("multi_chunk_partial_tail", 5, 1024, 5000),
            build_vector("odd_chunk_size", 6, 257, 3000),
            build_vector("default_chunk_two_chunks", 7, 65_536, 70_000),
        ],
    })
}

fn vectors_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../packages/mobile-native/test-vectors/prismcrypt_v1_vectors.json")
}

#[test]
fn committed_cross_language_vectors_match_rust_reference() {
    let generated = serde_json::to_string_pretty(&generate_vectors()).unwrap() + "\n";
    let path = vectors_path();
    if std::env::var_os("PRISM_REGEN_VECTORS").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, &generated).unwrap();
    }
    let committed = std::fs::read_to_string(&path).unwrap_or_else(|e| {
        panic!(
            "missing {} ({e}); regenerate with PRISM_REGEN_VECTORS=1",
            path.display()
        )
    });
    assert!(
        committed == generated,
        "cross-language PrismCrypt vectors are stale; regenerate with PRISM_REGEN_VECTORS=1"
    );
}
