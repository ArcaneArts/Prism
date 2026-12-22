use prism_core::{PrismError, Result};
use prism_db::repos::catalog::UploadSessionRow;
use prism_protocol::CompleteUploadPartDto;
use prism_storage::{s3::MAX_UPLOAD_PARTS, ObjectMeta, PartReceipt, S3Driver, UploadHandle};

use super::DEFAULT_UPLOAD_CHUNK_BYTES;

pub(super) enum Completion {
    Verified(Vec<PartReceipt>),
    Published(ObjectMeta),
}

pub(super) struct Multipart {
    pub chunk_bytes: u32,
    total: u64,
    count: u32,
}

impl Multipart {
    pub fn new(total: u64, requested: Option<u32>) -> Result<Self> {
        let minimum = total.div_ceil(u64::from(MAX_UPLOAD_PARTS));
        let chunk = requested
            .map(u64::from)
            .unwrap_or_else(|| minimum.max(u64::from(DEFAULT_UPLOAD_CHUNK_BYTES)));
        if chunk == 0
            || chunk > i32::MAX as u64
            || chunk < minimum
            || (chunk < total && chunk < u64::from(DEFAULT_UPLOAD_CHUNK_BYTES))
        {
            return Err(PrismError::BadRequest(
                "invalid S3 part size: use at most 10,000 parts and at least 5 MiB per non-final part".into(),
            ));
        }
        Ok(Self {
            chunk_bytes: chunk as u32,
            total,
            count: total.div_ceil(chunk).max(1) as u32,
        })
    }

    pub fn for_session(session: &UploadSessionRow) -> Result<Self> {
        Self::new(
            session.stored_size_bytes() as u64,
            Some(session.chunk_size_bytes as u32),
        )
    }

    pub async fn prepare(
        &self,
        driver: &S3Driver,
        handle: &UploadHandle,
        receipts: Vec<CompleteUploadPartDto>,
        received: u64,
    ) -> Result<Completion> {
        match driver.list_upload_parts(handle).await {
            Ok(parts) => {
                self.verify(&parts, receipts, received)?;
                Ok(Completion::Verified(parts))
            }
            Err(missing @ PrismError::Conflict(_)) => driver
                .published_upload(handle, self.total)
                .await?
                .map(Completion::Published)
                .ok_or(missing),
            Err(error) => Err(error),
        }
    }

    pub fn part_size(&self, number: u32) -> Result<u64> {
        if !(1..=self.count).contains(&number) {
            return Err(PrismError::BadRequest("part number outside upload".into()));
        }
        let chunk = u64::from(self.chunk_bytes);
        Ok(chunk.min(self.total - u64::from(number - 1) * chunk))
    }

    pub fn proxy_part(&self, offset: u64, size: u64) -> Result<u32> {
        let chunk = u64::from(self.chunk_bytes);
        let number = (offset / chunk + 1) as u32;
        if !offset.is_multiple_of(chunk) || self.part_size(number)? != size {
            return Err(PrismError::BadRequest(
                "S3 requires aligned, full non-final parts".into(),
            ));
        }
        Ok(number)
    }

    fn verify(
        &self,
        stored: &[PartReceipt],
        mut receipts: Vec<CompleteUploadPartDto>,
        received: u64,
    ) -> Result<()> {
        let proxy_complete = received > 0 && received == self.total;
        let single_put = received == 0 && stored.len() == 1 && stored[0].size_bytes == self.total;
        if (received > 0 && !proxy_complete)
            || (!single_put && stored.len() != self.count as usize)
            || (receipts.len() != stored.len() && !(proxy_complete && receipts.is_empty()))
        {
            return Err(PrismError::Conflict(
                "S3 upload missing parts or receipts".into(),
            ));
        }
        receipts.sort_unstable_by_key(|receipt| receipt.part_number);
        for (number, part) in (1..=self.count).zip(stored) {
            if number != part.part_number
                || (!single_put && self.part_size(number)? != part.size_bytes)
            {
                return Err(PrismError::Conflict(format!(
                    "S3 part {number} missing or wrong length"
                )));
            }
        }
        for (receipt, part) in receipts.iter().zip(stored) {
            if receipt.part_number != part.part_number
                || receipt.etag.trim_matches('"') != part.etag.trim_matches('"')
            {
                return Err(PrismError::Conflict(format!(
                    "S3 receipt for part {} does not match",
                    part.part_number
                )));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choose_part_size_for_stored_length_including_encryption_overhead() {
        let chunk = DEFAULT_UPLOAD_CHUNK_BYTES;
        let boundary = u64::from(chunk) * u64::from(MAX_UPLOAD_PARTS);
        let plan = Multipart::new(boundary, None).unwrap();
        assert_eq!(plan.part_size(MAX_UPLOAD_PARTS).unwrap(), u64::from(chunk));
        assert!(plan.part_size(MAX_UPLOAD_PARTS + 1).is_err());
        let larger = Multipart::new(boundary + 1, None).unwrap();
        assert_eq!(larger.chunk_bytes, chunk + 1);
        assert_eq!(
            larger.part_size(MAX_UPLOAD_PARTS).unwrap(),
            u64::from(chunk + 1 - MAX_UPLOAD_PARTS + 1)
        );
        assert!(Multipart::new(boundary + 1, Some(chunk)).is_err());
        assert!(Multipart::new(4, Some(3)).is_err());
        assert!(Multipart::new(4, Some(4)).is_ok());
        assert!(Multipart::new(u64::MAX, None).is_err());
        let empty = Multipart::new(0, None).unwrap();
        assert_eq!(empty.part_size(1).unwrap(), 0);
        assert!(empty.part_size(2).is_err());
    }
}
