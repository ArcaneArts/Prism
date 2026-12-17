//! Read-only access to media file bytes for background analysis jobs (loudness, intro/credits
//! detection, fingerprinting, keyframe hashing).
//!
//! Local files are analyzed in place (opened read-only, never moved or modified). Objects on S3
//! are fetched — and for encrypted sources decrypted in memory chunk by chunk — into a private
//! temp file under the worker data directory that is deleted when the [`MaterializedFile`] drops.
//! Plaintext never goes back to S3. Cloud-only local files (iCloud Drive and similar) are
//! downloaded only on the cloud lane and evicted again afterwards (see [`crate::cloud_files`]).

use std::ops::Range;
use std::path::{Path, PathBuf};

use bytes::Bytes;
use prism_core::RelPath;
use prism_core::{PrismError, Result};
use prism_crypto::PrismCryptFileKey;
use prism_db::repos::{catalog as catalog_repo, storage as storage_repo};
use prism_storage::{EncryptedS3Driver, StorageDriver};
use tokio::io::{AsyncSeekExt, AsyncWriteExt};

use crate::state::{ResolvedDriver, WorkerState};

/// Chunk size for streaming an S3 object into a temp file.
const FETCH_CHUNK: u64 = 8 * 1024 * 1024;

/// Bytes read from each end of an S3 video to probe it: containers keep their header and stream
/// tables at the start, and an MP4's index (or Matroska's cues) often at the end.
const PROBE_EDGE: u64 = 16 * 1024 * 1024;

/// A media file available on the local filesystem for read-only analysis.
pub struct MaterializedFile {
    path: PathBuf,
    /// Present when `path` is a temp copy that must be removed.
    temp: Option<tempfile::TempPath>,
    /// Removes the download again if a cloud-only local file was downloaded for this analysis.
    _cloud: crate::cloud_files::CloudLease,
}

impl MaterializedFile {
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn is_temp_copy(&self) -> bool {
        self.temp.is_some()
    }
}

/// Reads `range` (plaintext offsets) of a media file, decrypting encrypted S3 objects.
pub async fn read_file_range(
    state: &WorkerState,
    file: &catalog_repo::MediaFileJoinedRow,
    driver: &ResolvedDriver,
    range: Range<u64>,
) -> Result<Bytes> {
    let rel_key = RelPath::parse(&file.storage_key)?;
    match driver {
        ResolvedDriver::Local(d) => d.read_range(&rel_key, range).await,
        ResolvedDriver::S3(d) => {
            if file.is_encrypted_s3 {
                let key_row =
                    catalog_repo::get_file_encryption_key(state.db.pool(), file.source_object_id)
                        .await?
                        .ok_or_else(|| {
                            PrismError::Crypto("missing per-file encryption key".into())
                        })?;
                let raw_key = state.kek.unwrap(&key_row.wrapped_file_key)?;
                let key_arr: [u8; 32] = raw_key
                    .try_into()
                    .map_err(|_| PrismError::Crypto("invalid file key length".into()))?;
                let salt_arr: [u8; 32] = key_row
                    .file_salt
                    .try_into()
                    .map_err(|_| PrismError::Crypto("invalid file salt length".into()))?;
                let fk = PrismCryptFileKey::from_parts(
                    key_arr,
                    salt_arr,
                    key_row.chunk_size_bytes as u32,
                )?;
                let enc = EncryptedS3Driver::new(d.clone());
                let ct_size = file.ciphertext_size_bytes.unwrap_or(file.size_bytes) as u64;
                enc.read_decrypted_range(&rel_key, &fk, ct_size, range)
                    .await
            } else {
                d.read_range(&rel_key, range).await
            }
        }
    }
}

/// Makes a media file available as a local path for analysis.
pub async fn materialize_media_file(
    state: &WorkerState,
    file: &catalog_repo::MediaFileJoinedRow,
) -> Result<MaterializedFile> {
    let source = storage_repo::get_source(state.db.pool(), file.source_id)
        .await?
        .ok_or_else(|| PrismError::NotFound("source not found".into()))?;
    let driver = state.resolve_source_driver(&source).await?;
    if let ResolvedDriver::Local(local) = &driver {
        let path = local.resolve_existing(&RelPath::parse(&file.storage_key)?)?;
        // Cloud-only files are downloaded only on the cloud lane (one at a time) and evicted after.
        let cloud = crate::cloud_files::ensure_local(&path).await?;
        return Ok(MaterializedFile {
            path,
            temp: None,
            _cloud: cloud,
        });
    }

    let (temp, mut out) = analysis_temp_file(state, file).await?;
    let total = file.size_bytes.max(0) as u64;
    copy_range(state, file, &driver, &mut out, 0..total).await?;
    out.flush()
        .await
        .map_err(|e| PrismError::Storage(format!("flush analysis temp file: {e}")))?;
    Ok(MaterializedFile {
        path: temp.to_path_buf(),
        temp: Some(temp),
        _cloud: Default::default(),
    })
}

/// A stand-in for an S3 video that `ffprobe` reads like the real file: its first and last
/// [`PROBE_EDGE`] bytes (decrypted for encrypted sources) at their real offsets in a sparse temp
/// file of the full size, so the middle takes no disk. A small video is copied whole. Local
/// files are used in place. Removed when dropped.
pub async fn materialize_probe_copy(
    state: &WorkerState,
    file: &catalog_repo::MediaFileJoinedRow,
) -> Result<MaterializedFile> {
    let total = file.size_bytes.max(0) as u64;
    if total <= 2 * PROBE_EDGE {
        return materialize_media_file(state, file).await;
    }
    let source = storage_repo::get_source(state.db.pool(), file.source_id)
        .await?
        .ok_or_else(|| PrismError::NotFound("source not found".into()))?;
    let driver = state.resolve_source_driver(&source).await?;
    if matches!(driver, ResolvedDriver::Local(_)) {
        return materialize_media_file(state, file).await;
    }
    let (temp, mut out) = analysis_temp_file(state, file).await?;
    out.set_len(total)
        .await
        .map_err(|e| PrismError::Storage(format!("size probe temp file: {e}")))?;
    copy_range(state, file, &driver, &mut out, 0..PROBE_EDGE).await?;
    out.seek(std::io::SeekFrom::Start(total - PROBE_EDGE))
        .await
        .map_err(|e| PrismError::Storage(format!("seek probe temp file: {e}")))?;
    copy_range(state, file, &driver, &mut out, total - PROBE_EDGE..total).await?;
    out.flush()
        .await
        .map_err(|e| PrismError::Storage(format!("flush probe temp file: {e}")))?;
    Ok(MaterializedFile {
        path: temp.to_path_buf(),
        temp: Some(temp),
        _cloud: Default::default(),
    })
}

/// A private temp file under the worker's data directory, with the media file's extension.
async fn analysis_temp_file(
    state: &WorkerState,
    file: &catalog_repo::MediaFileJoinedRow,
) -> Result<(tempfile::TempPath, tokio::fs::File)> {
    let tmp_dir = state.config.data_dir.join("tmp").join("analysis");
    tokio::fs::create_dir_all(&tmp_dir)
        .await
        .map_err(|e| PrismError::Storage(format!("create analysis temp dir: {e}")))?;
    let ext = Path::new(&file.filename)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| format!(".{e}"))
        .unwrap_or_default();
    let named = tempfile::Builder::new()
        .prefix("prism-analysis-")
        .suffix(&ext)
        .tempfile_in(&tmp_dir)
        .map_err(|e| PrismError::Storage(format!("create analysis temp file: {e}")))?;
    let temp = named.into_temp_path();
    let out = tokio::fs::OpenOptions::new()
        .write(true)
        .open(&temp)
        .await
        .map_err(|e| PrismError::Storage(format!("open analysis temp file: {e}")))?;
    Ok((temp, out))
}

/// Writes `range` of the media file (plaintext offsets) at the file's current position.
async fn copy_range(
    state: &WorkerState,
    file: &catalog_repo::MediaFileJoinedRow,
    driver: &ResolvedDriver,
    out: &mut tokio::fs::File,
    range: Range<u64>,
) -> Result<()> {
    let mut offset = range.start;
    while offset < range.end {
        let end = (offset + FETCH_CHUNK).min(range.end);
        let chunk = read_file_range(state, file, driver, offset..end).await?;
        if chunk.is_empty() {
            return Err(PrismError::Storage(format!(
                "short read at {offset} of {}",
                range.end
            )));
        }
        out.write_all(&chunk)
            .await
            .map_err(|e| PrismError::Storage(format!("write analysis temp file: {e}")))?;
        offset += chunk.len() as u64;
    }
    Ok(())
}

pub(crate) async fn primary_file_for_object(
    state: &WorkerState,
    source_object_id: uuid::Uuid,
) -> Result<Option<catalog_repo::MediaFileJoinedRow>> {
    let file_id: Option<uuid::Uuid> = sqlx::query_scalar(
        "SELECT id FROM media_files WHERE source_object_id = $1 ORDER BY (role = 'primary') DESC, created_at LIMIT 1",
    )
    .bind(source_object_id)
    .fetch_optional(state.db.pool())
    .await
    .map_err(|e| PrismError::Database(format!("primary_file_for_object: {e}")))?;
    match file_id {
        Some(id) => catalog_repo::get_media_file_joined(state.db.pool(), id).await,
        None => Ok(None),
    }
}

/// Enqueues an R128 measurement for each primary file of a music track that has neither
/// ReplayGain tags nor an existing analysis row.
pub async fn enqueue_loudness_for_item(state: &WorkerState, item_id: uuid::Uuid) -> Result<usize> {
    if !crate::fingerprinting::feature_settings(state)
        .await?
        .loudness_analysis_enabled
    {
        return Ok(0);
    }
    let rows: Vec<(uuid::Uuid,)> = sqlx::query_as(
        "SELECT mf.source_object_id
         FROM media_files mf
         JOIN music_track_details t ON t.item_id = mf.item_id
         LEFT JOIN loudness_analysis la ON la.source_object_id = mf.source_object_id
         WHERE mf.item_id = $1 AND mf.role = 'primary' AND t.replaygain_track_db IS NULL
           AND la.source_object_id IS NULL",
    )
    .bind(item_id)
    .fetch_all(state.db.pool())
    .await
    .map_err(|e| PrismError::Database(format!("enqueue_loudness_for_item: {e}")))?;
    let mut enqueued = 0;
    for (source_object_id,) in &rows {
        if enqueue_loudness_job(state, *source_object_id, item_id).await? {
            enqueued += 1;
        }
    }
    Ok(enqueued)
}

/// Enqueues one R128 job for a source object unless one is already queued or running.
pub async fn enqueue_loudness_job(
    state: &WorkerState,
    source_object_id: uuid::Uuid,
    item_id: uuid::Uuid,
) -> Result<bool> {
    prism_db::repos::jobs::enqueue_job_unless_pending(
        state.db.pool(),
        prism_core::JobType::AnalyzeLoudness,
        serde_json::json!({ "source_object_id": source_object_id.to_string(), "item_id": item_id.to_string() }),
        "source_object_id",
    )
    .await
}

/// Background job: measure EBU R128 loudness of one source object (pure Rust, read-only).
pub async fn run_loudness_job(state: &WorkerState, source_object_id: uuid::Uuid) -> Result<()> {
    use prism_db::repos::markers as markers_repo;
    let Some(file) = primary_file_for_object(state, source_object_id).await? else {
        return Ok(());
    };
    // Already measured (e.g. a duplicate request queued before the first finished).
    if markers_repo::get_loudness(state.db.pool(), source_object_id)
        .await?
        .is_some_and(|l| l.method == "r128" && l.track_gain_db.is_some())
    {
        return Ok(());
    }
    let materialized = materialize_media_file(state, &file).await?;
    let path = materialized.path().to_path_buf();
    let measured = tokio::task::spawn_blocking(move || prism_media::measure_r128_file(&path))
        .await
        .map_err(|e| PrismError::Internal(format!("r128 task panicked: {e}")))?;
    drop(materialized);
    match measured {
        Ok(m) => {
            markers_repo::upsert_loudness(
                state.db.pool(),
                source_object_id,
                Some(file.item_id),
                "r128",
                Some(m.integrated_lufs as f32),
                Some(m.loudness_range_lu as f32),
                m.true_peak_dbtp
                    .is_finite()
                    .then_some(m.true_peak_dbtp as f32),
                Some(m.track_gain_db as f32),
                None,
            )
            .await?;
            Ok(())
        }
        Err(e) => {
            // Record the attempt so the file is not re-queued forever; playback then uses 0 dB.
            markers_repo::upsert_loudness(
                state.db.pool(),
                source_object_id,
                Some(file.item_id),
                "r128",
                None,
                None,
                None,
                None,
                None,
            )
            .await?;
            Err(e)
        }
    }
}
