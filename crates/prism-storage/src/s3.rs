use std::ops::Range;
use std::time::Duration;

use async_trait::async_trait;
use aws_credential_types::Credentials;
use aws_sdk_s3::config::http::HttpResponse;
use aws_sdk_s3::config::{Region, StalledStreamProtectionConfig};
use aws_sdk_s3::error::{ProvideErrorMetadata, SdkError};
use aws_sdk_s3::presigning::PresigningConfig;
use aws_sdk_s3::primitives::ByteStream;
use aws_sdk_s3::types::{CompletedMultipartUpload, CompletedPart};
use aws_sdk_s3::Client;
use bytes::{Bytes, BytesMut};
use chrono::{DateTime, SubsecRound, Utc};
use prism_core::{PrismError, RelPath, Result};
use serde::{Deserialize, Serialize};
use url::Url;

use crate::driver::{
    DirEntry, ObjectMeta, PartReceipt, PresignHeaders, StorageCapabilities, StorageDriver,
    UploadHandle,
};

mod multipart;
pub use multipart::MAX_UPLOAD_PARTS;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct S3Credentials {
    pub access_key_id: String,
    pub secret_access_key: String,
}

#[derive(Debug, Clone)]
pub struct S3Config {
    pub endpoint_url: Option<String>,
    pub presign_public_endpoint_url: Option<String>,
    pub region: String,
    pub bucket: String,
    pub root_prefix: RelPath,
    pub path_style: bool,
    pub credentials: S3Credentials,
}

#[derive(Debug, Clone)]
pub struct S3Driver {
    client: Client,
    presign_client: Client,
    bucket: String,
    root_prefix: RelPath,
}

impl S3Driver {
    pub fn new(config: S3Config) -> Self {
        let client = build_s3_client(
            config.endpoint_url.as_deref(),
            &config.region,
            config.path_style,
            &config.credentials,
        );
        let presign_client = match config.presign_public_endpoint_url.as_deref() {
            Some(public_ep) if !public_ep.trim().is_empty() => build_s3_client(
                Some(public_ep.trim()),
                &config.region,
                config.path_style,
                &config.credentials,
            ),
            _ => client.clone(),
        };
        Self {
            client,
            presign_client,
            bucket: config.bucket,
            root_prefix: config.root_prefix,
        }
    }

    pub fn bucket(&self) -> &str {
        &self.bucket
    }

    pub fn root_prefix(&self) -> &RelPath {
        &self.root_prefix
    }

    pub fn full_key(&self, rel_path: &RelPath) -> String {
        let joined = self.root_prefix.join(rel_path);
        joined.as_str().to_string()
    }

    fn strip_root_prefix(&self, key: &str) -> Option<RelPath> {
        let prefix_with_slash = if self.root_prefix.is_root() {
            String::new()
        } else {
            format!("{}/", self.root_prefix.as_str())
        };
        let stripped = if prefix_with_slash.is_empty() {
            key
        } else {
            key.strip_prefix(&prefix_with_slash)?
        };
        if stripped.is_empty() || stripped.ends_with('/') {
            return None;
        }
        RelPath::parse(stripped).ok()
    }

    /// Creates the bucket if it doesn't exist yet (useful for MinIO testing/dev setup).
    /// Idempotent under concurrent callers (treats `BucketAlreadyOwnedByYou` / `BucketAlreadyExists` as success).
    pub async fn ensure_bucket(&self) -> Result<()> {
        if self
            .client
            .head_bucket()
            .bucket(&self.bucket)
            .send()
            .await
            .is_ok()
        {
            return Ok(());
        }
        match self
            .client
            .create_bucket()
            .bucket(&self.bucket)
            .send()
            .await
        {
            Ok(_) => Ok(()),
            Err(e) => {
                if self
                    .client
                    .head_bucket()
                    .bucket(&self.bucket)
                    .send()
                    .await
                    .is_ok()
                {
                    Ok(())
                } else {
                    Err(PrismError::Storage(format!("create_bucket failed: {e}")))
                }
            }
        }
    }

    pub async fn test_connection(&self) -> Result<()> {
        self.client
            .head_bucket()
            .bucket(&self.bucket)
            .send()
            .await
            .map_err(|e| PrismError::Storage(format!("S3 head_bucket failed: {e}")))?;
        Ok(())
    }
}

fn build_s3_client(
    endpoint_url: Option<&str>,
    region: &str,
    path_style: bool,
    creds: &S3Credentials,
) -> Client {
    let mut builder = aws_sdk_s3::Config::builder()
        .behavior_version_latest()
        .region(Region::new(region.to_string()))
        .credentials_provider(Credentials::new(
            creds.access_key_id.clone(),
            creds.secret_access_key.clone(),
            None,
            None,
            "prism-s3",
        ))
        .force_path_style(path_style);
    if let Some(ep) = endpoint_url {
        if !ep.trim().is_empty() {
            builder = builder.endpoint_url(ep.trim());
        }
    }
    Client::from_conf(builder.build())
}

pub fn recommended_s3_cors_json() -> serde_json::Value {
    serde_json::json!([
        {
            "AllowedHeaders": ["Range", "Content-Type", "Authorization", "If-Match", "If-None-Match"],
            "AllowedMethods": ["GET", "HEAD", "PUT"],
            "AllowedOrigins": ["*"],
            "ExposeHeaders": ["ETag", "Content-Length", "Content-Range", "Accept-Ranges"],
            "MaxAgeSeconds": 3600
        }
    ])
}

/// Keeps an outage or a full bucket apart from a request that S3 will always refuse.
fn upload_error<E>(operation: &str, err: SdkError<E, HttpResponse>) -> PrismError
where
    SdkError<E, HttpResponse>: std::fmt::Display,
{
    let message = format!("S3 {operation} failed: {err}");
    let status = err.raw_response().map(|res| res.status().as_u16());
    match (&err, status) {
        (_, Some(507)) => PrismError::StorageFull(message),
        (_, Some(429 | 500 | 502 | 503 | 504))
        | (
            SdkError::DispatchFailure(_) | SdkError::TimeoutError(_) | SdkError::ResponseError(_),
            _,
        ) => PrismError::StorageUnavailable(message),
        _ => PrismError::Storage(message),
    }
}

#[async_trait]
impl StorageDriver for S3Driver {
    async fn stat(&self, rel_path: &RelPath) -> Result<ObjectMeta> {
        let key = self.full_key(rel_path);
        let resp = self
            .client
            .head_object()
            .bucket(&self.bucket)
            .key(&key)
            .send()
            .await
            .map_err(|e| {
                if e.raw_response().map(|res| res.status().as_u16()) == Some(404) {
                    PrismError::NotFound(format!("S3 object not found: {key}"))
                } else {
                    PrismError::Storage(format!("S3 head_object failed for {key}: {e}"))
                }
            })?;

        let last_modified = resp
            .last_modified()
            .and_then(|dt| DateTime::<Utc>::from_timestamp(dt.secs(), dt.subsec_nanos()));

        Ok(ObjectMeta {
            relative_path: rel_path.clone(),
            size_bytes: resp.content_length().unwrap_or(0) as u64,
            etag_or_mtime: resp.e_tag().map(|s| s.trim_matches('"').to_string()),
            last_modified,
        })
    }

    async fn list_prefix(&self, prefix: &RelPath) -> Result<Vec<ObjectMeta>> {
        let joined = self.root_prefix.join(prefix);
        let s3_prefix = if joined.is_root() {
            String::new()
        } else {
            format!("{}/", joined.as_str())
        };

        let mut out = Vec::new();
        let mut continuation: Option<String> = None;

        loop {
            let mut req = self
                .client
                .list_objects_v2()
                .bucket(&self.bucket)
                .prefix(&s3_prefix);
            if let Some(tok) = continuation.take() {
                req = req.continuation_token(tok);
            }
            let resp = req
                .send()
                .await
                .map_err(|e| PrismError::Storage(format!("S3 list_objects_v2 failed: {e}")))?;

            for obj in resp.contents() {
                let Some(key) = obj.key() else { continue };
                let Some(rel) = self.strip_root_prefix(key) else {
                    continue;
                };
                let last_modified = obj
                    .last_modified()
                    .and_then(|dt| DateTime::<Utc>::from_timestamp(dt.secs(), dt.subsec_nanos()));
                out.push(ObjectMeta {
                    relative_path: rel,
                    size_bytes: obj.size().unwrap_or(0) as u64,
                    etag_or_mtime: obj.e_tag().map(|s| s.trim_matches('"').to_string()),
                    last_modified,
                });
            }

            if resp.is_truncated() == Some(true) {
                continuation = resp.next_continuation_token().map(ToString::to_string);
            } else {
                break;
            }
        }

        out.sort_by(|a, b| a.relative_path.cmp(&b.relative_path));
        Ok(out)
    }

    async fn list_dir(&self, prefix: &RelPath) -> Result<Vec<DirEntry>> {
        let joined = self.root_prefix.join(prefix);
        let s3_prefix = if joined.is_root() {
            String::new()
        } else {
            format!("{}/", joined.as_str())
        };

        let resp = self
            .client
            .list_objects_v2()
            .bucket(&self.bucket)
            .prefix(&s3_prefix)
            .delimiter("/")
            .send()
            .await
            .map_err(|e| PrismError::Storage(format!("S3 list_dir failed: {e}")))?;

        let mut entries = Vec::new();
        for cp in resp.common_prefixes() {
            let Some(p) = cp.prefix() else { continue };
            let trimmed = p.trim_end_matches('/');
            let rel_str = if self.root_prefix.is_root() {
                trimmed.to_string()
            } else {
                trimmed
                    .strip_prefix(&format!("{}/", self.root_prefix.as_str()))
                    .unwrap_or(trimmed)
                    .to_string()
            };
            let name = rel_str.rsplit('/').next().unwrap_or(&rel_str).to_string();
            entries.push(DirEntry {
                name,
                relative_path: rel_str,
                is_dir: true,
                size_bytes: None,
            });
        }
        for obj in resp.contents() {
            let Some(key) = obj.key() else { continue };
            let Some(rel) = self.strip_root_prefix(key) else {
                continue;
            };
            let name = rel.file_name().unwrap_or(rel.as_str()).to_string();
            entries.push(DirEntry {
                name,
                relative_path: rel.as_str().to_string(),
                is_dir: false,
                size_bytes: Some(obj.size().unwrap_or(0) as u64),
            });
        }
        Ok(entries)
    }

    async fn read_range(&self, rel_path: &RelPath, range: Range<u64>) -> Result<Bytes> {
        if range.start == range.end {
            return Ok(Bytes::new());
        }
        if range.start > range.end {
            return Err(PrismError::BadRequest(format!("invalid range {:?}", range)));
        }
        let key = self.full_key(rel_path);
        let range_header = format!("bytes={}-{}", range.start, range.end - 1);
        let resp = self
            .client
            .get_object()
            .bucket(&self.bucket)
            .key(&key)
            .range(range_header)
            // Keep a slow range alive for the same ten seconds as the reader.
            // The SDK's default five-second grace can truncate an open response.
            .customize()
            .config_override(
                aws_sdk_s3::config::Builder::new().stalled_stream_protection(
                    StalledStreamProtectionConfig::enabled()
                        .grace_period(Duration::from_secs(10))
                        .build(),
                ),
            )
            .send()
            .await
            .map_err(|e| {
                PrismError::Storage(format!("S3 get_object range failed for {key}: {e}"))
            })?;

        let invalid = || PrismError::Storage("S3 returned an invalid byte range".into());
        let (span, total) = resp
            .content_range()
            .and_then(|value| value.strip_prefix("bytes "))
            .and_then(|value| value.split_once('/'))
            .ok_or_else(invalid)?;
        let total: u64 = total.parse().map_err(|_| invalid())?;
        let end = range.end.min(total);
        if end <= range.start || span != format!("{}-{}", range.start, end - 1) {
            return Err(invalid());
        }
        let expected = end - range.start;
        let mut body = resp.body;
        let mut data = BytesMut::new();
        while let Some(part) = body.next().await {
            let part =
                part.map_err(|error| PrismError::Storage(format!("S3 read failed: {error}")))?;
            if part.len() as u64 > expected - data.len() as u64 {
                return Err(invalid());
            }
            data.extend_from_slice(&part);
        }
        if data.len() as u64 != expected {
            return Err(invalid());
        }
        Ok(data.freeze())
    }

    async fn put_bytes(&self, rel_path: &RelPath, data: Bytes) -> Result<ObjectMeta> {
        let key = self.full_key(rel_path);
        let size_bytes = data.len() as u64;
        let resp = self
            .client
            .put_object()
            .bucket(&self.bucket)
            .key(&key)
            .if_none_match("*")
            .body(ByteStream::from(data))
            .send()
            .await
            .map_err(|err| {
                if matches!(
                    err.raw_response().map(|res| res.status().as_u16()),
                    Some(409 | 412)
                ) {
                    PrismError::Conflict("upload destination already exists".into())
                } else {
                    PrismError::Storage(format!("S3 put_object failed: {err}"))
                }
            })?;

        Ok(ObjectMeta {
            relative_path: rel_path.clone(),
            size_bytes,
            etag_or_mtime: resp.e_tag().map(|s| s.trim_matches('"').to_string()),
            last_modified: Some(Utc::now()),
        })
    }

    async fn presign_get(
        &self,
        rel_path: &RelPath,
        expires_at: DateTime<Utc>,
        headers: PresignHeaders,
    ) -> Result<Option<Url>> {
        let key = self.full_key(rel_path);
        let mut req = self
            .presign_client
            .get_object()
            .bucket(&self.bucket)
            .key(&key);
        if let Some(ct) = headers.content_type {
            req = req.response_content_type(ct);
        }
        if let Some(cd) = headers.content_disposition {
            req = req.response_content_disposition(cd);
        }
        let start = Utc::now().trunc_subsecs(0);
        let seconds = (expires_at - start).num_seconds();
        if seconds < 1 {
            return Err(PrismError::Unauthorized("S3 link expired".into()));
        }
        let presign_cfg = PresigningConfig::builder()
            .start_time(start.into())
            .expires_in(Duration::from_secs(seconds as u64))
            .build()
            .map_err(|e| PrismError::Storage(format!("invalid presign ttl: {e}")))?;
        let presigned = req
            .presigned(presign_cfg)
            .await
            .map_err(|e| PrismError::Storage(format!("S3 presign_get failed: {e}")))?;
        let url = Url::parse(presigned.uri())
            .map_err(|e| PrismError::Storage(format!("invalid presigned url: {e}")))?;
        Ok(Some(url))
    }

    async fn begin_upload(&self, rel_path: &RelPath) -> Result<UploadHandle> {
        let key = self.full_key(rel_path);
        let marker = uuid::Uuid::new_v4().to_string();
        let resp = self
            .client
            .create_multipart_upload()
            .bucket(&self.bucket)
            .key(&key)
            .metadata(multipart::MARKER, &marker)
            .send()
            .await
            .map_err(|err| upload_error("create_multipart_upload", err))?;
        let s3_upload_id = resp.upload_id().ok_or_else(|| {
            PrismError::Storage("S3 create_multipart_upload returned no upload_id".into())
        })?;
        Ok(UploadHandle {
            backend_handle: multipart::staging_handle(&marker, s3_upload_id),
            upload_id: marker,
            relative_path: rel_path.clone(),
        })
    }

    async fn presign_put_part(
        &self,
        handle: &UploadHandle,
        part_number: u32,
        ttl: Duration,
    ) -> Result<Option<Url>> {
        let key = self.full_key(&handle.relative_path);
        let presign_cfg = PresigningConfig::expires_in(ttl)
            .map_err(|e| PrismError::Storage(format!("invalid presign ttl: {e}")))?;
        let presigned = self
            .presign_client
            .upload_part()
            .bucket(&self.bucket)
            .key(&key)
            .upload_id(multipart::upload_id(handle))
            .part_number(part_number as i32)
            .presigned(presign_cfg)
            .await
            .map_err(|e| PrismError::Storage(format!("S3 presign_put_part failed: {e}")))?;
        let url = Url::parse(presigned.uri())
            .map_err(|e| PrismError::Storage(format!("invalid presigned url: {e}")))?;
        Ok(Some(url))
    }

    async fn write_upload_part(
        &self,
        handle: &UploadHandle,
        part_number: u32,
        _offset: u64,
        data: Bytes,
    ) -> Result<PartReceipt> {
        let key = self.full_key(&handle.relative_path);
        let size_bytes = data.len() as u64;
        let resp = self
            .client
            .upload_part()
            .bucket(&self.bucket)
            .key(&key)
            .upload_id(multipart::upload_id(handle))
            .part_number(part_number as i32)
            .body(ByteStream::from(data))
            .send()
            .await
            .map_err(|err| upload_error("upload_part", err))?;

        let etag = resp
            .e_tag()
            .unwrap_or_default()
            .trim_matches('"')
            .to_string();
        Ok(PartReceipt {
            part_number,
            etag,
            size_bytes,
        })
    }

    async fn complete_upload(
        &self,
        handle: &UploadHandle,
        mut parts: Vec<PartReceipt>,
    ) -> Result<ObjectMeta> {
        parts.sort_by_key(|p| p.part_number);
        let key = self.full_key(&handle.relative_path);
        let completed_parts: Vec<CompletedPart> = parts
            .iter()
            .map(|p| {
                CompletedPart::builder()
                    .part_number(p.part_number as i32)
                    .e_tag(&p.etag)
                    .build()
            })
            .collect();

        let size_bytes = parts.iter().try_fold(0u64, |total, part| {
            total
                .checked_add(part.size_bytes)
                .ok_or_else(|| PrismError::BadRequest("multipart upload size overflow".into()))
        })?;
        let response = self
            .client
            .complete_multipart_upload()
            .bucket(&self.bucket)
            .key(&key)
            .if_none_match("*")
            .upload_id(multipart::upload_id(handle))
            .multipart_upload(
                CompletedMultipartUpload::builder()
                    .set_parts(Some(completed_parts))
                    .build(),
            )
            .send()
            .await
            .map_err(|err| {
                if matches!(
                    err.as_service_error().and_then(|error| error.code()),
                    Some("InvalidPart" | "InvalidPartOrder" | "EntityTooSmall" | "NoSuchUpload")
                ) {
                    PrismError::Conflict("S3 upload parts changed or expired".into())
                } else if matches!(
                    err.raw_response().map(|res| res.status().as_u16()),
                    Some(409 | 412)
                ) {
                    PrismError::Conflict("upload destination already exists".into())
                } else {
                    upload_error("complete_multipart_upload", err)
                }
            })?;

        Ok(ObjectMeta {
            relative_path: handle.relative_path.clone(),
            size_bytes,
            etag_or_mtime: response
                .e_tag()
                .map(|etag| etag.trim_matches('"').to_owned()),
            last_modified: None,
        })
    }

    async fn abort_upload(&self, handle: &UploadHandle) -> Result<()> {
        let key = self.full_key(&handle.relative_path);
        match self
            .client
            .abort_multipart_upload()
            .bucket(&self.bucket)
            .key(&key)
            .upload_id(multipart::upload_id(handle))
            .send()
            .await
        {
            Ok(_) => Ok(()),
            Err(err) => match err.as_service_error().and_then(|error| error.code()) {
                Some("NoSuchUpload") => Ok(()),
                Some("NoSuchBucket") => Err(PrismError::Storage(
                    "cannot cancel upload: S3 bucket not found".into(),
                )),
                Some("AccessDenied") => Err(PrismError::Storage(
                    "S3 denied AbortMultipartUpload permission".into(),
                )),
                _ => Err(upload_error("abort_multipart_upload", err)),
            },
        }
    }

    async fn delete(&self, rel_path: &RelPath) -> Result<()> {
        let key = self.full_key(rel_path);
        self.client
            .delete_object()
            .bucket(&self.bucket)
            .key(&key)
            .send()
            .await
            .map_err(|e| PrismError::Storage(format!("S3 delete_object failed: {e}")))?;
        Ok(())
    }

    fn capabilities(&self) -> StorageCapabilities {
        StorageCapabilities {
            supports_watch: false,
            supports_presign_get: true,
            supports_presign_put: true,
            is_encrypted_s3: false,
        }
    }
}
