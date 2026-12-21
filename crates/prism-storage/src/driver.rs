use std::ops::Range;
use std::time::Duration;

use async_trait::async_trait;
use bytes::Bytes;
use chrono::{DateTime, Utc};
use prism_core::{RelPath, Result};
use serde::{Deserialize, Serialize};
use url::Url;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ObjectMeta {
    pub relative_path: RelPath,
    pub size_bytes: u64,
    pub etag_or_mtime: Option<String>,
    pub last_modified: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DirEntry {
    pub name: String,
    pub relative_path: String,
    pub is_dir: bool,
    pub size_bytes: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UploadHandle {
    pub upload_id: String,
    pub relative_path: RelPath,
    pub backend_handle: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PartReceipt {
    pub part_number: u32,
    pub etag: String,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, Default)]
pub struct PresignHeaders {
    pub content_type: Option<String>,
    pub content_disposition: Option<String>,
}

#[derive(Debug, Clone, Copy)]
pub struct StorageCapabilities {
    pub supports_watch: bool,
    pub supports_presign_get: bool,
    pub supports_presign_put: bool,
    pub is_encrypted_s3: bool,
}

#[async_trait]
pub trait StorageDriver: Send + Sync {
    async fn stat(&self, rel_path: &RelPath) -> Result<ObjectMeta>;
    async fn list_prefix(&self, prefix: &RelPath) -> Result<Vec<ObjectMeta>>;
    async fn list_dir(&self, prefix: &RelPath) -> Result<Vec<DirEntry>>;
    async fn read_range(&self, rel_path: &RelPath, range: Range<u64>) -> Result<Bytes>;
    async fn put_bytes(&self, rel_path: &RelPath, data: Bytes) -> Result<ObjectMeta>;
    async fn presign_get(
        &self,
        rel_path: &RelPath,
        expires_at: DateTime<Utc>,
        headers: PresignHeaders,
    ) -> Result<Option<Url>>;
    async fn begin_upload(&self, rel_path: &RelPath) -> Result<UploadHandle>;
    async fn presign_put_part(
        &self,
        handle: &UploadHandle,
        part_number: u32,
        ttl: Duration,
    ) -> Result<Option<Url>>;
    async fn write_upload_part(
        &self,
        handle: &UploadHandle,
        part_number: u32,
        offset: u64,
        data: Bytes,
    ) -> Result<PartReceipt>;
    async fn complete_upload(
        &self,
        handle: &UploadHandle,
        parts: Vec<PartReceipt>,
    ) -> Result<ObjectMeta>;
    async fn abort_upload(&self, handle: &UploadHandle) -> Result<()>;
    async fn delete(&self, rel_path: &RelPath) -> Result<()>;
    fn capabilities(&self) -> StorageCapabilities;
}

/// Fast content fingerprint combining file size + BLAKE3 of head (64 KiB),
/// middle (64 KiB), and tail (64 KiB) slices — ideal for change detection and
/// content-addressed artifact caching even on large S3 objects.
pub fn compute_fast_fingerprint_bytes(
    size_bytes: u64,
    head: &[u8],
    mid: &[u8],
    tail: &[u8],
) -> String {
    let mut hasher = blake3::Hasher::new();
    hasher.update(&size_bytes.to_le_bytes());
    hasher.update(head);
    hasher.update(mid);
    hasher.update(tail);
    hex::encode(&hasher.finalize().as_bytes()[..16])
}
