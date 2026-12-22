use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use prism_core::{PrismError, Result};

use super::{
    check_staged_file, inspect_file, is_private_file, metadata_to_object_meta, LocalFsDriver,
};
use crate::{ObjectMeta, UploadHandle};

pub struct StagedUpload {
    driver: LocalFsDriver,
    handle: UploadHandle,
    metadata: fs::Metadata,
    digest: blake3::Hash,
}

fn check_version(original: &fs::Metadata, current: &fs::Metadata) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if current.dev() != original.dev()
            || current.ino() != original.ino()
            || current.ctime() != original.ctime()
            || current.ctime_nsec() != original.ctime_nsec()
        {
            return Err(PrismError::Conflict("upload file changed".into()));
        }
    }
    if !is_private_file(current)
        || current.len() != original.len()
        || current.modified().ok() != original.modified().ok()
    {
        return Err(PrismError::Conflict("upload file changed".into()));
    }
    Ok(())
}

fn digest_file(path: &Path, original: &fs::Metadata) -> Result<blake3::Hash> {
    let file = fs::File::open(path).map_err(|err| match err.kind() {
        ErrorKind::NotFound => PrismError::Conflict("upload file disappeared".into()),
        _ => PrismError::Storage(format!("open upload file: {err}")),
    })?;
    let opened = file
        .metadata()
        .map_err(|err| PrismError::Storage(format!("inspect opened file: {err}")))?;
    check_version(original, &opened)?;
    let mut hasher = blake3::Hasher::new();
    hasher
        .update_reader(file)
        .map_err(|err| PrismError::Storage(format!("hash upload: {err}")))?;
    let current = inspect_file(path)?
        .ok_or_else(|| PrismError::Conflict("upload file disappeared".into()))?;
    check_version(original, &current)?;
    Ok(hasher.finalize())
}

impl LocalFsDriver {
    pub async fn verify_staged(
        &self,
        handle: &UploadHandle,
        expected_size: u64,
        expected_hash: Option<blake3::Hash>,
    ) -> Result<StagedUpload> {
        let driver = self.clone();
        let handle = handle.clone();
        tokio::task::spawn_blocking(move || {
            let staging = driver.staging_path(&handle)?;
            let metadata = check_staged_file(&staging)?;
            if metadata.len() != expected_size {
                return Err(PrismError::Conflict(
                    "staged upload length changed; restart upload".into(),
                ));
            }
            let digest = digest_file(&staging, &metadata)?;
            if expected_hash.is_some_and(|expected| digest != expected) {
                return Err(PrismError::Conflict("upload checksum mismatch".into()));
            }
            Ok(StagedUpload {
                driver,
                handle,
                metadata,
                digest,
            })
        })
        .await
        .map_err(|err| PrismError::Internal(format!("verify staged upload: {err}")))?
    }

    pub async fn published_upload(
        &self,
        handle: &UploadHandle,
        expected_size: u64,
        recorded: blake3::Hash,
    ) -> Result<Option<ObjectMeta>> {
        let driver = self.clone();
        let handle = handle.clone();
        tokio::task::spawn_blocking(move || {
            if inspect_file(&driver.staging_path(&handle)?)?.is_some() {
                return Ok(None);
            }
            let target = driver.resolve_target_for_write(&handle.relative_path)?;
            let Some(metadata) = inspect_file(&target)? else {
                return Ok(None);
            };
            if !is_private_file(&metadata)
                || metadata.len() != expected_size
                || digest_file(&target, &metadata)? != recorded
            {
                return Ok(None);
            }
            Ok(Some(metadata_to_object_meta(
                handle.relative_path,
                &metadata,
            )))
        })
        .await
        .map_err(|err| PrismError::Internal(format!("verify published upload: {err}")))?
    }
}

impl StagedUpload {
    pub fn digest(&self) -> blake3::Hash {
        self.digest
    }

    pub async fn publish(self) -> Result<ObjectMeta> {
        tokio::task::spawn_blocking(move || {
            let target = self
                .driver
                .resolve_target_for_write(&self.handle.relative_path)?;
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent).map_err(|err| {
                    PrismError::Storage(format!("failed to create parent dirs: {err}"))
                })?;
            }
            let staging = self.driver.staging_path(&self.handle)?;
            check_version(&self.metadata, &check_staged_file(&staging)?)?;
            let mut staged = tempfile::TempPath::try_from_path(staging)
                .map_err(|err| PrismError::Storage(format!("open staged path: {err}")))?;
            staged.disable_cleanup(true);
            staged.persist_noclobber(target).map_err(|err| {
                if err.error.kind() == ErrorKind::AlreadyExists {
                    PrismError::Conflict("upload destination already exists".into())
                } else {
                    PrismError::Storage(format!("publish staged file: {}", err.error))
                }
            })?;
            Ok(metadata_to_object_meta(
                self.handle.relative_path,
                &self.metadata,
            ))
        })
        .await
        .map_err(|err| PrismError::Internal(format!("publish staged upload: {err}")))?
    }
}
