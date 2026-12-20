use aws_sdk_s3::error::ProvideErrorMetadata;
use prism_core::{PrismError, Result};

use super::S3Driver;
use crate::{PartReceipt, UploadHandle};

pub const MAX_UPLOAD_PARTS: u32 = 10_000;

impl S3Driver {
    pub async fn list_upload_parts(&self, handle: &UploadHandle) -> Result<Vec<PartReceipt>> {
        let mut pages = self
            .client
            .list_parts()
            .bucket(&self.bucket)
            .key(self.full_key(&handle.relative_path))
            .upload_id(&handle.backend_handle)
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
