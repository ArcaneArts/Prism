use aws_sdk_s3::error::ProvideErrorMetadata;
use prism_core::{PrismError, Result};

use super::S3Driver;
use crate::{ObjectMeta, PartReceipt, UploadHandle};

pub const MAX_UPLOAD_PARTS: u32 = 10_000;
pub(super) const MARKER: &str = "prism-upload";
const HANDLE_PREFIX: &str = "prism-s3-v1:";

pub(super) fn staging_handle(marker: &str, upload_id: &str) -> String {
    format!("{HANDLE_PREFIX}{marker}:{upload_id}")
}

fn marked_upload(handle: &UploadHandle) -> Option<(&str, &str)> {
    handle
        .backend_handle
        .strip_prefix(HANDLE_PREFIX)?
        .split_once(':')
}

pub(super) fn upload_id(handle: &UploadHandle) -> &str {
    marked_upload(handle).map_or(&handle.backend_handle, |(_, id)| id)
}

impl S3Driver {
    pub async fn published_upload(
        &self,
        handle: &UploadHandle,
        expected_size: u64,
    ) -> Result<Option<ObjectMeta>> {
        let Some((marker, _)) = marked_upload(handle) else {
            return Ok(None);
        };
        let response = self
            .client
            .head_object()
            .bucket(&self.bucket)
            .key(self.full_key(&handle.relative_path))
            .send()
            .await;
        let object = match response {
            Ok(object) => object,
            Err(error)
                if error
                    .raw_response()
                    .is_some_and(|response| response.status().as_u16() == 404) =>
            {
                return Ok(None)
            }
            Err(_) => {
                return Err(PrismError::Storage(
                    "S3 could not check the published upload".into(),
                ))
            }
        };
        if object
            .metadata()
            .and_then(|metadata| metadata.get(MARKER))
            .map(String::as_str)
            != Some(marker)
        {
            return Ok(None);
        }
        if object
            .content_length()
            .and_then(|size| u64::try_from(size).ok())
            != Some(expected_size)
        {
            return Err(PrismError::Conflict(
                "published S3 upload has the wrong length".into(),
            ));
        }
        let etag = object
            .e_tag()
            .map(|tag| tag.trim_matches('"'))
            .filter(|tag| !tag.is_empty())
            .ok_or_else(|| PrismError::Storage("published S3 upload has no ETag".into()))?;
        Ok(Some(ObjectMeta {
            relative_path: handle.relative_path.clone(),
            size_bytes: expected_size,
            etag_or_mtime: Some(etag.to_owned()),
            last_modified: None,
        }))
    }

    pub async fn list_upload_parts(&self, handle: &UploadHandle) -> Result<Vec<PartReceipt>> {
        let mut pages = self
            .client
            .list_parts()
            .bucket(&self.bucket)
            .key(self.full_key(&handle.relative_path))
            .upload_id(upload_id(handle))
            .into_paginator()
            .send();
        let mut parts = Vec::new();
        let invalid = || PrismError::Storage("S3 returned invalid multipart data".into());
        while let Some(page) = pages.next().await {
            let page =
                page.map_err(
                    |err| match err.as_service_error().and_then(|error| error.code()) {
                        Some("NoSuchUpload") => {
                            PrismError::Conflict("S3 upload expired; start a new upload".into())
                        }
                        Some("AccessDenied") => PrismError::Storage(
                            "S3 denied ListParts; grant s3:ListMultipartUploadParts".into(),
                        ),
                        _ => PrismError::Storage(format!("S3 list_parts failed: {err}")),
                    },
                )?;
            if page.is_truncated() == Some(true) && page.parts().is_empty() {
                return Err(invalid());
            }
            for part in page.parts() {
                let part_number = part
                    .part_number()
                    .and_then(|number| u32::try_from(number).ok())
                    .filter(|number| (1..=MAX_UPLOAD_PARTS).contains(number))
                    .ok_or_else(invalid)?;
                let size_bytes = part
                    .size()
                    .and_then(|size| u64::try_from(size).ok())
                    .ok_or_else(invalid)?;
                let etag = part
                    .e_tag()
                    .filter(|tag| !tag.trim_matches('"').is_empty())
                    .ok_or_else(invalid)?;
                if parts.len() >= MAX_UPLOAD_PARTS as usize {
                    return Err(invalid());
                }
                parts.push(PartReceipt {
                    part_number,
                    size_bytes,
                    etag: etag.to_owned(),
                });
            }
            if !page.is_truncated().unwrap_or(false) {
                return Ok(parts);
            }
        }
        Err(invalid())
    }
}
