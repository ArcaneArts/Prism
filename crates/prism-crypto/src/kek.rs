use std::fs;
use std::path::Path;

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Key, Nonce};
use prism_core::{PrismError, Result};
use rand::RngCore;
use zeroize::{Zeroize, ZeroizeOnDrop};

use crate::prismcrypt::PrismCryptFileKey;

const WRAP_NONCE_LEN: usize = 12;

/// Worker Master Key (KEK) used to encrypt sensitive material at rest in PostgreSQL:
/// per-file S3 encryption keys, S3 credentials, worker Ed25519 secret key, and TMDB keys.
#[derive(Clone, Zeroize, ZeroizeOnDrop)]
pub struct KeyWrapper {
    key: [u8; 32],
}

impl KeyWrapper {
    pub fn generate() -> Self {
        let mut key = [0u8; 32];
        rand::rngs::OsRng.fill_bytes(&mut key);
        Self { key }
    }

    pub fn from_bytes(key: [u8; 32]) -> Self {
        Self { key }
    }

    pub fn from_hex(hex_str: &str) -> Result<Self> {
        let raw = hex::decode(hex_str.trim())
            .map_err(|e| PrismError::Crypto(format!("invalid master key hex: {e}")))?;
        let key: [u8; 32] = raw
            .try_into()
            .map_err(|_| PrismError::Crypto("master key must be exactly 32 bytes".into()))?;
        Ok(Self { key })
    }

    /// Loads or creates a persistent master key file inside `data_dir/master.key`.
    pub fn load_or_create(data_dir: &Path, explicit_hex: Option<&str>) -> Result<Self> {
        if let Some(h) = explicit_hex {
            return Self::from_hex(h);
        }
        fs::create_dir_all(data_dir)
            .map_err(|e| PrismError::Crypto(format!("failed to create data_dir: {e}")))?;
        let key_path = data_dir.join("master.key");
        if key_path.exists() {
            let content = fs::read_to_string(&key_path)
                .map_err(|e| PrismError::Crypto(format!("failed to read master.key: {e}")))?;
            Self::from_hex(&content)
        } else {
            let wrapper = Self::generate();
            let encoded = hex::encode(wrapper.key);
            fs::write(&key_path, &encoded)
                .map_err(|e| PrismError::Crypto(format!("failed to write master.key: {e}")))?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = fs::set_permissions(&key_path, fs::Permissions::from_mode(0o600));
            }
            Ok(wrapper)
        }
    }

    /// Encrypts plaintext using AES-256-GCM with random 12-byte nonce prepended.
    /// The same key and salt each time for the same `context`, which has to change whenever the
    /// content it seals does.
    pub fn derive_file_key(&self, context: &[u8], chunk_size: u32) -> Result<PrismCryptFileKey> {
        let derive = |purpose: &str| {
            let mut hasher = blake3::Hasher::new_derive_key(purpose);
            hasher.update(&self.key);
            hasher.update(context);
            *hasher.finalize().as_bytes()
        };
        PrismCryptFileKey::from_parts(
            derive("prism 2026-12-26 sealed download key"),
            derive("prism 2026-12-26 sealed download salt"),
            chunk_size,
        )
    }

    pub fn wrap(&self, plaintext: &[u8]) -> Result<Vec<u8>> {
        let cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(&self.key));
        let mut nonce_bytes = [0u8; WRAP_NONCE_LEN];
        rand::rngs::OsRng.fill_bytes(&mut nonce_bytes);
        let nonce = Nonce::from_slice(&nonce_bytes);
        let ciphertext = cipher
            .encrypt(nonce, plaintext)
            .map_err(|e| PrismError::Crypto(format!("key wrap failed: {e}")))?;
        let mut out = Vec::with_capacity(WRAP_NONCE_LEN + ciphertext.len());
        out.extend_from_slice(&nonce_bytes);
        out.extend_from_slice(&ciphertext);
        Ok(out)
    }

    /// Decrypts a blob produced by `wrap`.
    pub fn unwrap(&self, blob: &[u8]) -> Result<Vec<u8>> {
        if blob.len() < WRAP_NONCE_LEN + 16 {
            return Err(PrismError::Crypto("wrapped key blob too short".into()));
        }
        let (nonce_bytes, ciphertext) = blob.split_at(WRAP_NONCE_LEN);
        let cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(&self.key));
        cipher
            .decrypt(Nonce::from_slice(nonce_bytes), ciphertext)
            .map_err(|_| PrismError::Crypto("key unwrap authentication failed".into()))
    }
}

#[cfg(test)]
mod tests {
    use super::KeyWrapper;

    #[test]
    fn wrap_and_unwrap_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let kw1 = KeyWrapper::load_or_create(dir.path(), None).unwrap();
        let kw2 = KeyWrapper::load_or_create(dir.path(), None).unwrap();
        let blob = kw1.wrap(b"super-secret-s3-key").unwrap();
        assert_eq!(kw2.unwrap(&blob).unwrap(), b"super-secret-s3-key");

        let mut tampered = blob.clone();
        tampered[20] ^= 0xff;
        assert!(kw2.unwrap(&tampered).is_err());
    }
}
