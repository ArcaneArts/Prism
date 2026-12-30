use crate::repos::profiles::{
    rating_predicate, visibility_for_kind, visibility_predicate, ContentRestrictions, ProfileScope,
};
use chrono::{DateTime, Utc};
use prism_core::{
    ArtifactKind, CipherSuite, ClientTab, DetectedKind, IdentificationState, ItemKind,
    MediaFileRole, PrismError, ProcessingState, Result, UploadState,
};
use sqlx::{FromRow, PgExecutor, PgPool};
use uuid::Uuid;

mod completion;
mod missing;
pub use completion::UploadCompletion;
pub use missing::{known_objects, mark_missing, rename_object, KnownObject};

#[derive(Debug, Clone, FromRow)]
pub struct SourceObjectRow {
    pub id: Uuid,
    pub source_id: Uuid,
    pub relative_path: String,
    pub storage_key: String,
    pub filename: String,
    pub size_bytes: i64,
    pub ciphertext_size_bytes: Option<i64>,
    pub etag_or_mtime: Option<String>,
    pub content_fingerprint: Option<String>,
    pub media_hashes: serde_json::Value,
    pub mime_type: Option<String>,
    pub detected_kind: String,
    pub processing_state: String,
    pub processing_error: Option<String>,
    pub is_missing: bool,
    pub discovered_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, FromRow)]
pub struct FileEncryptionKeyRow {
    pub source_object_id: Uuid,
    pub cipher_suite: String,
    pub chunk_size_bytes: i32,
    pub file_salt: Vec<u8>,
    pub wrapped_file_key: Vec<u8>,
    pub kek_version: i32,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, FromRow)]
pub struct MediaItemRow {
    pub id: Uuid,
    pub library_id: Uuid,
    pub parent_id: Option<Uuid>,
    pub item_kind: String,
    pub client_tab: String,
    pub identification_state: String,
    pub title: String,
    pub sort_title: String,
    pub original_title: Option<String>,
    pub overview: Option<String>,
    pub release_date: Option<String>,
    pub year: Option<i32>,
    pub duration_ms: Option<i64>,
    pub rating_community: Option<f32>,
    pub content_rating: Option<String>,
    pub external_ids: serde_json::Value,
    pub poster_artifact_id: Option<Uuid>,
    pub backdrop_artifact_id: Option<Uuid>,
    pub trickplay_vtt_artifact_id: Option<Uuid>,
    pub trickplay_sprite_artifact_id: Option<Uuid>,
    pub metadata_locked: bool,
    pub added_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, FromRow)]
pub struct MediaFileJoinedRow {
    pub id: Uuid,
    pub item_id: Uuid,
    pub source_object_id: Uuid,
    pub source_id: Uuid,
    pub relative_path: String,
    pub storage_key: String,
    pub filename: String,
    pub role: String,
    pub version_label: Option<String>,
    /// Position of an audiobook part in its book (1-based), when the file is one.
    pub part_index: Option<i32>,
    pub size_bytes: i64,
    pub ciphertext_size_bytes: Option<i64>,
    pub is_encrypted_s3: bool,
    pub container: Option<String>,
    pub video_codec: Option<String>,
    pub audio_codec: Option<String>,
    pub channels: Option<i32>,
    pub width: Option<i32>,
    pub height: Option<i32>,
    pub hdr_format: Option<String>,
    pub bitrate_bps: Option<i64>,
    pub language: Option<String>,
    pub is_default: bool,
    pub is_forced: bool,
    pub is_sdh: bool,
    pub probe_data: serde_json::Value,
}

#[derive(Debug, Clone, FromRow)]
pub struct ProgressRow {
    pub user_id: Uuid,
    pub item_id: Uuid,
    pub position_ms: i64,
    pub percent_complete: f32,
    pub playback_rate: f32,
    pub completed: bool,
    pub play_count: i32,
    pub selected_audio_stream: Option<i32>,
    pub selected_subtitle_stream: Option<i32>,
    pub ebook_locator: Option<serde_json::Value>,
    pub last_played_at: DateTime<Utc>,
    /// When the kept write was made on its device.
    pub client_updated_at: DateTime<Utc>,
}

/// A progress write, as a player or reader reports it.
#[derive(Debug, Clone, Default)]
pub struct ProgressWrite<'a> {
    pub position_ms: i64,
    pub percent_complete: f32,
    pub playback_rate: f32,
    pub completed: bool,
    pub selected_audio_stream: Option<i32>,
    pub selected_subtitle_stream: Option<i32>,
    pub ebook_locator: Option<&'a serde_json::Value>,
    /// When the write was made on the device; `None` means now. A time ahead of the worker's
    /// clock counts as now.
    pub client_updated_at: Option<DateTime<Utc>>,
}

/// What [`upsert_progress`] kept.
#[derive(Debug, Clone)]
pub struct ProgressOutcome {
    pub row: ProgressRow,
    /// `false` when the worker already held a newer write; `row` is that write.
    pub applied: bool,
}

const PROGRESS_COLS: &str = "user_id, item_id, position_ms, percent_complete, playback_rate, completed, \
    play_count, selected_audio_stream, selected_subtitle_stream, ebook_locator, last_played_at, client_updated_at";

#[derive(Debug, Clone, FromRow)]
pub struct PendingJoinedRow {
    pub source_object_id: Uuid,
    pub item_id: Option<Uuid>,
    pub library_id: Option<Uuid>,
    pub source_id: Uuid,
    pub filename: String,
    pub relative_path: String,
    pub size_bytes: i64,
    pub detected_kind: String,
    pub processing_state: String,
    pub processing_error: Option<String>,
    pub discovered_at: DateTime<Utc>,
    pub suggestion_count: i64,
    pub item_kind: Option<String>,
    pub guess_title: Option<String>,
    pub guess_artist: Option<String>,
    /// A song's album tag, to group one album's songs.
    pub guess_album: Option<String>,
}

#[derive(Debug, Clone, FromRow)]
pub struct ContentArtifactRow {
    pub id: Uuid,
    pub content_fingerprint: String,
    pub artifact_kind: String,
    pub mime_type: String,
    pub width: Option<i32>,
    pub height: Option<i32>,
    pub cache_path: String,
    pub size_bytes: i64,
    pub created_at: DateTime<Utc>,
}

impl ContentArtifactRow {
    pub fn is_trickplay(&self) -> bool {
        self.artifact_kind == ArtifactKind::Trickplay.as_str()
            || self.artifact_kind == ArtifactKind::TrickplayVtt.as_str()
    }
}

#[derive(Debug, Clone, FromRow)]
pub struct UploadSessionRow {
    pub id: Uuid,
    pub user_id: Uuid,
    pub target_library_id: Option<Uuid>,
    pub target_source_id: Uuid,
    pub relative_path: String,
    pub storage_key: String,
    pub plaintext_size_bytes: i64,
    pub ciphertext_size_bytes: Option<i64>,
    pub received_bytes: i64,
    pub chunk_size_bytes: i32,
    pub conflict_policy: String,
    pub staging_handle: Option<String>,
    pub local_publication_digest: Option<Vec<u8>>,
    pub pre_identified_metadata: Option<serde_json::Value>,
    pub wrapped_file_key: Option<Vec<u8>>,
    pub file_salt: Option<Vec<u8>>,
    pub encryption_chunk_size: Option<i32>,
    pub state: String,
    pub error_message: Option<String>,
    pub expires_at: DateTime<Utc>,
    pub created_at: DateTime<Utc>,
}

impl UploadSessionRow {
    pub fn stored_size_bytes(&self) -> i64 {
        self.ciphertext_size_bytes
            .unwrap_or(self.plaintext_size_bytes)
    }

    pub fn filename(&self) -> &str {
        self.relative_path
            .rsplit('/')
            .next()
            .unwrap_or(&self.relative_path)
    }
}

/// Whether two scans saw the same version of a file. Local files are versioned `size:mtime_ns`;
/// synced folders (iCloud Drive and other File Providers) hand back the modification time with
/// sub-millisecond jitter after a file is downloaded or evicted, so local versions within 1 ms
/// are the same file. Anything else (S3 ETags) must match exactly.
fn same_file_version(stored: Option<&str>, seen: Option<&str>) -> bool {
    if stored == seen {
        return true;
    }
    let parse = |v: Option<&str>| -> Option<(u64, i128)> {
        let (len, ns) = v?.split_once(':')?;
        Some((len.parse().ok()?, ns.parse().ok()?))
    };
    match (parse(stored), parse(seen)) {
        (Some((a_len, a_ns)), Some((b_len, b_ns))) => {
            a_len == b_len && (a_ns - b_ns).abs() < 1_000_000
        }
        _ => false,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Discovery {
    Inserted,
    Replaced,
    Unchanged,
}

#[allow(clippy::too_many_arguments)]
pub async fn upsert_discovered_object(
    pool: &PgPool,
    source_id: Uuid,
    relative_path: &str,
    storage_key: &str,
    filename: &str,
    size_bytes: i64,
    ciphertext_size_bytes: Option<i64>,
    etag_or_mtime: Option<&str>,
    detected_kind: DetectedKind,
) -> Result<(SourceObjectRow, Discovery)> {
    let existing = sqlx::query_as::<_, SourceObjectRow>(
        r#"
        SELECT id, source_id, relative_path, storage_key, filename, size_bytes, ciphertext_size_bytes,
               etag_or_mtime, content_fingerprint, media_hashes, mime_type, detected_kind,
               processing_state, processing_error, is_missing, discovered_at, updated_at
        FROM source_objects
        WHERE source_id = $1 AND relative_path = $2
        "#,
    )
    .bind(source_id)
    .bind(relative_path)
    .fetch_optional(pool)
    .await
    .map_err(|e| PrismError::Database(format!("lookup source_object failed: {e}")))?;

    if let Some(mut row) = existing {
        if row.storage_key != storage_key {
            return Err(PrismError::Conflict(
                "file belongs to another object".into(),
            ));
        }
        // A file filed as unknown before this version learned its extension (`metadata.json`)
        // takes the new kind on the next scan.
        if row.detected_kind == "unknown" && detected_kind != DetectedKind::Unknown {
            sqlx::query(
                "UPDATE source_objects SET detected_kind = $2, updated_at = NOW() WHERE id = $1",
            )
            .bind(row.id)
            .bind(detected_kind.as_str())
            .execute(pool)
            .await
            .map_err(|e| PrismError::Database(format!("reclassify source_object failed: {e}")))?;
            row.detected_kind = detected_kind.as_str().to_string();
        }
        let changed = !same_file_version(row.etag_or_mtime.as_deref(), etag_or_mtime)
            || row.size_bytes != size_bytes;
        if changed || row.is_missing {
            let updated = sqlx::query_as::<_, SourceObjectRow>(
                r#"
                WITH updated AS (
                    UPDATE source_objects
                    SET size_bytes = $2,
                        ciphertext_size_bytes = COALESCE($3, ciphertext_size_bytes),
                        etag_or_mtime = $4,
                        is_missing = FALSE,
                        updated_at = NOW()
                    WHERE id = $1
                    RETURNING *
                ), refreshed AS (
                    UPDATE jobs SET run_after = NOW(), attempts = 0, error_message = NULL,
                                    progress_pct = 0, started_at = NULL
                    FROM updated
                    WHERE $5 AND jobs.job_type = 'probe_object' AND jobs.state = 'queued'
                      AND jobs.payload->>'source_object_id' = updated.id::text
                    RETURNING jobs.id
                ), queued AS (
                    INSERT INTO jobs (id, job_type, payload)
                    SELECT $6, 'probe_object', jsonb_build_object('source_object_id', updated.id)
                    FROM updated WHERE $5 AND NOT EXISTS (SELECT 1 FROM refreshed)
                )
                SELECT * FROM updated
                "#,
            )
            .bind(row.id)
            .bind(size_bytes)
            .bind(ciphertext_size_bytes)
            .bind(etag_or_mtime)
            .bind(changed && detected_kind.needs_probe())
            .bind(prism_core::new_id())
            .fetch_one(pool)
            .await
            .map_err(|e| PrismError::Database(format!("update source_object failed: {e}")))?;
            let discovery = if changed {
                Discovery::Replaced
            } else {
                Discovery::Unchanged
            };
            return Ok((updated, discovery));
        }
        return Ok((row, Discovery::Unchanged));
    }

    let inserted = insert_object(
        pool,
        source_id,
        relative_path,
        storage_key,
        filename,
        size_bytes,
        ciphertext_size_bytes,
        etag_or_mtime,
        detected_kind,
    )
    .await?;
    if let Some(inserted) = inserted {
        return Ok((inserted, Discovery::Inserted));
    }

    let theirs = sqlx::query_as::<_, SourceObjectRow>(
        "SELECT * FROM source_objects WHERE source_id = $1 AND relative_path = $2 AND storage_key = $3",
    )
    .bind(source_id)
    .bind(relative_path)
    .bind(storage_key)
    .fetch_optional(pool)
    .await
    .map_err(|err| PrismError::Database(format!("source_object lookup failed: {err}")))?
    .ok_or_else(|| PrismError::Conflict("file belongs to another object".into()))?;
    Ok((theirs, Discovery::Unchanged))
}

#[allow(clippy::too_many_arguments)]
async fn insert_object(
    executor: impl PgExecutor<'_>,
    source_id: Uuid,
    relative_path: &str,
    storage_key: &str,
    filename: &str,
    size_bytes: i64,
    ciphertext_size_bytes: Option<i64>,
    etag_or_mtime: Option<&str>,
    detected_kind: DetectedKind,
) -> Result<Option<SourceObjectRow>> {
    sqlx::query_as::<_, SourceObjectRow>(
        r#"
        INSERT INTO source_objects (id, source_id, relative_path, storage_key, filename, size_bytes, ciphertext_size_bytes, etag_or_mtime, detected_kind, processing_state)
        VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, 'discovered')
        ON CONFLICT (source_id, relative_path) DO NOTHING
        RETURNING id, source_id, relative_path, storage_key, filename, size_bytes, ciphertext_size_bytes,
                  etag_or_mtime, content_fingerprint, media_hashes, mime_type, detected_kind,
                  processing_state, processing_error, is_missing, discovered_at, updated_at
        "#,
    )
    .bind(prism_core::new_id())
    .bind(source_id)
    .bind(relative_path)
    .bind(storage_key)
    .bind(filename)
    .bind(size_bytes)
    .bind(ciphertext_size_bytes)
    .bind(etag_or_mtime)
    .bind(detected_kind.as_str())
    .fetch_optional(executor)
    .await
    .map_err(|e| PrismError::Database(format!("insert source_object failed: {e}")))
}

#[derive(FromRow)]
pub struct UploadScanEntry {
    pub storage_key: String,
    pub relative_path: String,
    pub chunk_size_bytes: Option<i32>,
}

pub async fn upload_scan_entries(
    pool: &PgPool,
    source_id: Uuid,
    s3: bool,
) -> Result<Vec<UploadScanEntry>> {
    sqlx::query_as(
        r#"
        SELECT storage_key, relative_path, NULL::integer AS chunk_size_bytes
        FROM upload_sessions
        WHERE target_source_id = $1 AND state IN ('pending', 'uploading', 'finalizing')
          AND ($2 OR local_publication_digest IS NOT NULL)
        UNION ALL
        SELECT obj.storage_key, obj.relative_path, keys.chunk_size_bytes
        FROM source_objects obj JOIN file_encryption_keys keys ON keys.source_object_id = obj.id
        WHERE obj.source_id = $1 AND $2
        "#,
    )
    .bind(source_id)
    .bind(s3)
    .fetch_all(pool)
    .await
    .map_err(|err| PrismError::Database(format!("load upload scan paths: {err}")))
}

pub async fn get_source_object(pool: &PgPool, id: Uuid) -> Result<Option<SourceObjectRow>> {
    sqlx::query_as::<_, SourceObjectRow>(
        r#"
        SELECT id, source_id, relative_path, storage_key, filename, size_bytes, ciphertext_size_bytes,
               etag_or_mtime, content_fingerprint, media_hashes, mime_type, detected_kind,
               processing_state, processing_error, is_missing, discovered_at, updated_at
        FROM source_objects
        WHERE id = $1
        "#,
    )
    .bind(id)
    .fetch_optional(pool)
    .await
    .map_err(|e| PrismError::Database(format!("get_source_object failed: {e}")))
}

pub async fn update_source_object_processing(
    pool: &PgPool,
    id: Uuid,
    state: ProcessingState,
    fingerprint: Option<&str>,
    media_hashes: Option<&serde_json::Value>,
    error: Option<&str>,
) -> Result<()> {
    sqlx::query(
        r#"
        UPDATE source_objects
        SET processing_state = $2,
            content_fingerprint = COALESCE($3, content_fingerprint),
            media_hashes = COALESCE($4, media_hashes),
            processing_error = $5,
            updated_at = NOW()
        WHERE id = $1
        "#,
    )
    .bind(id)
    .bind(state.as_str())
    .bind(fingerprint)
    .bind(media_hashes)
    .bind(error)
    .execute(pool)
    .await
    .map_err(|e| PrismError::Database(format!("update_source_object_processing failed: {e}")))?;
    Ok(())
}

pub async fn insert_file_encryption_key(
    executor: impl PgExecutor<'_>,
    source_object_id: Uuid,
    cipher_suite: CipherSuite,
    chunk_size_bytes: i32,
    file_salt: &[u8],
    wrapped_file_key: &[u8],
) -> Result<()> {
    sqlx::query(
        r#"
        INSERT INTO file_encryption_keys (source_object_id, cipher_suite, chunk_size_bytes, file_salt, wrapped_file_key)
        VALUES ($1, $2, $3, $4, $5)
        "#,
    )
    .bind(source_object_id)
    .bind(cipher_suite.as_str())
    .bind(chunk_size_bytes)
    .bind(file_salt)
    .bind(wrapped_file_key)
    .execute(executor)
    .await
    .map_err(|e| PrismError::Database(format!("insert_file_encryption_key failed: {e}")))?;
    Ok(())
}

pub async fn get_file_encryption_key(
    pool: &PgPool,
    source_object_id: Uuid,
) -> Result<Option<FileEncryptionKeyRow>> {
    sqlx::query_as::<_, FileEncryptionKeyRow>(
        r#"
        SELECT source_object_id, cipher_suite, chunk_size_bytes, file_salt, wrapped_file_key, kek_version, created_at
        FROM file_encryption_keys
        WHERE source_object_id = $1
        "#,
    )
    .bind(source_object_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| PrismError::Database(format!("get_file_encryption_key failed: {e}")))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemLinkState {
    Created,
    AwaitingProbe,
    Filed,
}

async fn existing_item_for_object<'db>(
    executor: impl sqlx::PgExecutor<'db>,
    library_id: Uuid,
    object_id: Uuid,
) -> Result<Option<(Uuid, Uuid, ItemLinkState)>> {
    sqlx::query_as::<_, (Uuid, Uuid, bool)>(
        r#"
        SELECT mf.item_id, mf.id, mi.identification_state = 'pending' AND NOT mi.metadata_locked
        FROM media_files mf
        JOIN media_items mi ON mi.id = mf.item_id
        WHERE mf.source_object_id = $1 AND mi.library_id = $2
        ORDER BY mf.created_at, mf.id
        LIMIT 1
        "#,
    )
    .bind(object_id)
    .bind(library_id)
    .fetch_optional(executor)
    .await
    .map(|link| {
        link.map(|(item, file, pending)| {
            let state = if pending {
                ItemLinkState::AwaitingProbe
            } else {
                ItemLinkState::Filed
            };
            (item, file, state)
        })
    })
    .map_err(|error| PrismError::Database(format!("lookup existing media_file failed: {error}")))
}

/// Ensures a newly discovered `source_object` has an immediately playable `media_item` +
/// `media_file` entry inside `library_id` (showing by filename in Pending Processing!).
pub async fn ensure_pending_item_for_object(
    pool: &PgPool,
    library_id: Uuid,
    object: &SourceObjectRow,
) -> Result<(Uuid, Uuid, ItemLinkState)> {
    if let Some(link) = existing_item_for_object(pool, library_id, object.id).await? {
        return Ok(link);
    }

    let tx = lock_discovered_object(pool, object.id).await?;
    ensure_link_under_lock(tx, library_id, object).await
}

pub async fn scan_item_link(
    pool: &PgPool,
    library_id: Uuid,
    object: &SourceObjectRow,
    discovery: Discovery,
) -> Result<Option<ItemLinkState>> {
    if discovery != Discovery::Unchanged || object.detected_kind != "video" {
        let (_, _, link) = ensure_pending_item_for_object(pool, library_id, object).await?;
        return Ok(Some(link));
    }
    if let Some((_, _, link)) = existing_item_for_object(pool, library_id, object.id).await? {
        return Ok(Some(link));
    }
    let mut tx = lock_discovered_object(pool, object.id).await?;
    let excluded: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM release_sample_exclusions
         WHERE source_object_id = $1 AND library_id = $2 AND size_bytes = $3
           AND etag_or_mtime IS NOT DISTINCT FROM $4)",
    )
    .bind(object.id)
    .bind(library_id)
    .bind(object.size_bytes)
    .bind(&object.etag_or_mtime)
    .fetch_one(&mut *tx)
    .await
    .map_err(|error| PrismError::Database(format!("check release sample failed: {error}")))?;
    if excluded {
        return Ok(None);
    }
    let (_, _, link) = ensure_link_under_lock(tx, library_id, object).await?;
    Ok(Some(link))
}

async fn lock_discovered_object(
    pool: &PgPool,
    object_id: Uuid,
) -> Result<sqlx::Transaction<'_, sqlx::Postgres>> {
    let mut tx = pool
        .begin()
        .await
        .map_err(|error| PrismError::Database(format!("begin pending item failed: {error}")))?;
    sqlx::query("SELECT id FROM source_objects WHERE id = $1 FOR NO KEY UPDATE")
        .bind(object_id)
        .fetch_one(&mut *tx)
        .await
        .map_err(|error| PrismError::Database(format!("lock discovered object failed: {error}")))?;
    Ok(tx)
}

async fn ensure_link_under_lock(
    mut tx: sqlx::Transaction<'_, sqlx::Postgres>,
    library_id: Uuid,
    object: &SourceObjectRow,
) -> Result<(Uuid, Uuid, ItemLinkState)> {
    if let Some(link) = existing_item_for_object(&mut *tx, library_id, object.id).await? {
        tx.commit().await.map_err(|error| {
            PrismError::Database(format!("release discovered object failed: {error}"))
        })?;
        return Ok(link);
    }

    let item_kind = match object.detected_kind.as_str() {
        "video" => ItemKind::UnclassifiedVideo,
        "audio" => ItemKind::UnclassifiedAudio,
        "ebook" => ItemKind::UnclassifiedEbook,
        _ => ItemKind::Unknown,
    };
    let item_id = prism_core::new_id();
    let file_id = prism_core::new_id();
    let sort_title = object.filename.to_ascii_lowercase();

    sqlx::query(
        r#"
        INSERT INTO media_items (id, library_id, item_kind, client_tab, identification_state, title, sort_title)
        VALUES ($1, $2, $3, $4, $5, $6, $7)
        "#,
    )
    .bind(item_id)
    .bind(library_id)
    .bind(item_kind.as_str())
    .bind(ClientTab::Pending.as_str())
    .bind(IdentificationState::Pending.as_str())
    .bind(&object.filename)
    .bind(&sort_title)
    .execute(&mut *tx)
    .await
    .map_err(|e| PrismError::Database(format!("insert pending media_item failed: {e}")))?;

    sqlx::query(
        r#"
        WITH cleared AS (
            DELETE FROM release_sample_exclusions WHERE source_object_id = $3 AND library_id = $5
        )
        INSERT INTO media_files (id, item_id, source_object_id, role, is_default)
        VALUES ($1, $2, $3, $4, TRUE)
        "#,
    )
    .bind(file_id)
    .bind(item_id)
    .bind(object.id)
    .bind(MediaFileRole::Primary.as_str())
    .bind(library_id)
    .execute(&mut *tx)
    .await
    .map_err(|e| PrismError::Database(format!("insert media_file failed: {e}")))?;

    tx.commit()
        .await
        .map_err(|e| PrismError::Database(format!("commit pending item failed: {e}")))?;

    Ok((item_id, file_id, ItemLinkState::Created))
}

/// Adds another pending item on an object's file in `library_id`, for a file that holds more
/// than one title (a multi-episode file's further episodes). Its primary media file copies the
/// stream details and length already read from the object.
pub async fn add_item_for_object(
    pool: &PgPool,
    library_id: Uuid,
    source_object_id: Uuid,
    title: &str,
) -> Result<Uuid> {
    let item_id = prism_core::new_id();
    let file_id = prism_core::new_id();
    let mut tx = pool
        .begin()
        .await
        .map_err(|e| PrismError::Database(format!("begin tx failed: {e}")))?;

    sqlx::query(
        r#"
        INSERT INTO media_items (id, library_id, item_kind, client_tab, identification_state, title, sort_title, duration_ms)
        VALUES ($1, $2, $3, $4, $5, $6, LOWER($6),
                (SELECT mi.duration_ms FROM media_files mf JOIN media_items mi ON mi.id = mf.item_id
                 WHERE mf.source_object_id = $7 AND mi.duration_ms IS NOT NULL LIMIT 1))
        "#,
    )
    .bind(item_id)
    .bind(library_id)
    .bind(ItemKind::UnclassifiedVideo.as_str())
    .bind(ClientTab::Pending.as_str())
    .bind(IdentificationState::Pending.as_str())
    .bind(title)
    .bind(source_object_id)
    .execute(&mut *tx)
    .await
    .map_err(|e| PrismError::Database(format!("insert extra media_item failed: {e}")))?;

    let copied = sqlx::query(
        r#"
        INSERT INTO media_files (id, item_id, source_object_id, role, is_default, container,
                                 video_codec, audio_codec, width, height, hdr_format, bitrate_bps,
                                 sample_rate, bit_depth, channels, language, probe_data)
        SELECT $1, $2, $3, $4, TRUE, container, video_codec, audio_codec, width, height,
               hdr_format, bitrate_bps, sample_rate, bit_depth, channels, language, probe_data
        FROM media_files
        WHERE source_object_id = $3 AND role = $4
        ORDER BY created_at
        LIMIT 1
        "#,
    )
    .bind(file_id)
    .bind(item_id)
    .bind(source_object_id)
    .bind(MediaFileRole::Primary.as_str())
    .execute(&mut *tx)
    .await
    .map_err(|e| PrismError::Database(format!("copy media_file failed: {e}")))?;
    if copied.rows_affected() == 0 {
        sqlx::query(
            "INSERT INTO media_files (id, item_id, source_object_id, role, is_default)
             VALUES ($1, $2, $3, $4, TRUE)",
        )
        .bind(file_id)
        .bind(item_id)
        .bind(source_object_id)
        .bind(MediaFileRole::Primary.as_str())
        .execute(&mut *tx)
        .await
        .map_err(|e| PrismError::Database(format!("insert media_file failed: {e}")))?;
    }

    tx.commit()
        .await
        .map_err(|e| PrismError::Database(format!("commit extra item failed: {e}")))?;
    Ok(item_id)
}

#[allow(clippy::too_many_arguments)]
pub async fn create_media_item(
    pool: &PgPool,
    library_id: Uuid,
    parent_id: Option<Uuid>,
    item_kind: ItemKind,
    client_tab: ClientTab,
    identification_state: IdentificationState,
    title: &str,
    overview: Option<&str>,
    year: Option<i32>,
    duration_ms: Option<i64>,
    external_ids: &serde_json::Value,
) -> Result<MediaItemRow> {
    let id = prism_core::new_id();
    let sort_title = title.to_ascii_lowercase();
    sqlx::query_as::<_, MediaItemRow>(
        r#"
        INSERT INTO media_items (
            id, library_id, parent_id, item_kind, client_tab, identification_state,
            title, sort_title, overview, year, duration_ms, external_ids
        )
        VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)
        RETURNING id, library_id, parent_id, item_kind, client_tab, identification_state,
                  title, sort_title, original_title, overview, release_date, year, duration_ms,
                  rating_community, content_rating, external_ids, poster_artifact_id,
                  backdrop_artifact_id, trickplay_vtt_artifact_id, trickplay_sprite_artifact_id,
                  metadata_locked, added_at, updated_at
        "#,
    )
    .bind(id)
    .bind(library_id)
    .bind(parent_id)
    .bind(item_kind.as_str())
    .bind(client_tab.as_str())
    .bind(identification_state.as_str())
    .bind(title)
    .bind(&sort_title)
    .bind(overview)
    .bind(year)
    .bind(duration_ms)
    .bind(external_ids)
    .fetch_one(pool)
    .await
    .map_err(|e| PrismError::Database(format!("create_media_item failed: {e}")))
}

pub async fn get_media_item(pool: &PgPool, item_id: Uuid) -> Result<Option<MediaItemRow>> {
    sqlx::query_as::<_, MediaItemRow>(
        r#"
        SELECT id, library_id, parent_id, item_kind, client_tab, identification_state,
               title, sort_title, original_title, overview, release_date, year, duration_ms,
               rating_community, content_rating, external_ids, poster_artifact_id,
               backdrop_artifact_id, trickplay_vtt_artifact_id, trickplay_sprite_artifact_id,
               metadata_locked, added_at, updated_at
        FROM media_items
        WHERE id = $1
        "#,
    )
    .bind(item_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| PrismError::Database(format!("get_media_item failed: {e}")))
}

/// Many items in one query, in no particular order; ids that don't exist are left out.
pub async fn get_media_items(pool: &PgPool, item_ids: &[Uuid]) -> Result<Vec<MediaItemRow>> {
    if item_ids.is_empty() {
        return Ok(Vec::new());
    }
    sqlx::query_as::<_, MediaItemRow>(
        r#"
        SELECT id, library_id, parent_id, item_kind, client_tab, identification_state,
               title, sort_title, original_title, overview, release_date, year, duration_ms,
               rating_community, content_rating, external_ids, poster_artifact_id,
               backdrop_artifact_id, trickplay_vtt_artifact_id, trickplay_sprite_artifact_id,
               metadata_locked, added_at, updated_at
        FROM media_items
        WHERE id = ANY($1)
        "#,
    )
    .bind(item_ids)
    .fetch_all(pool)
    .await
    .map_err(|e| PrismError::Database(format!("get_media_items failed: {e}")))
}

/// The source's present videos, for matching sidecar subtitles to them.
pub async fn list_source_videos(pool: &PgPool, source_id: Uuid) -> Result<Vec<SourceObjectRow>> {
    sqlx::query_as::<_, SourceObjectRow>(
        "SELECT * FROM source_objects WHERE source_id = $1 AND detected_kind = 'video' AND is_missing = FALSE",
    )
    .bind(source_id)
    .fetch_all(pool)
    .await
    .map_err(|e| PrismError::Database(format!("list_source_videos failed: {e}")))
}

/// Files a sidecar subtitle object under every item that plays `video_object_id`, with the tags
/// its file name carries. Re-running updates the tags. Returns how many rows were written.
#[allow(clippy::too_many_arguments)]
pub async fn attach_subtitle_file(
    pool: &PgPool,
    video_object_id: Uuid,
    subtitle_object_id: Uuid,
    language: Option<&str>,
    is_forced: bool,
    is_sdh: bool,
    is_default: bool,
) -> Result<u64> {
    // Keep the video on the selected item until its subtitle is attached. A concurrent
    // version merge locks these links first and moves existing subtitles with them.
    let mut tx = pool
        .begin()
        .await
        .map_err(|e| PrismError::Database(format!("begin subtitle attachment: {e}")))?;
    let items: Vec<Uuid> = sqlx::query_scalar(
        "SELECT item_id FROM media_files
         WHERE source_object_id = $1 AND role IN ('primary', 'version') ORDER BY id FOR SHARE",
    )
    .bind(video_object_id)
    .fetch_all(&mut *tx)
    .await
    .map_err(|e| PrismError::Database(format!("subtitle item lookup failed: {e}")))?;
    let mut written = 0;
    for item_id in items {
        written += sqlx::query(
            r#"
            INSERT INTO media_files (id, item_id, source_object_id, role, language, is_forced, is_sdh, is_default)
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
            ON CONFLICT (item_id, source_object_id) DO UPDATE
               SET language = EXCLUDED.language, is_forced = EXCLUDED.is_forced,
                   is_sdh = EXCLUDED.is_sdh, is_default = EXCLUDED.is_default
             WHERE media_files.role = 'subtitle'
            "#,
        )
        .bind(prism_core::new_id())
        .bind(item_id)
        .bind(subtitle_object_id)
        .bind(MediaFileRole::Subtitle.as_str())
        .bind(language)
        .bind(is_forced)
        .bind(is_sdh)
        .bind(is_default)
        .execute(&mut *tx)
        .await
        .map_err(|e| PrismError::Database(format!("attach subtitle failed: {e}")))?
        .rows_affected();
    }
    tx.commit()
        .await
        .map_err(|e| PrismError::Database(format!("commit subtitle attachment: {e}")))?;
    Ok(written)
}

pub async fn playback_file_attached(
    pool: &PgPool,
    library_id: Uuid,
    item_id: Uuid,
    file_id: Uuid,
) -> Result<bool> {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM attached_media_files
                        WHERE library_id = $1 AND item_id = $2 AND id = $3)",
    )
    .bind(library_id)
    .bind(item_id)
    .bind(file_id)
    .fetch_one(pool)
    .await
    .map_err(|error| PrismError::Database(format!("playback_file_attached failed: {error}")))
}

pub async fn list_media_files_for_item(
    pool: &PgPool,
    item_id: Uuid,
) -> Result<Vec<MediaFileJoinedRow>> {
    sqlx::query_as::<_, MediaFileJoinedRow>(
        r#"
        SELECT * FROM attached_media_files mf
        WHERE mf.item_id = $1
        ORDER BY (mf.role = 'subtitle'), mf.is_default DESC, mf.created_at ASC
        "#,
    )
    .bind(item_id)
    .fetch_all(pool)
    .await
    .map_err(|e| PrismError::Database(format!("list_media_files_for_item failed: {e}")))
}

pub async fn get_media_file_joined(
    pool: &PgPool,
    file_id: Uuid,
) -> Result<Option<MediaFileJoinedRow>> {
    sqlx::query_as::<_, MediaFileJoinedRow>("SELECT * FROM attached_media_files WHERE id = $1")
        .bind(file_id)
        .fetch_optional(pool)
        .await
        .map_err(|e| PrismError::Database(format!("get_media_file_joined failed: {e}")))
}

/// The (first) media file made from a source object.
pub async fn get_media_file_for_source_object(
    pool: &PgPool,
    source_object_id: Uuid,
) -> Result<Option<MediaFileJoinedRow>> {
    sqlx::query_as::<_, MediaFileJoinedRow>(
        r#"
        SELECT * FROM attached_media_files WHERE source_object_id = $1
        ORDER BY (role = 'primary') DESC, created_at, id
        LIMIT 1
        "#,
    )
    .bind(source_object_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| PrismError::Database(format!("get_media_file_for_source_object failed: {e}")))
}

// Both the queue and the home badges count each (object, library) once, even
// when the object has several media files or its source is shared.
const PENDING_FROM: &str = r#"
        FROM source_objects so
        JOIN library_sources ls ON ls.source_id = so.source_id
        LEFT JOIN (
            SELECT mf.source_object_id, mi.id AS item_id, mi.library_id, mi.client_tab,
                   mi.identification_state, mi.item_kind, mi.title
            FROM media_files mf
            JOIN media_items mi ON mi.id = mf.item_id
        ) m ON m.source_object_id = so.id AND m.library_id = ls.library_id
        WHERE ls.library_id = ANY($1)
          AND so.is_missing = FALSE
          AND so.detected_kind IN ('video', 'audio', 'ebook', 'unknown')
          AND (m.item_id IS NOT NULL OR so.detected_kind = 'unknown')
          -- Not processed, not filed, or filed without an identity (e.g. "Untitled PDF").
          AND (so.processing_state <> 'ready' OR m.client_tab = 'pending' OR m.item_id IS NULL
               OR m.identification_state = 'uncategorized')
"#;

pub async fn count_pending_objects_for_libraries<'db>(
    executor: impl sqlx::PgExecutor<'db>,
    library_ids: &[Uuid],
) -> Result<i64> {
    if library_ids.is_empty() {
        return Ok(0);
    }
    // The three homes only need the count. Leave suggestions, metadata and paths on the server.
    sqlx::query_scalar(&format!(
        "SELECT COUNT(*) FROM (SELECT DISTINCT so.id, ls.library_id {PENDING_FROM}) pending"
    ))
    .bind(library_ids)
    .fetch_one(executor)
    .await
    .map_err(|e| PrismError::Database(format!("count_pending_objects failed: {e}")))
}

pub async fn list_pending_objects_for_libraries<'db>(
    executor: impl sqlx::PgExecutor<'db>,
    library_ids: &[Uuid],
) -> Result<Vec<PendingJoinedRow>> {
    if library_ids.is_empty() {
        return Ok(Vec::new());
    }
    sqlx::query_as::<_, PendingJoinedRow>(&format!(
        r#"
        SELECT DISTINCT ON (so.id, ls.library_id)
               so.id AS source_object_id,
               m.item_id AS item_id,
               ls.library_id AS library_id,
               so.source_id,
               so.filename,
               so.relative_path,
               so.size_bytes,
               so.detected_kind,
               so.processing_state,
               so.processing_error,
               so.discovered_at,
               (SELECT COUNT(*) FROM identify_suggestions s WHERE s.source_object_id = so.id) AS suggestion_count,
               m.item_kind,
               m.title AS guess_title,
               COALESCE(
                   (SELECT NULLIF(COALESCE(t.artist_name, t.album_artist), '')
                      FROM music_track_details t WHERE t.item_id = m.item_id),
                   (SELECT e.author FROM ebook_details e WHERE e.item_id = m.item_id),
                   (SELECT a.author FROM audiobook_details a WHERE a.item_id = m.item_id)
               ) AS guess_artist,
               (SELECT NULLIF(t.album_name, '') FROM music_track_details t
                 WHERE t.item_id = m.item_id) AS guess_album
        {PENDING_FROM}
        ORDER BY so.id, ls.library_id, so.discovered_at DESC
        "#,
    ))
    .bind(library_ids)
    .fetch_all(executor)
    .await
    .map_err(|e| PrismError::Database(format!("list_pending_objects failed: {e}")))
}

pub async fn list_items_for_library(
    pool: &PgPool,
    library_id: Uuid,
    tab: Option<&str>,
    kind: Option<&str>,
    restrictions: &ContentRestrictions,
) -> Result<Vec<MediaItemRow>> {
    let (rank, unrated) = restrictions.sql_binds();
    sqlx::query_as::<_, MediaItemRow>(&format!(
        r#"
        SELECT id, library_id, parent_id, item_kind, client_tab, identification_state,
               title, sort_title, original_title, overview, release_date, year, duration_ms,
               rating_community, content_rating, external_ids, poster_artifact_id,
               backdrop_artifact_id, trickplay_vtt_artifact_id, trickplay_sprite_artifact_id,
               metadata_locked, added_at, updated_at
        FROM media_items
        WHERE library_id = $1
          AND ($2::text IS NULL OR client_tab = $2)
          AND ($3::text IS NULL OR item_kind = $3)
          AND {}
        ORDER BY added_at DESC
        LIMIT 200
        "#,
        visibility_for_kind("media_items.id", 4, kind)
    ))
    .bind(library_id)
    .bind(tab)
    .bind(kind)
    .bind(rank)
    .bind(unrated)
    .fetch_all(pool)
    .await
    .map_err(|e| PrismError::Database(format!("list_items_for_library failed: {e}")))
}

/// An item's seasons, episodes, tracks or other children, without its extras.
pub async fn list_children_items(
    pool: &PgPool,
    parent_id: Uuid,
    restrictions: &ContentRestrictions,
) -> Result<Vec<MediaItemRow>> {
    list_child_rows(pool, parent_id, false, restrictions).await
}

/// A movie's or show's extras (trailers, featurettes…), by title.
pub async fn list_extra_items(
    pool: &PgPool,
    parent_id: Uuid,
    restrictions: &ContentRestrictions,
) -> Result<Vec<MediaItemRow>> {
    list_child_rows(pool, parent_id, true, restrictions).await
}

async fn list_child_rows(
    pool: &PgPool,
    parent_id: Uuid,
    extras: bool,
    restrictions: &ContentRestrictions,
) -> Result<Vec<MediaItemRow>> {
    let (rank, unrated) = restrictions.sql_binds();
    sqlx::query_as::<_, MediaItemRow>(&format!(
        r#"
        SELECT mi.id, mi.library_id, mi.parent_id, mi.item_kind, mi.client_tab, mi.identification_state,
               mi.title, mi.sort_title, mi.original_title, mi.overview, mi.release_date, mi.year, mi.duration_ms,
               mi.rating_community, mi.content_rating, mi.external_ids, mi.poster_artifact_id,
               mi.backdrop_artifact_id, mi.trickplay_vtt_artifact_id, mi.trickplay_sprite_artifact_id,
               mi.metadata_locked, mi.added_at, mi.updated_at
        FROM media_items mi
        LEFT JOIN season_details sd ON sd.item_id = mi.id
        LEFT JOIN episode_details ed ON ed.item_id = mi.id
        LEFT JOIN music_track_details mt ON mt.item_id = mi.id
        WHERE mi.parent_id = $1 AND (mi.item_kind = 'extra') = $4 AND {}
        ORDER BY COALESCE(sd.season_number, ed.season_number, 0) ASC,
                 COALESCE(ed.episode_number, 0) ASC,
                 COALESCE(mt.disc_number, 1), mt.track_number NULLS LAST,
                 mi.sort_title, mi.id
        "#,
        visibility_predicate("mi.id", 2)
    ))
    .bind(parent_id)
    .bind(rank)
    .bind(unrated)
    .bind(extras)
    .fetch_all(pool)
    .await
    .map_err(|e| PrismError::Database(format!("list_children_items failed: {e}")))
}

/// `e` can play now: one of its files is there, on a source attached to its library.
pub(super) const PLAYABLE: &str = "EXISTS (SELECT 1 FROM attached_media_files f WHERE f.item_id = e.id \
     AND f.role IN ('primary', 'version') AND NOT f.is_missing)";

/// The show of each episode `e`, whether it is filed under a season or the show itself.
const EPISODE_SHOW: &str =
    "LEFT JOIN media_items season ON season.id = e.parent_id AND season.item_kind = 'season' \
     JOIN media_items show ON show.id = COALESCE(season.parent_id, e.parent_id) AND show.item_kind = 'series'";

/// `e` belongs to the show with id `show`, filed under one of its seasons or the show itself. One
/// list of parents, because an `OR` of the two would read every episode there is.
pub(super) fn episode_of(show: &str) -> String {
    format!(
        "e.parent_id = ANY (ARRAY(SELECT s.id FROM media_items s \
         WHERE s.parent_id = {show} AND s.item_kind = 'season') || {show})"
    )
}

/// Up Next: for each show the profile finished an episode of, the first unfinished episode after
/// it that can play, most recently watched show first. Specials (season 0) are never next and
/// don't move the place. When the next episode is partly watched, Continue Watching has it, so the
/// show isn't here.
pub async fn list_up_next(
    pool: &PgPool,
    scope: ProfileScope,
    library_ids: &[Uuid],
    restrictions: &ContentRestrictions,
    limit: i64,
) -> Result<Vec<MediaItemRow>> {
    let (rank, unrated) = restrictions.sql_binds();
    sqlx::query_as::<_, MediaItemRow>(&format!(
        r#"
        WITH finished AS (
            SELECT DISTINCT ON (show.id) show.id AS show_id, ed.season_number, ed.episode_number,
                   MAX(pp.last_played_at) OVER (PARTITION BY show.id) AS last_played
            FROM playback_progress pp
            JOIN media_items e ON e.id = pp.item_id AND e.item_kind = 'episode'
            JOIN episode_details ed ON ed.item_id = e.id
            {EPISODE_SHOW}
            WHERE pp.profile_key = $1 AND pp.completed AND show.library_id = ANY($2) AND {show_visible}
            ORDER BY show.id, ed.season_number = 0, pp.last_played_at DESC,
                     ed.season_number DESC, ed.episode_number DESC
        )
        SELECT mi.id, mi.library_id, mi.parent_id, mi.item_kind, mi.client_tab, mi.identification_state,
               mi.title, mi.sort_title, mi.original_title, mi.overview, mi.release_date, mi.year, mi.duration_ms,
               mi.rating_community, mi.content_rating, mi.external_ids, mi.poster_artifact_id,
               mi.backdrop_artifact_id, mi.trickplay_vtt_artifact_id, mi.trickplay_sprite_artifact_id,
               mi.metadata_locked, mi.added_at, mi.updated_at
        FROM (SELECT * FROM finished ORDER BY last_played DESC, show_id) place
        CROSS JOIN LATERAL (
            SELECT e.id, COALESCE(pp.position_ms, 0) > 0 AS started
            FROM media_items e
            JOIN episode_details ed ON ed.item_id = e.id
            LEFT JOIN playback_progress pp ON pp.item_id = e.id AND pp.profile_key = $1
            WHERE e.item_kind = 'episode' AND {of_show} AND ed.season_number > 0
              AND (ed.season_number, ed.episode_number) > (place.season_number, place.episode_number)
              AND NOT COALESCE(pp.completed, FALSE)
              AND {PLAYABLE} AND {visible}
            ORDER BY ed.season_number, ed.episode_number, e.sort_title, e.id
            LIMIT 1
        ) next
        JOIN media_items mi ON mi.id = next.id
        WHERE NOT next.started
        ORDER BY place.last_played DESC, place.show_id
        LIMIT $5
        "#,
        show_visible = rating_predicate("show.id", 3),
        of_show = episode_of("place.show_id"),
        visible = rating_predicate("e.id", 3),
    ))
    .bind(scope.key())
    .bind(library_ids)
    .bind(rank)
    .bind(unrated)
    .bind(limit)
    .fetch_all(pool)
    .await
    .map_err(|e| PrismError::Database(format!("list_up_next failed: {e}")))
}

/// Where a show's page starts: the episode played last when it is partly watched, else the first
/// unfinished one after it, else the first unfinished, else the first. Only episodes that can play;
/// never a special.
pub async fn next_episode(
    pool: &PgPool,
    scope: ProfileScope,
    show_id: Uuid,
    restrictions: &ContentRestrictions,
) -> Result<Option<MediaItemRow>> {
    let (rank, unrated) = restrictions.sql_binds();
    sqlx::query_as::<_, MediaItemRow>(&format!(
        r#"
        WITH episodes AS (
            SELECT e.id, e.sort_title, ed.season_number AS season, ed.episode_number AS number,
                   COALESCE(pp.completed, FALSE) AS done,
                   NOT COALESCE(pp.completed, TRUE) AND pp.position_ms > 0 AS started,
                   pp.last_played_at, {PLAYABLE} AND {visible} AS playable
            FROM media_items e
            JOIN episode_details ed ON ed.item_id = e.id
            LEFT JOIN playback_progress pp ON pp.item_id = e.id AND pp.profile_key = $1
            WHERE e.item_kind = 'episode' AND {of_show} AND ed.season_number > 0
        ), last AS (
            SELECT id, season, number FROM episodes WHERE done OR started
            ORDER BY last_played_at DESC, season DESC, number DESC LIMIT 1
        )
        SELECT mi.id, mi.library_id, mi.parent_id, mi.item_kind, mi.client_tab, mi.identification_state,
               mi.title, mi.sort_title, mi.original_title, mi.overview, mi.release_date, mi.year, mi.duration_ms,
               mi.rating_community, mi.content_rating, mi.external_ids, mi.poster_artifact_id,
               mi.backdrop_artifact_id, mi.trickplay_vtt_artifact_id, mi.trickplay_sprite_artifact_id,
               mi.metadata_locked, mi.added_at, mi.updated_at
        FROM episodes ep
        LEFT JOIN last ON TRUE
        JOIN media_items mi ON mi.id = ep.id
        WHERE ep.playable
        ORDER BY COALESCE(ep.started AND ep.id = last.id, FALSE) DESC,
                 COALESCE(NOT ep.done AND (ep.season, ep.number) > (last.season, last.number), FALSE) DESC,
                 ep.done, ep.season, ep.number, ep.sort_title, ep.id
        LIMIT 1
        "#,
        of_show = episode_of("$2::uuid"),
        visible = rating_predicate("e.id", 3),
    ))
    .bind(scope.key())
    .bind(show_id)
    .bind(rank)
    .bind(unrated)
    .fetch_optional(pool)
    .await
    .map_err(|e| PrismError::Database(format!("next_episode failed: {e}")))
}

/// The title of each episode's show, for the shows the profile may see.
pub async fn list_show_titles(
    pool: &PgPool,
    episode_ids: &[Uuid],
    restrictions: &ContentRestrictions,
) -> Result<Vec<(Uuid, String)>> {
    let (rank, unrated) = restrictions.sql_binds();
    sqlx::query_as(&format!(
        "SELECT e.id, show.title FROM media_items e {EPISODE_SHOW}
         WHERE e.id = ANY($1) AND e.item_kind = 'episode' AND {}",
        rating_predicate("show.id", 2)
    ))
    .bind(episode_ids)
    .bind(rank)
    .bind(unrated)
    .fetch_all(pool)
    .await
    .map_err(|e| PrismError::Database(format!("list_show_titles failed: {e}")))
}

/// A search result. An episode carries its show's name when the profile may see the show.
#[derive(Debug, Clone, FromRow)]
pub struct SearchRow {
    #[sqlx(flatten)]
    pub item: MediaItemRow,
    pub show_title: Option<String>,
}

/// Titles matching `query`, or whose artist, author, narrator or show does. Best first: the exact
/// title, titles starting with it, people, then titles containing it, shows and overviews; newest
/// first within each, with an album ahead of its songs.
pub async fn search_items(
    pool: &PgPool,
    library_ids: &[Uuid],
    query: &str,
    tab: Option<&str>,
    restrictions: &ContentRestrictions,
) -> Result<Vec<SearchRow>> {
    let query = query.split_whitespace().collect::<Vec<_>>().join(" ");
    if library_ids.is_empty() || query.is_empty() {
        return Ok(Vec::new());
    }
    let mut pattern = String::from("%");
    for c in query.chars() {
        if matches!(c, '%' | '_' | '\\') {
            pattern.push('\\');
        }
        pattern.push(c);
    }
    pattern.push('%');
    let (rank, unrated) = restrictions.sql_binds();
    let has = |column: &str| format!("prism_search_key({column}) LIKE prism_search_key($4)");
    // Every match is ranked before the profile's limits are checked, which only the best ones need:
    // `ranked` is read in order until 50 pass. A detail row counts only for its own kind.
    sqlx::query_as::<_, SearchRow>(&format!(
        r#"
        WITH titles AS (
            SELECT id, item_kind,
                   CASE WHEN prism_search_key($3) IN (name, original) THEN 0
                        WHEN starts_with(name, prism_search_key($3))
                          OR starts_with(original, prism_search_key($3)) THEN 1
                        ELSE 3 END AS rank
            FROM (SELECT id, item_kind, prism_search_key(title) AS name,
                         prism_search_key(original_title) AS original
                  FROM media_items
                  WHERE library_id = ANY($1) AND ({title} OR {original_title})
                  OFFSET 0) named
        ),
        shows AS (
            SELECT id FROM titles WHERE item_kind = 'series' AND {visible_show}
        ),
        hits (item_id, kind, rank) AS (
            SELECT id, item_kind, rank FROM titles
            UNION ALL
            SELECT item_id, 'album', 2 FROM music_album_details WHERE {artist_name}
            UNION ALL
            SELECT item_id, 'track', 2 FROM music_track_details WHERE {artist_name} OR {album_artist}
            UNION ALL
            SELECT item_id, 'audiobook', 2 FROM audiobook_details WHERE {author} OR {narrator}
            UNION ALL
            SELECT item_id, 'ebook', 2 FROM ebook_details WHERE {author}
            UNION ALL
            SELECT item_id, 'podcast_episode', 4 FROM podcast_episode_details WHERE {show_name}
            UNION ALL
            SELECT e.id, 'episode', 4 FROM shows JOIN media_items e ON e.parent_id = shows.id
            UNION ALL
            SELECT e.id, 'episode', 4 FROM shows
            JOIN media_items season ON season.parent_id = shows.id
            JOIN media_items e ON e.parent_id = season.id
            UNION ALL
            SELECT id, item_kind, 5 FROM media_items
            WHERE search_tsv @@ plainto_tsquery('simple', $3)
        ),
        ranked AS (
            SELECT mi.id, MIN(hits.rank) AS rank,
                   mi.item_kind IN ('season', 'episode', 'track') AS part, mi.added_at
            FROM hits JOIN media_items mi ON mi.id = hits.item_id AND mi.item_kind = hits.kind
            WHERE mi.library_id = ANY($1)
              AND ($2::text IS NULL OR mi.client_tab = $2)
              AND mi.item_kind <> 'extra'
            GROUP BY mi.id
            ORDER BY rank, part, mi.added_at DESC, mi.id
        )
        SELECT mi.id, mi.library_id, mi.parent_id, mi.item_kind, mi.client_tab, mi.identification_state,
               mi.title, mi.sort_title, mi.original_title, mi.overview, mi.release_date, mi.year, mi.duration_ms,
               mi.rating_community, mi.content_rating, mi.external_ids, mi.poster_artifact_id,
               mi.backdrop_artifact_id, mi.trickplay_vtt_artifact_id, mi.trickplay_sprite_artifact_id,
               mi.metadata_locked, mi.added_at, mi.updated_at,
               (SELECT show.title FROM media_items parent
                JOIN media_items show ON show.id IN (parent.id, parent.parent_id)
                WHERE mi.item_kind = 'episode' AND parent.id = mi.parent_id
                  AND show.item_kind = 'series' AND {visible_parent}) AS show_title
        FROM ranked JOIN media_items mi ON mi.id = ranked.id
        WHERE {visible}
        ORDER BY ranked.rank, ranked.part, ranked.added_at DESC, ranked.id
        LIMIT 50
        "#,
        title = has("title"),
        original_title = has("original_title"),
        artist_name = has("artist_name"),
        album_artist = has("album_artist"),
        author = has("author"),
        narrator = has("narrator"),
        show_name = has("show_name"),
        visible_show = rating_predicate("titles.id", 5),
        visible_parent = rating_predicate("show.id", 5),
        visible = visibility_predicate("mi.id", 5),
    ))
    .bind(library_ids)
    .bind(tab)
    .bind(&query)
    .bind(&pattern)
    .bind(rank)
    .bind(unrated)
    .fetch_all(pool)
    .await
    .map_err(|e| PrismError::Database(format!("search_items failed: {e}")))
}

/// Keeps a profile's progress write unless the worker already holds a newer one (by device time):
/// a phone or car that syncs late cannot rewind a newer position.
pub async fn upsert_progress(
    pool: &PgPool,
    scope: ProfileScope,
    item_id: Uuid,
    write: &ProgressWrite<'_>,
) -> Result<ProgressOutcome> {
    #[derive(FromRow)]
    struct Kept {
        #[sqlx(flatten)]
        row: ProgressRow,
        applied: bool,
    }
    let kept = sqlx::query_as::<_, Kept>(&format!(
        r#"
        WITH written AS (
            INSERT INTO playback_progress (user_id, profile_id, item_id, position_ms, percent_complete, playback_rate,
                                           completed, play_count, selected_audio_stream, selected_subtitle_stream,
                                           ebook_locator, client_updated_at, last_played_at, updated_at)
            VALUES ($1, $2, $3, $4, $5, $6, $7, CASE WHEN $7 THEN 1 ELSE 0 END, $8, $9, $10,
                    LEAST(COALESCE($11, NOW()), NOW()), NOW(), NOW())
            ON CONFLICT (profile_key, item_id) DO UPDATE
            SET position_ms = EXCLUDED.position_ms,
                percent_complete = EXCLUDED.percent_complete,
                playback_rate = EXCLUDED.playback_rate,
                completed = EXCLUDED.completed,
                play_count = playback_progress.play_count + CASE WHEN EXCLUDED.completed AND NOT playback_progress.completed THEN 1 ELSE 0 END,
                selected_audio_stream = COALESCE(EXCLUDED.selected_audio_stream, playback_progress.selected_audio_stream),
                selected_subtitle_stream = COALESCE(EXCLUDED.selected_subtitle_stream, playback_progress.selected_subtitle_stream),
                ebook_locator = COALESCE(EXCLUDED.ebook_locator, playback_progress.ebook_locator),
                client_updated_at = EXCLUDED.client_updated_at,
                last_played_at = NOW(),
                updated_at = NOW()
            WHERE EXCLUDED.client_updated_at >= playback_progress.client_updated_at
            RETURNING {PROGRESS_COLS}
        )
        SELECT {PROGRESS_COLS}, TRUE AS applied FROM written
        UNION ALL
        SELECT {PROGRESS_COLS}, FALSE AS applied FROM playback_progress
        WHERE profile_key = $12 AND item_id = $3 AND NOT EXISTS (SELECT 1 FROM written)
        "#
    ))
    .bind(scope.user_id)
    .bind(scope.profile_id)
    .bind(item_id)
    .bind(write.position_ms)
    .bind(write.percent_complete)
    .bind(write.playback_rate)
    .bind(write.completed)
    .bind(write.selected_audio_stream)
    .bind(write.selected_subtitle_stream)
    .bind(write.ebook_locator)
    .bind(write.client_updated_at)
    .bind(scope.key())
    .fetch_one(pool)
    .await
    .map_err(|e| PrismError::Database(format!("upsert_progress failed: {e}")))?;
    Ok(ProgressOutcome {
        row: kept.row,
        applied: kept.applied,
    })
}

pub async fn get_progress(
    pool: &PgPool,
    scope: ProfileScope,
    item_id: Uuid,
) -> Result<Option<ProgressRow>> {
    sqlx::query_as::<_, ProgressRow>(&format!(
        "SELECT {PROGRESS_COLS} FROM playback_progress WHERE profile_key = $1 AND item_id = $2"
    ))
    .bind(scope.key())
    .bind(item_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| PrismError::Database(format!("get_progress failed: {e}")))
}

/// The account's most recent progress on an item, whichever profile made it (the admin's
/// now-playing view).
pub async fn latest_progress_any_profile(
    pool: &PgPool,
    user_id: Uuid,
    item_id: Uuid,
) -> Result<Option<ProgressRow>> {
    sqlx::query_as::<_, ProgressRow>(&format!(
        "SELECT {PROGRESS_COLS} FROM playback_progress WHERE user_id = $1 AND item_id = $2
         ORDER BY last_played_at DESC LIMIT 1"
    ))
    .bind(user_id)
    .bind(item_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| PrismError::Database(format!("latest_progress_any_profile failed: {e}")))
}

/// One profile's progress rows for many items in one query.
pub async fn list_progress_for_items(
    pool: &PgPool,
    scope: ProfileScope,
    item_ids: &[Uuid],
) -> Result<Vec<ProgressRow>> {
    if item_ids.is_empty() {
        return Ok(Vec::new());
    }
    sqlx::query_as::<_, ProgressRow>(&format!(
        "SELECT {PROGRESS_COLS} FROM playback_progress WHERE profile_key = $1 AND item_id = ANY($2)"
    ))
    .bind(scope.key())
    .bind(item_ids)
    .fetch_all(pool)
    .await
    .map_err(|e| PrismError::Database(format!("list_progress_for_items failed: {e}")))
}

#[allow(clippy::too_many_arguments)]
pub async fn upsert_content_artifact(
    pool: &PgPool,
    content_fingerprint: &str,
    artifact_kind: ArtifactKind,
    mime_type: &str,
    width: Option<i32>,
    height: Option<i32>,
    cache_path: &str,
    size_bytes: i64,
) -> Result<ContentArtifactRow> {
    let id = prism_core::new_id();
    sqlx::query_as::<_, ContentArtifactRow>(
        r#"
        INSERT INTO content_artifacts (id, content_fingerprint, artifact_kind, mime_type, width, height, cache_path, size_bytes)
        VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
        ON CONFLICT (content_fingerprint, artifact_kind) DO UPDATE
        SET mime_type = EXCLUDED.mime_type,
            width = EXCLUDED.width,
            height = EXCLUDED.height,
            cache_path = EXCLUDED.cache_path,
            size_bytes = EXCLUDED.size_bytes
        RETURNING id, content_fingerprint, artifact_kind, mime_type, width, height, cache_path, size_bytes, created_at
        "#,
    )
    .bind(id)
    .bind(content_fingerprint)
    .bind(artifact_kind.as_str())
    .bind(mime_type)
    .bind(width)
    .bind(height)
    .bind(cache_path)
    .bind(size_bytes)
    .fetch_one(pool)
    .await
    .map_err(|e| PrismError::Database(format!("upsert_content_artifact failed: {e}")))
}

pub async fn get_content_artifact(pool: &PgPool, id: Uuid) -> Result<Option<ContentArtifactRow>> {
    sqlx::query_as::<_, ContentArtifactRow>(
        r#"
        SELECT id, content_fingerprint, artifact_kind, mime_type, width, height, cache_path, size_bytes, created_at
        FROM content_artifacts
        WHERE id = $1
        "#,
    )
    .bind(id)
    .fetch_optional(pool)
    .await
    .map_err(|e| PrismError::Database(format!("get_content_artifact failed: {e}")))
}

pub async fn can_read_trickplay(
    pool: &PgPool,
    artifact: &ContentArtifactRow,
    libraries: &[Uuid],
    restrictions: &ContentRestrictions,
) -> Result<bool> {
    let (rank, unrated) = restrictions.sql_binds();
    sqlx::query_scalar(&format!(
        "SELECT EXISTS (
            SELECT 1 FROM source_objects so
            JOIN attached_media_files mf ON mf.source_object_id = so.id
            JOIN media_items mi ON mi.id = mf.item_id
            WHERE so.content_fingerprint = $1 AND NOT so.is_missing
              AND mf.role IN ('primary', 'version') AND mi.library_id = ANY($2)
              AND $3 IN (mi.trickplay_sprite_artifact_id, mi.trickplay_vtt_artifact_id)
              AND {}
        )",
        rating_predicate("mi.id", 4)
    ))
    .bind(&artifact.content_fingerprint)
    .bind(libraries)
    .bind(artifact.id)
    .bind(rank)
    .bind(unrated)
    .fetch_one(pool)
    .await
    .map_err(|error| PrismError::Database(format!("can_read_trickplay failed: {error}")))
}

pub enum UploadParent {
    Account(Uuid),
    Source(Uuid),
}

pub async fn check_removal_uploads(
    transaction: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    parent: UploadParent,
) -> Result<()> {
    let (column, id, action) = match parent {
        UploadParent::Account(id) => (
            "user_id",
            id,
            "deleting this account. To revoke access now, disable the account.",
        ),
        UploadParent::Source(id) => (
            "target_source_id",
            id,
            "removing this source. If it expired, wait for cleanup.",
        ),
    };
    let blocked = sqlx::query_as(&format!(
        "SELECT upload.id, upload.relative_path, users.username, sources.name, upload.expires_at
         FROM upload_sessions upload
         JOIN users ON users.id = upload.user_id
         JOIN sources ON sources.id = upload.target_source_id
         WHERE upload.{column} = $1 AND upload.state IN ('pending', 'uploading', 'finalizing')
         ORDER BY upload.created_at, upload.id LIMIT 1"
    ))
    .bind(id)
    .fetch_optional(&mut **transaction)
    .await
    .map_err(|err| PrismError::Database(format!("check unfinished uploads: {err}")))?;
    if let Some((upload_id, relative_path, username, source_name, expires_at)) = blocked {
        return Err(PrismError::UploadBlocksRemoval {
            upload: Box::new(prism_core::BlockingUpload {
                upload_id,
                relative_path,
                username,
                source_name,
                expires_at,
            }),
            action,
        });
    }
    Ok(())
}

pub async fn upload_name_taken(
    executor: impl PgExecutor<'_>,
    source_id: Uuid,
    relative_path: &str,
) -> Result<bool> {
    sqlx::query_scalar(
        r#"
        SELECT EXISTS (SELECT 1 FROM source_objects WHERE source_id = $1 AND relative_path = $2)
            OR EXISTS (SELECT 1 FROM upload_sessions
                       WHERE target_source_id = $1 AND relative_path = $2
                         AND state IN ('pending', 'uploading', 'finalizing'))
        "#,
    )
    .bind(source_id)
    .bind(relative_path)
    .fetch_one(executor)
    .await
    .map_err(|err| PrismError::Database(format!("check upload name: {err}")))
}

/// How long an unfinished upload is kept after its last progress.
const UPLOAD_LIFETIME: chrono::Duration = chrono::Duration::hours(24);

/// Reserves the path for upload `id`. None if the path or the id is taken.
#[allow(clippy::too_many_arguments)]
pub async fn try_create_upload_session(
    pool: &PgPool,
    id: Uuid,
    user_id: Uuid,
    target_library_id: Uuid,
    target_source_id: Uuid,
    relative_path: &str,
    storage_key: &str,
    plaintext_size_bytes: i64,
    ciphertext_size_bytes: Option<i64>,
    chunk_size_bytes: i32,
    conflict_policy: &str,
    staging_handle: Option<&str>,
    pre_identified_metadata: Option<&serde_json::Value>,
    wrapped_file_key: Option<&[u8]>,
    file_salt: Option<&[u8]>,
    encryption_chunk_size: Option<i32>,
) -> Result<Option<UploadSessionRow>> {
    let mut tx = pool
        .begin()
        .await
        .map_err(|err| PrismError::Database(format!("begin upload reservation: {err}")))?;
    sqlx::query("SELECT id FROM sources WHERE id = $1 FOR NO KEY UPDATE")
        .bind(target_source_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|err| PrismError::Database(format!("lock upload destination: {err}")))?
        .ok_or_else(|| PrismError::NotFound("upload source was removed".into()))?;
    if upload_name_taken(&mut *tx, target_source_id, relative_path).await? {
        return Ok(None);
    }
    let session = sqlx::query_as::<_, UploadSessionRow>(
        r#"
        INSERT INTO upload_sessions (
            id, user_id, target_library_id, target_source_id, relative_path, storage_key,
            plaintext_size_bytes, ciphertext_size_bytes, chunk_size_bytes, conflict_policy,
            staging_handle, pre_identified_metadata, wrapped_file_key, file_salt,
            encryption_chunk_size, state, expires_at
        )
        VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, 'pending', $16)
        ON CONFLICT (id) DO NOTHING
        RETURNING id, user_id, target_library_id, target_source_id, relative_path, storage_key,
                  plaintext_size_bytes, ciphertext_size_bytes, received_bytes, chunk_size_bytes,
                  conflict_policy, staging_handle, local_publication_digest, pre_identified_metadata, wrapped_file_key,
                  file_salt, encryption_chunk_size, state, error_message, expires_at, created_at
        "#,
    )
    .bind(id)
    .bind(user_id)
    .bind(target_library_id)
    .bind(target_source_id)
    .bind(relative_path)
    .bind(storage_key)
    .bind(plaintext_size_bytes)
    .bind(ciphertext_size_bytes)
    .bind(chunk_size_bytes)
    .bind(conflict_policy)
    .bind(staging_handle)
    .bind(pre_identified_metadata)
    .bind(wrapped_file_key)
    .bind(file_salt)
    .bind(encryption_chunk_size)
    .bind(Utc::now() + UPLOAD_LIFETIME)
    .fetch_optional(&mut *tx)
    .await
    .map_err(|err| {
        if err.as_database_error().is_some_and(|error| error.is_foreign_key_violation()) {
            PrismError::Conflict("upload account or library was removed".into())
        } else {
            PrismError::Database(format!("create_upload_session failed: {err}"))
        }
    })?;
    tx.commit()
        .await
        .map_err(|err| PrismError::Database(format!("commit upload reservation: {err}")))?;
    Ok(session)
}

pub struct UploadMutation {
    tx: sqlx::Transaction<'static, sqlx::Postgres>,
}

pub async fn record_local_upload_digest(
    pool: &PgPool,
    session: &UploadSessionRow,
    digest: &[u8; 32],
) -> Result<()> {
    let recorded = sqlx::query(
        "UPDATE upload_sessions SET local_publication_digest = $2, updated_at = NOW()
         WHERE id = $1 AND state IN ('pending', 'uploading') AND target_library_id = $3
           AND received_bytes = plaintext_size_bytes AND expires_at > clock_timestamp()
           AND (local_publication_digest IS NULL OR local_publication_digest = $2)",
    )
    .bind(session.id)
    .bind(digest.as_slice())
    .bind(session.target_library_id)
    .execute(pool)
    .await
    .map_err(|error| PrismError::Database(format!("record local upload digest: {error}")))?;
    if recorded.rows_affected() == 0 {
        return Err(PrismError::Conflict("upload changed or expired".into()));
    }
    Ok(())
}

/// Whether an unfinished upload made progress after `cutoff`.
pub async fn uploading_since(pool: &PgPool, cutoff: DateTime<Utc>) -> Result<bool> {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM upload_sessions
                        WHERE state IN ('pending', 'uploading') AND expires_at > $1)",
    )
    .bind(cutoff + UPLOAD_LIFETIME)
    .fetch_one(pool)
    .await
    .map_err(|e| PrismError::Database(format!("look for active uploads: {e}")))
}

#[derive(Clone, Copy, PartialEq)]
pub enum UploadCancellation {
    Requested,
    Expired,
}

impl UploadMutation {
    async fn begin(
        pool: &PgPool,
        session: &UploadSessionRow,
        next: UploadState,
        received: i64,
    ) -> Result<Self> {
        let mut tx = pool
            .begin()
            .await
            .map_err(|err| PrismError::Database(format!("begin upload change: {err}")))?;
        let first_chunk =
            next == UploadState::Uploading && session.received_bytes == 0 && received > 0;
        let updated = sqlx::query(
            "UPDATE upload_sessions
             SET received_bytes = $2, state = $3, expires_at = $7,
                 error_message = NULL, updated_at = NOW()
             WHERE id = $1 AND state IN ('pending', 'uploading')
               AND (NOT $6 OR state = 'pending')
               AND received_bytes = $4 AND target_library_id = $5
               AND expires_at > clock_timestamp()",
        )
        .bind(session.id)
        .bind(received)
        .bind(next.as_str())
        .bind(session.received_bytes)
        .bind(session.target_library_id)
        .bind(first_chunk)
        .bind(Utc::now() + UPLOAD_LIFETIME)
        .execute(&mut *tx)
        .await
        .map_err(|err| PrismError::Database(format!("reserve upload change: {err}")))?;
        if updated.rows_affected() == 0 {
            return Err(PrismError::Conflict("upload changed or expired".into()));
        }
        Ok(Self { tx })
    }

    pub async fn append(pool: &PgPool, session: &UploadSessionRow, received: i64) -> Result<Self> {
        Self::begin(pool, session, UploadState::Uploading, received).await
    }

    /// A client that asks for a part's link is still sending, so this keeps the upload open.
    pub async fn reserve_direct(pool: &PgPool, session: &UploadSessionRow) -> Result<()> {
        if session.received_bytes != 0 {
            return Err(PrismError::Conflict(
                "continue this upload with PATCH".into(),
            ));
        }
        Self::begin(pool, session, UploadState::Uploading, 0)
            .await?
            .commit()
            .await
    }

    pub async fn commit(self) -> Result<()> {
        self.tx
            .commit()
            .await
            .map_err(|err| PrismError::Database(format!("commit upload change: {err}")))
    }
}

pub struct UploadCleanup<'session> {
    change: UploadMutation,
    session: &'session UploadSessionRow,
    pub local_publication_digest: Option<Vec<u8>>,
}

impl<'session> UploadCleanup<'session> {
    pub async fn begin(
        pool: &PgPool,
        session: &'session UploadSessionRow,
        reason: UploadCancellation,
    ) -> Result<Option<Self>> {
        let mut tx = pool
            .begin()
            .await
            .map_err(|err| PrismError::Database(format!("begin upload cleanup: {err}")))?;
        let locked = sqlx::query_scalar(
            "SELECT local_publication_digest FROM upload_sessions WHERE id = $1 AND state IN ('pending', 'uploading')
               AND ($2 OR expires_at <= clock_timestamp()) FOR UPDATE",
        )
        .bind(session.id)
        .bind(reason == UploadCancellation::Requested)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|err| PrismError::Database(format!("lock upload for cleanup: {err}")))?;
        Ok(locked.map(|local_publication_digest| Self {
            change: UploadMutation { tx },
            session,
            local_publication_digest,
        }))
    }

    pub async fn abort(mut self) -> Result<()> {
        sqlx::query("UPDATE upload_sessions SET state = 'aborted', error_message = NULL, updated_at = NOW() WHERE id = $1")
            .bind(self.session.id)
            .execute(&mut *self.change.tx).await
            .map_err(|err| PrismError::Database(format!("cancel upload: {err}")))?;
        self.change.commit().await
    }

    pub async fn recover(mut self, version: Option<String>) -> Result<()> {
        sqlx::query(
            "UPDATE upload_sessions SET state = 'completed', received_bytes = $2,
                     error_message = NULL, updated_at = NOW() WHERE id = $1",
        )
        .bind(self.session.id)
        .bind(self.session.stored_size_bytes())
        .execute(&mut *self.change.tx)
        .await
        .map_err(|err| PrismError::Database(format!("recover published upload: {err}")))?;
        super::jobs::enqueue_job(
            &mut *self.change.tx,
            prism_core::JobType::ScanSource,
            serde_json::json!({"source_id": self.session.target_source_id}),
        )
        .await?;
        UploadPublication::prepare(self.change, self.session)
            .await?
            .commit_object(version)
            .await?;
        Ok(())
    }
}

pub struct UploadPublication {
    upload_id: Uuid,
    change: UploadMutation,
    object: SourceObjectRow,
}

impl UploadPublication {
    pub async fn begin(pool: &PgPool, session: &UploadSessionRow) -> Result<Self> {
        let mut change = UploadMutation::begin(
            pool,
            session,
            UploadState::Completed,
            session.stored_size_bytes(),
        )
        .await?;
        super::storage::upload_target(
            &mut *change.tx,
            session.user_id,
            session.target_library_id,
            session.target_source_id,
        )
        .await?;
        Self::prepare(change, session).await
    }

    async fn prepare(mut change: UploadMutation, session: &UploadSessionRow) -> Result<Self> {
        let filename = session.filename();
        let object = insert_object(
            &mut *change.tx,
            session.target_source_id,
            &session.relative_path,
            &session.storage_key,
            filename,
            session.plaintext_size_bytes,
            session.ciphertext_size_bytes,
            None,
            DetectedKind::from_file_name(filename),
        )
        .await?
        .ok_or_else(|| PrismError::Conflict("upload destination already catalogued".into()))?;
        if session.ciphertext_size_bytes.is_some() {
            let (Some(chunk_size), Some(salt), Some(wrapped)) = (
                session.encryption_chunk_size,
                session.file_salt.as_deref(),
                session.wrapped_file_key.as_deref(),
            ) else {
                return Err(PrismError::Conflict(
                    "missing upload encryption data".into(),
                ));
            };
            insert_file_encryption_key(
                &mut *change.tx,
                object.id,
                CipherSuite::Aes256GcmV1,
                chunk_size,
                salt,
                wrapped,
            )
            .await?;
        }
        Ok(Self {
            upload_id: session.id,
            change,
            object,
        })
    }

    async fn commit_object(mut self, version: Option<String>) -> Result<SourceObjectRow> {
        sqlx::query("UPDATE source_objects SET etag_or_mtime = $2 WHERE id = $1")
            .bind(self.object.id)
            .bind(&version)
            .execute(&mut *self.change.tx)
            .await
            .map_err(|err| PrismError::Database(format!("record uploaded version: {err}")))?;
        self.change.commit().await?;
        self.object.etag_or_mtime = version;
        Ok(self.object)
    }
}

pub async fn get_upload_session(pool: &PgPool, id: Uuid) -> Result<Option<UploadSessionRow>> {
    sqlx::query_as::<_, UploadSessionRow>(
        r#"
        SELECT id, user_id, target_library_id, target_source_id, relative_path, storage_key,
               plaintext_size_bytes, ciphertext_size_bytes, received_bytes, chunk_size_bytes,
               conflict_policy, staging_handle, local_publication_digest, pre_identified_metadata, wrapped_file_key,
               file_salt, encryption_chunk_size, state, error_message, expires_at, created_at
        FROM upload_sessions
        WHERE id = $1
        "#,
    )
    .bind(id)
    .fetch_optional(pool)
    .await
    .map_err(|e| PrismError::Database(format!("get_upload_session failed: {e}")))
}

#[cfg(test)]
mod version_tests {
    use super::same_file_version;

    #[test]
    fn local_versions_tolerate_sync_mtime_jitter() {
        // Observed on iCloud Drive after a download + eviction round trip.
        assert!(same_file_version(
            Some("1509091:1796361612533599976"),
            Some("1509091:1796361612533600091")
        ));
        assert!(!same_file_version(
            Some("1509091:1796361612533599976"),
            Some("1509091:1796361612535599976")
        ));
        assert!(!same_file_version(
            Some("1509091:1796361612533599976"),
            Some("1509092:1796361612533599976")
        ));
        assert!(same_file_version(Some("\"abc\""), Some("\"abc\"")));
        assert!(!same_file_version(Some("\"abc\""), Some("\"abd\"")));
        assert!(!same_file_version(None, Some("1:2")));
        assert!(same_file_version(None, None));
    }
}
