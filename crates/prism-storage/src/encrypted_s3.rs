use std::ops::Range;
use std::time::Duration;

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use bytes::Bytes;
use prism_core::{CipherSuite, RelPath, Result};
use prism_crypto::{
    decrypt_range_from_slice, encrypt_all, map_plaintext_range_to_ciphertext,
    plaintext_size_for_ciphertext, PrismCryptFileKey, PrismCryptHeader, PRISM_CRYPT_HEADER_LEN,
};
use url::Url;
use uuid::Uuid;

use crate::driver::{ObjectMeta, PresignHeaders, StorageDriver};
use crate::s3::S3Driver;

/// Presigned direct S3 URL paired with the per-file AES-256-GCM decryption metadata
/// so clients can stream and decrypt directly from S3 with zero worker media bandwidth.
#[derive(Debug, Clone)]
pub struct EncryptedPresignedGet {
    pub url: Url,
    pub source_object_id: Uuid,
    pub cipher_suite: CipherSuite,
    pub chunk_size_bytes: u32,
    pub plaintext_size_bytes: u64,
    pub ciphertext_size_bytes: u64,
    pub file_salt_b64: String,
    pub file_key_b64: String,
}

/// Composable anti-scanning encrypted S3 layer using `PrismCrypt v1` per-file AES-256-GCM keys.
#[derive(Debug, Clone)]
pub struct EncryptedS3Driver {
    inner: S3Driver,
}

impl EncryptedS3Driver {
    pub fn new(inner: S3Driver) -> Self {
        Self { inner }
    }

    pub fn inner(&self) -> &S3Driver {
        &self.inner
    }

    /// Encrypts `plaintext` with `file_key` and stores the encrypted blob into S3.
    pub async fn put_encrypted_bytes(
        &self,
        storage_key: &RelPath,
        file_key: &PrismCryptFileKey,
        plaintext: &[u8],
    ) -> Result<ObjectMeta> {
        let encrypted = encrypt_all(file_key, plaintext)?;
        self.inner.put_bytes(storage_key, Bytes::from(encrypted)).await
    }

    /// Performs O(1) random-access decrypted range read directly from an encrypted S3 object.
    /// Used when the worker needs to transcode or probe an encrypted S3 media file.
    pub async fn read_decrypted_range(
        &self,
        storage_key: &RelPath,
        file_key: &PrismCryptFileKey,
        ciphertext_size: u64,
        plaintext_range: Range<u64>,
    ) -> Result<Bytes> {
        if plaintext_range.start == plaintext_range.end {
            return Ok(Bytes::new());
        }
        let header_bytes = self
            .inner
            .read_range(storage_key, 0..PRISM_CRYPT_HEADER_LEN as u64)
            .await?;
        let header = PrismCryptHeader::parse_and_verify(&header_bytes, &file_key.key)?;
        let plan = map_plaintext_range_to_ciphertext(
            plaintext_range,
            header.chunk_size,
            ciphertext_size,
        )?;
        let ct_slice = self
            .inner
            .read_range(storage_key, plan.ciphertext_range.clone())
            .await?;
        let plain = decrypt_range_from_slice(file_key, &header, &plan, &ct_slice)?;
        Ok(Bytes::from(plain))
    }

    /// Generates a direct S3 Presigned GET URL + per-file key bundle for client-side decryption.
    pub async fn presign_direct_encrypted(
        &self,
        source_object_id: Uuid,
        storage_key: &RelPath,
        file_key: &PrismCryptFileKey,
        ciphertext_size: u64,
        ttl: Duration,
    ) -> Result<EncryptedPresignedGet> {
        let plaintext_size = plaintext_size_for_ciphertext(ciphertext_size, file_key.chunk_size)?;
        let url = self
            .inner
            .presign_get(
                storage_key,
                ttl,
                PresignHeaders {
                    content_type: Some("application/octet-stream".to_string()),
                    content_disposition: None,
                },
            )
            .await?
            .expect("S3Driver always supports presign_get");

        Ok(EncryptedPresignedGet {
            url,
            source_object_id,
            cipher_suite: CipherSuite::Aes256GcmV1,
            chunk_size_bytes: file_key.chunk_size,
            plaintext_size_bytes: plaintext_size,
            ciphertext_size_bytes: ciphertext_size,
            file_salt_b64: STANDARD.encode(file_key.salt),
            file_key_b64: STANDARD.encode(file_key.key),
        })
    }
}
