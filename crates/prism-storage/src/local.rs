use std::fs;
use std::io::{Seek, SeekFrom, Write};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use async_trait::async_trait;
use bytes::Bytes;
use chrono::{DateTime, Utc};
use prism_core::{PrismError, RelPath, Result};
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use url::Url;
use walkdir::WalkDir;

use crate::driver::{
    DirEntry, ObjectMeta, PartReceipt, PresignHeaders, StorageCapabilities, StorageDriver,
    UploadHandle,
};

const STAGING_DIR_NAME: &str = ".prism-tmp";

/// Raw, unencrypted root-jailed local filesystem driver.
/// Never moves or renames user files outside explicit upload commits.
#[derive(Debug, Clone)]
pub struct LocalFsDriver {
    canonical_root: PathBuf,
}

impl LocalFsDriver {
    pub fn new(root: impl AsRef<Path>) -> Result<Self> {
        let root_path = root.as_ref();
        let canonical_root = fs::canonicalize(root_path).map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                PrismError::NotFound(format!(
                    "local source root does not exist: {}",
                    root_path.display()
                ))
            } else {
                PrismError::Storage(format!(
                    "failed to canonicalize local root {}: {e}",
                    root_path.display()
                ))
            }
        })?;
        if !canonical_root.is_dir() {
            return Err(PrismError::BadRequest(format!(
                "local source root is not a directory: {}",
                canonical_root.display()
            )));
        }
        Ok(Self { canonical_root })
    }

    pub fn root(&self) -> &Path {
        &self.canonical_root
    }

    pub async fn destination_exists(&self, rel_path: &RelPath) -> Result<bool> {
        let target = self.resolve_target_for_write(rel_path)?;
        match tokio::fs::symlink_metadata(target).await {
            Ok(_) => Ok(true),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(err) => Err(PrismError::Storage(format!("inspect destination: {err}"))),
        }
    }

    /// Resolves `rel_path` inside `canonical_root` and rejects symlink escapes outside the jail.
    pub fn resolve_existing(&self, rel_path: &RelPath) -> Result<PathBuf> {
        let joined = rel_path.to_path_buf(&self.canonical_root);
        let canonical = fs::canonicalize(&joined).map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                PrismError::NotFound(format!("file not found: {rel_path}"))
            } else {
                PrismError::Storage(format!("failed to resolve {rel_path}: {e}"))
            }
        })?;
        if !canonical.starts_with(&self.canonical_root) {
            return Err(PrismError::Forbidden(format!(
                "symlink escape blocked for path: {rel_path}"
            )));
        }
        Ok(canonical)
    }

    /// Resolves a destination path that may not exist yet, verifying every existing ancestor
    /// stays inside `canonical_root`.
    fn resolve_target_for_write(&self, rel_path: &RelPath) -> Result<PathBuf> {
        if rel_path.is_root() {
            return Err(PrismError::InvalidPath(
                "cannot write directly to root directory".into(),
            ));
        }
        if rel_path
            .as_str()
            .split('/')
            .any(|part| part.eq_ignore_ascii_case(STAGING_DIR_NAME))
        {
            return Err(PrismError::InvalidPath("reserved staging directory".into()));
        }
        let target = rel_path.to_path_buf(&self.canonical_root);
        let mut cursor = target.parent();
        while let Some(dir) = cursor {
            if dir.exists() {
                let canon = fs::canonicalize(dir).map_err(|e| {
                    PrismError::Storage(format!("failed to canonicalize parent: {e}"))
                })?;
                if !canon.starts_with(&self.canonical_root) {
                    return Err(PrismError::Forbidden(format!(
                        "write target escapes root jail: {rel_path}"
                    )));
                }
                break;
            }
            cursor = dir.parent();
        }
        Ok(target)
    }

    fn staging_dir(&self) -> Result<PathBuf> {
        let staging_dir = self.canonical_root.join(STAGING_DIR_NAME);
        let meta = fs::symlink_metadata(&staging_dir)
            .map_err(|err| PrismError::Storage(format!("inspect staging directory: {err}")))?;
        if !meta.is_dir() {
            return Err(PrismError::Forbidden("invalid staging directory".into()));
        }
        Ok(staging_dir)
    }

    fn staging_path(&self, handle: &UploadHandle) -> Result<PathBuf> {
        let path = PathBuf::from(&handle.backend_handle);
        if path.parent() != Some(self.staging_dir()?.as_path())
            || path.extension().is_none_or(|ext| ext != "part")
            || path
                .file_stem()
                .and_then(|stem| stem.to_str())
                .is_none_or(|stem| uuid::Uuid::parse_str(stem).is_err())
        {
            return Err(PrismError::Forbidden("invalid upload staging path".into()));
        }
        Ok(path)
    }
}

fn check_staged_file(path: &Path) -> Result<fs::Metadata> {
    let meta = fs::symlink_metadata(path)
        .map_err(|err| PrismError::Storage(format!("inspect staged file: {err}")))?;
    if !meta.is_file() {
        return Err(PrismError::Forbidden("invalid upload staging file".into()));
    }
    #[cfg(unix)]
    if std::os::unix::fs::MetadataExt::nlink(&meta) != 1 {
        return Err(PrismError::Forbidden("linked upload staging file".into()));
    }
    Ok(meta)
}

fn metadata_to_object_meta(rel_path: RelPath, meta: &fs::Metadata) -> ObjectMeta {
    let mtime = meta.modified().ok();
    let etag_or_mtime = mtime.and_then(|t| {
        t.duration_since(UNIX_EPOCH)
            .ok()
            .map(|d| format!("{}:{}", meta.len(), d.as_nanos()))
    });
    let last_modified = mtime.map(DateTime::<Utc>::from);
    ObjectMeta {
        relative_path: rel_path,
        size_bytes: meta.len(),
        etag_or_mtime,
        last_modified,
    }
}

#[async_trait]
impl StorageDriver for LocalFsDriver {
    async fn stat(&self, rel_path: &RelPath) -> Result<ObjectMeta> {
        let this = self.clone();
        let rel = rel_path.clone();
        tokio::task::spawn_blocking(move || {
            let full = this.resolve_existing(&rel)?;
            let meta = fs::metadata(&full)
                .map_err(|e| PrismError::Storage(format!("stat failed for {rel}: {e}")))?;
            if !meta.is_file() {
                return Err(PrismError::NotFound(format!("{rel} is not a regular file")));
            }
            Ok(metadata_to_object_meta(rel, &meta))
        })
        .await
        .map_err(|e| PrismError::Internal(format!("blocking task error: {e}")))?
    }

    async fn list_prefix(&self, prefix: &RelPath) -> Result<Vec<ObjectMeta>> {
        let this = self.clone();
        let prefix = prefix.clone();
        tokio::task::spawn_blocking(move || {
            let start_dir = if prefix.is_root() {
                this.canonical_root.clone()
            } else {
                match this.resolve_existing(&prefix) {
                    Ok(p) => p,
                    Err(PrismError::NotFound(_)) => return Ok(Vec::new()),
                    Err(e) => return Err(e),
                }
            };

            if start_dir
                .components()
                .any(|part| part.as_os_str() == STAGING_DIR_NAME)
            {
                return Ok(Vec::new());
            }
            let mut out = Vec::new();
            let entries = WalkDir::new(&start_dir)
                .follow_root_links(false)
                .into_iter()
                .filter_entry(|entry| entry.file_name() != STAGING_DIR_NAME);
            for result in entries {
                let entry = match result {
                    Ok(entry) => entry,
                    Err(err) if vanished_child(&err) => continue,
                    Err(err) => return Err(PrismError::Storage(format!("list folder: {err}"))),
                };
                if entry.depth() == 0 && prefix.is_root() && !entry.file_type().is_dir() {
                    return Err(PrismError::Storage(
                        "source root is no longer a directory".into(),
                    ));
                }
                if !entry.file_type().is_file() {
                    continue;
                }
                let Ok(stripped) = entry.path().strip_prefix(&this.canonical_root) else {
                    continue;
                };
                let posix = stripped
                    .components()
                    .map(|c| c.as_os_str().to_string_lossy().into_owned())
                    .collect::<Vec<_>>()
                    .join("/");
                if let Ok(rel) = RelPath::parse(&posix) {
                    let meta = match entry.metadata() {
                        Ok(meta) => meta,
                        Err(err) if vanished_child(&err) => continue,
                        Err(err) => {
                            return Err(PrismError::Storage(format!("read file metadata: {err}")))
                        }
                    };
                    out.push(metadata_to_object_meta(rel, &meta));
                }
            }
            out.sort_by(|a, b| a.relative_path.cmp(&b.relative_path));
            Ok(out)
        })
        .await
        .map_err(|e| PrismError::Internal(format!("blocking task error: {e}")))?
    }

    async fn list_dir(&self, prefix: &RelPath) -> Result<Vec<DirEntry>> {
        let this = self.clone();
        let prefix = prefix.clone();
        tokio::task::spawn_blocking(move || {
            let dir = if prefix.is_root() {
                this.canonical_root.clone()
            } else {
                this.resolve_existing(&prefix)?
            };
            let mut entries = Vec::new();
            for item in fs::read_dir(&dir)
                .map_err(|e| PrismError::Storage(format!("read_dir failed: {e}")))?
            {
                let Ok(item) = item else { continue };
                let name = item.file_name().to_string_lossy().into_owned();
                if name == STAGING_DIR_NAME {
                    continue;
                }
                let Ok(ft) = item.file_type() else { continue };
                if ft.is_symlink() {
                    continue;
                }
                let rel_str = if prefix.is_root() {
                    name.clone()
                } else {
                    format!("{}/{}", prefix.as_str(), name)
                };
                let size_bytes = if ft.is_file() {
                    item.metadata().ok().map(|m| m.len())
                } else {
                    None
                };
                entries.push(DirEntry {
                    name,
                    relative_path: rel_str,
                    is_dir: ft.is_dir(),
                    size_bytes,
                });
            }
            entries.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| a.name.cmp(&b.name)));
            Ok(entries)
        })
        .await
        .map_err(|e| PrismError::Internal(format!("blocking task error: {e}")))?
    }

    async fn read_range(&self, rel_path: &RelPath, range: Range<u64>) -> Result<Bytes> {
        let full = self.resolve_existing(rel_path)?;
        let mut file = tokio::fs::File::open(&full)
            .await
            .map_err(|e| PrismError::Storage(format!("open failed for {rel_path}: {e}")))?;
        let meta = file
            .metadata()
            .await
            .map_err(|e| PrismError::Storage(format!("metadata failed: {e}")))?;
        let file_len = meta.len();
        if range.start > range.end || range.end > file_len {
            return Err(PrismError::BadRequest(format!(
                "range {:?} out of bounds for file size {file_len}",
                range
            )));
        }
        let to_read = (range.end - range.start) as usize;
        if to_read == 0 {
            return Ok(Bytes::new());
        }
        file.seek(SeekFrom::Start(range.start))
            .await
            .map_err(|e| PrismError::Storage(format!("seek failed: {e}")))?;
        let mut buf = vec![0u8; to_read];
        file.read_exact(&mut buf)
            .await
            .map_err(|e| PrismError::Storage(format!("read_exact failed: {e}")))?;
        Ok(Bytes::from(buf))
    }

    async fn put_bytes(&self, rel_path: &RelPath, data: Bytes) -> Result<ObjectMeta> {
        let handle = self.begin_upload(rel_path).await?;
        let result = match self.write_upload_part(&handle, 1, 0, data).await {
            Ok(receipt) => self.complete_upload(&handle, vec![receipt]).await,
            Err(err) => Err(err),
        };
        if result.is_err() {
            self.abort_upload(&handle).await?;
        }
        result
    }

    async fn presign_get(
        &self,
        _rel_path: &RelPath,
        _expires_at: DateTime<Utc>,
        _headers: PresignHeaders,
    ) -> Result<Option<Url>> {
        Ok(None)
    }

    async fn begin_upload(&self, rel_path: &RelPath) -> Result<UploadHandle> {
        let _ = self.resolve_target_for_write(rel_path)?;
        let upload_id = prism_core::new_id().to_string();
        fs::create_dir_all(self.canonical_root.join(STAGING_DIR_NAME))
            .map_err(|err| PrismError::Storage(format!("create staging directory: {err}")))?;
        let staging = self.staging_dir()?.join(format!("{upload_id}.part"));
        fs::File::create_new(&staging)
            .map_err(|e| PrismError::Storage(format!("create staging file failed: {e}")))?;
        Ok(UploadHandle {
            upload_id,
            relative_path: rel_path.clone(),
            backend_handle: staging.to_string_lossy().into_owned(),
        })
    }

    async fn presign_put_part(
        &self,
        _handle: &UploadHandle,
        _part_number: u32,
        _ttl: Duration,
    ) -> Result<Option<Url>> {
        Ok(None)
    }

    async fn write_upload_part(
        &self,
        handle: &UploadHandle,
        part_number: u32,
        offset: u64,
        data: Bytes,
    ) -> Result<PartReceipt> {
        let path = self.staging_path(handle)?;
        let len = data.len() as u64;
        let etag = hex::encode(&blake3::hash(&data).as_bytes()[..16]);
        tokio::task::spawn_blocking(move || {
            let staged = check_staged_file(&path)?;
            let mut file = fs::OpenOptions::new()
                .write(true)
                .open(&path)
                .map_err(|e| PrismError::Storage(format!("open staging file failed: {e}")))?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                let opened = file
                    .metadata()
                    .map_err(|err| PrismError::Storage(format!("inspect opened file: {err}")))?;
                if opened.dev() != staged.dev()
                    || opened.ino() != staged.ino()
                    || opened.nlink() != 1
                {
                    return Err(PrismError::Forbidden("staged file changed".into()));
                }
            }
            if staged.len() < offset {
                return Err(PrismError::Conflict(
                    "staged upload lost acknowledged bytes; restart upload".into(),
                ));
            }
            if staged.len() > offset {
                file.set_len(offset).map_err(|err| {
                    PrismError::Storage(format!("remove uncommitted upload tail: {err}"))
                })?;
            }
            file.seek(SeekFrom::Start(offset))
                .map_err(|e| PrismError::Storage(format!("seek staging file failed: {e}")))?;
            file.write_all(&data)
                .map_err(|e| PrismError::Storage(format!("write staging file failed: {e}")))?;
            file.sync_data()
                .map_err(|err| PrismError::Storage(format!("sync staging file: {err}")))?;
            Ok::<(), PrismError>(())
        })
        .await
        .map_err(|e| PrismError::Internal(format!("blocking write error: {e}")))??;

        Ok(PartReceipt {
            part_number,
            etag,
            size_bytes: len,
        })
    }

    async fn complete_upload(
        &self,
        handle: &UploadHandle,
        parts: Vec<PartReceipt>,
    ) -> Result<ObjectMeta> {
        let total = parts
            .iter()
            .try_fold(0u64, |size, part| size.checked_add(part.size_bytes))
            .ok_or_else(|| PrismError::BadRequest("upload size overflow".into()))?;
        self.publish_staged(handle, total, None).await
    }

    async fn abort_upload(&self, handle: &UploadHandle) -> Result<()> {
        let staging = self.staging_path(handle)?;
        match tokio::fs::remove_file(staging).await {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(PrismError::Storage(format!("remove staged file: {err}"))),
        }
    }

    async fn delete(&self, rel_path: &RelPath) -> Result<()> {
        let full = self.resolve_existing(rel_path)?;
        tokio::fs::remove_file(&full)
            .await
            .map_err(|e| PrismError::Storage(format!("delete failed for {rel_path}: {e}")))?;
        Ok(())
    }

    fn capabilities(&self) -> StorageCapabilities {
        StorageCapabilities {
            supports_watch: true,
            supports_presign_get: false,
            supports_presign_put: false,
            is_encrypted_s3: false,
        }
    }
}

fn vanished_child(err: &walkdir::Error) -> bool {
    err.depth() > 0
        && err
            .io_error()
            .is_some_and(|cause| cause.kind() == std::io::ErrorKind::NotFound)
}

impl LocalFsDriver {
    pub async fn publish_staged(
        &self,
        handle: &UploadHandle,
        expected_size: u64,
        expected_hash: Option<blake3::Hash>,
    ) -> Result<ObjectMeta> {
        let this = self.clone();
        let staging = self.staging_path(handle)?;
        let rel = handle.relative_path.clone();
        tokio::task::spawn_blocking(move || {
            let target = this.resolve_target_for_write(&rel)?;
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent).map_err(|e| {
                    PrismError::Storage(format!("failed to create parent dirs: {e}"))
                })?;
            }
            let meta = check_staged_file(&staging)?;
            if meta.len() != expected_size {
                return Err(PrismError::Conflict(
                    "staged upload length changed; restart upload".into(),
                ));
            }
            if let Some(expected) = expected_hash {
                let mut hasher = blake3::Hasher::new();
                fs::File::open(&staging)
                    .and_then(|file| hasher.update_reader(file))
                    .map_err(|err| PrismError::Storage(format!("hash staged upload: {err}")))?;
                if hasher.finalize() != expected {
                    return Err(PrismError::Conflict("upload checksum mismatch".into()));
                }
            }
            let mut staged = tempfile::TempPath::try_from_path(staging)
                .map_err(|err| PrismError::Storage(format!("open staged path: {err}")))?;
            staged.disable_cleanup(true);
            staged.persist_noclobber(target).map_err(|err| {
                if err.error.kind() == std::io::ErrorKind::AlreadyExists {
                    PrismError::Conflict("upload destination already exists".into())
                } else {
                    PrismError::Storage(format!("publish staged file: {}", err.error))
                }
            })?;
            Ok(metadata_to_object_meta(rel, &meta))
        })
        .await
        .map_err(|e| PrismError::Internal(format!("blocking commit error: {e}")))?
    }
}
