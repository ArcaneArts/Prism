//! Downloads of unencrypted originals and worker-generated comic archives.
//!
//! A device's download code takes PrismCrypt files: it checks every chunk and continues an
//! interrupted transfer. So the worker seals other originals on the way out, with a key only the
//! authorized download request returns. That also keeps them private on a plain LAN address. The key
//! comes from the worker's master key and the file's current version, so nothing is stored and a
//! download can continue after a restart.

use axum::body::Body;
use axum::extract::{Path, Request, State};
use axum::http::{header, StatusCode};
use axum::response::Response;
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use bytes::Bytes;
use prism_core::{CipherSuite, PrismError, RelPath, Result};
use prism_crypto::prismcrypt::{
    ciphertext_size_for_plaintext, encrypt_chunk, PrismCryptHeader, PRISM_CRYPT_HEADER_LEN,
    PRISM_CRYPT_TAG_LEN,
};
use prism_crypto::{PrismCryptFileKey, PRISM_CRYPT_DEFAULT_CHUNK_SIZE};
use prism_db::repos::catalog::{self as catalog_repo, MediaFileJoinedRow};
use prism_db::repos::playback::{find_file_link, lock_playback, PlaybackPurpose};
use prism_db::repos::profiles::ProfileScope;
use prism_db::repos::storage as storage_repo;
use prism_protocol::S3DecryptionParamsDto;
use uuid::Uuid;

use crate::error::AppResult;
use crate::routes::catalog::parse_byte_range;
use crate::routes::playback::check_delivery;
use crate::state::{ResolvedDriver, WorkerState};

const CHUNK: u64 = PRISM_CRYPT_DEFAULT_CHUNK_SIZE as u64;
const SEALED_CHUNK: u64 = CHUNK + PRISM_CRYPT_TAG_LEN as u64;
const HEADER: u64 = PRISM_CRYPT_HEADER_LEN as u64;
/// Chunks read from storage at once.
const WINDOW: u64 = 16;

pub(crate) struct SealedFile {
    driver: ResolvedDriver,
    path: RelPath,
    key: PrismCryptFileKey,
    header: PrismCryptHeader,
    size: u64,
}

impl SealedFile {
    pub(crate) async fn open(state: &WorkerState, file: &MediaFileJoinedRow) -> Result<Self> {
        if crate::comics::needs_zip(file.container.as_deref()) {
            let archive = crate::comics::offline_archive(state, file).await?;
            // The ZIP and its source must never share a sealing key. Bind retries to the
            // exact bytes, even if a future packer changes the archive layout.
            let version = format!("cbz\n{}\n{}", file.source_object_id, archive.digest);
            return Self::new(
                state,
                ResolvedDriver::Local(prism_storage::LocalFsDriver::new(archive.dir)?),
                RelPath::parse(crate::comics::OFFLINE_ZIP)?,
                archive.size,
                &version,
            );
        }
        let source = storage_repo::get_source(state.db.pool(), file.source_id)
            .await?
            .ok_or_else(|| PrismError::NotFound("source not found".into()))?;
        let driver = state.resolve_source_driver(&source).await?;
        let path = RelPath::parse(&file.storage_key)?;
        let current = driver.as_driver().stat(&path).await?;
        if current.size_bytes != file.size_bytes as u64 {
            return Err(PrismError::Conflict(
                "This file changed. Scan its library, then sync again.".into(),
            ));
        }
        let version = format!(
            "{}\n{}\n{}",
            file.source_object_id,
            current.size_bytes,
            current.etag_or_mtime.unwrap_or_default()
        );
        Self::new(state, driver, path, current.size_bytes, &version)
    }

    fn new(
        state: &WorkerState,
        driver: ResolvedDriver,
        path: RelPath,
        size: u64,
        version: &str,
    ) -> Result<Self> {
        let key = state
            .kek
            .derive_file_key(version.as_bytes(), PRISM_CRYPT_DEFAULT_CHUNK_SIZE)?;
        Ok(Self {
            driver,
            path,
            header: key.header(),
            key,
            size,
        })
    }

    fn sealed_size(&self) -> u64 {
        ciphertext_size_for_plaintext(self.size, PRISM_CRYPT_DEFAULT_CHUNK_SIZE)
    }

    pub(crate) fn decryption(&self, source_object_id: Uuid) -> S3DecryptionParamsDto {
        S3DecryptionParamsDto {
            source_object_id,
            cipher_suite: CipherSuite::Aes256GcmV1,
            chunk_size_bytes: PRISM_CRYPT_DEFAULT_CHUNK_SIZE,
            plaintext_size_bytes: self.size,
            ciphertext_size_bytes: self.sealed_size(),
            file_salt_b64: BASE64.encode(self.key.salt),
            file_key_b64: BASE64.encode(self.key.key),
        }
    }

    /// The sealed bytes from `at` on: up to `WINDOW` chunks, but nothing past `end`.
    async fn read(&self, at: u64, end: u64) -> Result<Bytes> {
        if at < HEADER {
            let header = &self.header.raw[at as usize..end.min(HEADER) as usize];
            return Ok(Bytes::copy_from_slice(header));
        }
        let first = (at - HEADER) / SEALED_CHUNK;
        let wanted = (end - HEADER).div_ceil(SEALED_CHUNK).min(first + WINDOW);
        let range = first * CHUNK..(wanted * CHUNK).min(self.size);
        let plain = if range.is_empty() {
            Bytes::new()
        } else {
            let length = range.end - range.start;
            let plain = self
                .driver
                .as_driver()
                .read_range(&self.path, range)
                .await?;
            if plain.len() as u64 != length {
                return Err(PrismError::Storage("the file changed while reading".into()));
            }
            plain
        };
        let mut sealed = Vec::with_capacity(((wanted - first) * SEALED_CHUNK) as usize);
        for index in first..wanted {
            let from = ((index - first) * CHUNK) as usize;
            let chunk = &plain[from..plain.len().min(from + CHUNK as usize)];
            let last = (index + 1) * CHUNK >= self.size;
            sealed.extend(encrypt_chunk(&self.key, &self.header, index, last, chunk)?);
        }
        let start = HEADER + first * SEALED_CHUNK;
        let sealed = Bytes::from(sealed);
        Ok(sealed.slice((at - start) as usize..(end - start).min(sealed.len() as u64) as usize))
    }

    fn body(self, start: u64, end: u64) -> Body {
        let stream = futures::stream::try_unfold((self, start), move |(file, at)| async move {
            if at >= end {
                return Ok(None);
            }
            let bytes = file.read(at, end).await.map_err(std::io::Error::other)?;
            let next = at + bytes.len() as u64;
            Ok::<_, std::io::Error>(Some((bytes, (file, next))))
        });
        Body::from_stream(stream)
    }
}

/// `GET /api/v1/offline/files/{link_id}/{token}`: the sealed file behind a download link.
pub(crate) async fn download(
    State(state): State<WorkerState>,
    Path((link_id, token)): Path<(Uuid, String)>,
    request: Request,
) -> AppResult<Response> {
    let pool = state.db.pool();
    let link = find_file_link(pool, link_id, &prism_crypto::hash_token(&token))
        .await?
        .ok_or_else(|| PrismError::Unauthorized("invalid or expired download link".into()))?;
    let file = catalog_repo::get_media_file_joined(pool, link.media_file_id)
        .await?
        .filter(|file| file.item_id == link.item_id)
        .ok_or_else(|| PrismError::NotFound("offline file unavailable".into()))?;
    let grant = lock_playback(
        pool,
        link.auth_session_id,
        ProfileScope::new(link.user_id, link.profile_id),
        link.library_id,
        &file,
        PlaybackPurpose::Stream,
    )
    .await?;
    drop(check_delivery(grant, &file, None)?);
    let sealed = SealedFile::open(&state, &file).await?;
    let total = sealed.sealed_size();
    let (start, end, partial) = parse_byte_range(request.headers(), total, u64::MAX)?;
    let mut response = Response::builder()
        .status(if partial {
            StatusCode::PARTIAL_CONTENT
        } else {
            StatusCode::OK
        })
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CACHE_CONTROL, "private, no-store")
        .header(header::CONTENT_LENGTH, end - start);
    if partial {
        let range = format!("bytes {start}-{}/{total}", end.saturating_sub(1));
        response = response.header(header::CONTENT_RANGE, range);
    }
    let mut response = response
        .body(sealed.body(start, end))
        .map_err(|error| PrismError::Internal(format!("download response: {error}")))?;
    response
        .extensions_mut()
        .insert(crate::dashboard::TrafficTag {
            user_id: Some(link.user_id),
            library_id: Some(link.library_id),
            kind: "download",
        });
    Ok(response)
}
