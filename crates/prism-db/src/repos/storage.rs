use chrono::{DateTime, Utc};
use prism_core::{AccessMode, ContentType, DriverKind, PrismError, Result, S3FilenameMode};
use sqlx::{FromRow, PgPool};
use uuid::Uuid;

#[derive(Debug, Clone, FromRow)]
pub struct StorageConnectionRow {
    pub id: Uuid,
    pub name: String,
    pub kind: String,
    pub endpoint_url: Option<String>,
    pub region: String,
    pub bucket: String,
    pub encrypted_credentials_blob: Vec<u8>,
    pub path_style: bool,
    pub presign_public_endpoint_url: Option<String>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, FromRow)]
pub struct SourceRow {
    pub id: Uuid,
    pub name: String,
    pub driver_kind: String,
    pub storage_connection_id: Option<Uuid>,
    pub encrypt_s3: bool,
    pub s3_filename_mode: String,
    pub root_path_or_prefix: String,
    pub canonical_locator: String,
    pub access_mode: String,
    pub watch_enabled: bool,
    pub scan_interval_secs: Option<i32>,
    pub last_scanned_at: Option<DateTime<Utc>>,
    pub status: String,
    pub last_error: Option<String>,
    pub created_at: DateTime<Utc>,
    /// Cloud-only files may be downloaded for analysis (tags, probing, fingerprints).
    pub cloud_download_enabled: bool,
}

#[derive(Debug, Clone, FromRow)]
pub struct LibraryRow {
    pub id: Uuid,
    pub name: String,
    pub content_type: String,
    pub description: Option<String>,
    pub default_upload_source_id: Option<Uuid>,
    pub default_upload_subpath: Option<String>,
    pub image_artifact_id: Option<Uuid>,
    pub color: Option<String>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, FromRow)]
pub struct LibrarySourceRow {
    pub library_id: Uuid,
    pub source_id: Uuid,
    pub priority: i32,
    pub include_globs: serde_json::Value,
    pub exclude_globs: serde_json::Value,
    pub allow_uploads: bool,
}

#[derive(FromRow)]
pub struct UploadTarget {
    pub library_id: Uuid,
    #[sqlx(flatten)]
    pub source: SourceRow,
}

fn upload_targets_query(
    user_id: Uuid,
    library_id: Option<Uuid>,
    source_id: Option<Uuid>,
) -> sqlx::query::QueryAs<'static, sqlx::Postgres, UploadTarget, sqlx::postgres::PgArguments> {
    sqlx::query_as::<_, UploadTarget>(
        "SELECT ls.library_id, s.*
         FROM library_sources ls
         JOIN sources s ON s.id = ls.source_id
         JOIN users u ON u.id = $1 AND NOT u.is_disabled
         LEFT JOIN user_library_permissions p ON p.user_id = u.id AND p.library_id = ls.library_id
         WHERE ($2::uuid IS NULL OR ls.library_id = $2) AND ($3::uuid IS NULL OR ls.source_id = $3)
           AND ls.allow_uploads AND s.access_mode = 'read_write'
           AND (u.is_owner OR u.is_admin OR p.access_level = 'read_write')
         ORDER BY ls.priority, ls.added_at, ls.library_id, ls.source_id",
    )
    .bind(user_id)
    .bind(library_id)
    .bind(source_id)
}

pub async fn list_upload_targets(pool: &PgPool, user_id: Uuid) -> Result<Vec<UploadTarget>> {
    upload_targets_query(user_id, None, None)
        .fetch_all(pool)
        .await
        .map_err(|err| PrismError::Database(format!("list upload targets: {err}")))
}

pub async fn upload_target<'executor>(
    executor: impl sqlx::Executor<'executor, Database = sqlx::Postgres>,
    user_id: Uuid,
    library_id: Option<Uuid>,
    source_id: Uuid,
) -> Result<UploadTarget> {
    upload_targets_query(user_id, library_id, Some(source_id))
        .fetch_optional(executor)
        .await
        .map_err(|err| PrismError::Database(format!("resolve upload target: {err}")))?
        .ok_or_else(|| PrismError::Forbidden("uploads are not allowed to this destination".into()))
}

#[allow(clippy::too_many_arguments)]
pub async fn create_storage_connection(
    pool: &PgPool,
    name: &str,
    endpoint_url: Option<&str>,
    region: &str,
    bucket: &str,
    encrypted_credentials_blob: &[u8],
    path_style: bool,
    presign_public_endpoint_url: Option<&str>,
) -> Result<StorageConnectionRow> {
    let id = prism_core::new_id();
    sqlx::query_as::<_, StorageConnectionRow>(
        r#"
        INSERT INTO storage_connections (id, name, kind, endpoint_url, region, bucket, encrypted_credentials_blob, path_style, presign_public_endpoint_url)
        VALUES ($1, $2, 's3', $3, $4, $5, $6, $7, $8)
        RETURNING id, name, kind, endpoint_url, region, bucket, encrypted_credentials_blob, path_style, presign_public_endpoint_url, created_at
        "#,
    )
    .bind(id)
    .bind(name)
    .bind(endpoint_url)
    .bind(region)
    .bind(bucket)
    .bind(encrypted_credentials_blob)
    .bind(path_style)
    .bind(presign_public_endpoint_url)
    .fetch_one(pool)
    .await
    .map_err(|e| PrismError::Database(format!("create_storage_connection failed: {e}")))
}

pub async fn get_storage_connection(
    pool: &PgPool,
    id: Uuid,
) -> Result<Option<StorageConnectionRow>> {
    sqlx::query_as::<_, StorageConnectionRow>(
        r#"
        SELECT id, name, kind, endpoint_url, region, bucket, encrypted_credentials_blob, path_style, presign_public_endpoint_url, created_at
        FROM storage_connections
        WHERE id = $1
        "#,
    )
    .bind(id)
    .fetch_optional(pool)
    .await
    .map_err(|e| PrismError::Database(format!("get_storage_connection failed: {e}")))
}

pub async fn list_storage_connections(pool: &PgPool) -> Result<Vec<StorageConnectionRow>> {
    sqlx::query_as::<_, StorageConnectionRow>(
        r#"
        SELECT id, name, kind, endpoint_url, region, bucket, encrypted_credentials_blob, path_style, presign_public_endpoint_url, created_at
        FROM storage_connections
        ORDER BY created_at ASC
        "#,
    )
    .fetch_all(pool)
    .await
    .map_err(|e| PrismError::Database(format!("list_storage_connections failed: {e}")))
}

#[allow(clippy::too_many_arguments)]
pub async fn create_source(
    pool: &PgPool,
    name: &str,
    driver_kind: DriverKind,
    storage_connection_id: Option<Uuid>,
    encrypt_s3: bool,
    s3_filename_mode: S3FilenameMode,
    root_path_or_prefix: &str,
    canonical_locator: &str,
    access_mode: AccessMode,
    watch_enabled: bool,
) -> Result<SourceRow> {
    let id = prism_core::new_id();
    let effective_encrypt = matches!(driver_kind, DriverKind::S3) && encrypt_s3;
    sqlx::query_as::<_, SourceRow>(
        r#"
        INSERT INTO sources (id, name, driver_kind, storage_connection_id, encrypt_s3, s3_filename_mode, root_path_or_prefix, canonical_locator, access_mode, watch_enabled)
        VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)
        RETURNING id, name, driver_kind, storage_connection_id, encrypt_s3, s3_filename_mode,
                  root_path_or_prefix, canonical_locator, access_mode, watch_enabled,
                  scan_interval_secs, last_scanned_at, status, last_error, created_at,
                  cloud_download_enabled
        "#,
    )
    .bind(id)
    .bind(name)
    .bind(driver_kind.as_str())
    .bind(storage_connection_id)
    .bind(effective_encrypt)
    .bind(s3_filename_mode.as_str())
    .bind(root_path_or_prefix)
    .bind(canonical_locator)
    .bind(access_mode.as_str())
    .bind(watch_enabled)
    .fetch_one(pool)
    .await
    .map_err(|e| PrismError::Database(format!("create_source failed: {e}")))
}

pub async fn get_source(pool: &PgPool, id: Uuid) -> Result<Option<SourceRow>> {
    sqlx::query_as::<_, SourceRow>(
        r#"
        SELECT id, name, driver_kind, storage_connection_id, encrypt_s3, s3_filename_mode,
               root_path_or_prefix, canonical_locator, access_mode, watch_enabled,
               scan_interval_secs, last_scanned_at, status, last_error, created_at,
                  cloud_download_enabled
        FROM sources
        WHERE id = $1
        "#,
    )
    .bind(id)
    .fetch_optional(pool)
    .await
    .map_err(|e| PrismError::Database(format!("get_source failed: {e}")))
}

/// Turns downloading cloud-only files for analysis on or off; `None` when there is no such source.
pub async fn set_source_cloud_download(
    pool: &PgPool,
    id: Uuid,
    enabled: bool,
) -> Result<Option<SourceRow>> {
    sqlx::query("UPDATE sources SET cloud_download_enabled = $2 WHERE id = $1")
        .bind(id)
        .bind(enabled)
        .execute(pool)
        .await
        .map_err(|e| PrismError::Database(format!("set_source_cloud_download failed: {e}")))?;
    get_source(pool, id).await
}

/// Storage that looks for new files by itself, and how often it does.
#[derive(sqlx::FromRow)]
pub struct AutomaticSource {
    pub id: Uuid,
    pub is_local: bool,
    pub root: String,
    interval_secs: i32,
}

impl AutomaticSource {
    pub fn interval(&self) -> chrono::Duration {
        chrono::Duration::seconds(self.interval_secs.max(1).into())
    }
}

/// An hour, unless Admin says otherwise.
pub const DEFAULT_SCAN_INTERVAL_SECS: i32 = 3600;

pub async fn list_automatic_sources(pool: &PgPool) -> Result<Vec<AutomaticSource>> {
    sqlx::query_as(
        "SELECT id, driver_kind = 'local_fs' AS is_local, root_path_or_prefix AS root,
                COALESCE(scan_interval_secs, $1) AS interval_secs
         FROM sources s
         WHERE watch_enabled AND EXISTS (SELECT 1 FROM library_sources WHERE source_id = s.id)
         ORDER BY created_at, id",
    )
    .bind(DEFAULT_SCAN_INTERVAL_SECS)
    .fetch_all(pool)
    .await
    .map_err(|e| PrismError::Database(format!("list_automatic_sources failed: {e}")))
}

/// Whether the storage looks for new files by itself, and every how many seconds. An interval of
/// `None` is the default one. False when there is no such source.
pub async fn set_source_scanning(
    pool: &PgPool,
    id: Uuid,
    automatic: bool,
    interval_secs: Option<i32>,
) -> Result<bool> {
    sqlx::query("UPDATE sources SET watch_enabled = $2, scan_interval_secs = $3 WHERE id = $1")
        .bind(id)
        .bind(automatic)
        .bind(interval_secs)
        .execute(pool)
        .await
        .map(|result| result.rows_affected() > 0)
        .map_err(|e| PrismError::Database(format!("set_source_scanning failed: {e}")))
}

/// Whether the source holding `source_object_id` may download its cloud-only files (true when
/// the object is unknown, so nothing is skipped by mistake).
pub async fn cloud_download_allowed_for_object(
    pool: &PgPool,
    source_object_id: Uuid,
) -> Result<bool> {
    let allowed: Option<bool> = sqlx::query_scalar(
        "SELECT s.cloud_download_enabled FROM source_objects so JOIN sources s ON s.id = so.source_id
         WHERE so.id = $1",
    )
    .bind(source_object_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| PrismError::Database(format!("cloud_download_allowed_for_object failed: {e}")))?;
    Ok(allowed.unwrap_or(true))
}

/// Whether every source holding a file of `item_id` may download its cloud-only files.
pub async fn cloud_download_allowed_for_item(pool: &PgPool, item_id: Uuid) -> Result<bool> {
    let allowed: Option<bool> = sqlx::query_scalar(
        "SELECT bool_and(s.cloud_download_enabled) FROM media_files mf
         JOIN source_objects so ON so.id = mf.source_object_id JOIN sources s ON s.id = so.source_id
         WHERE mf.item_id = $1",
    )
    .bind(item_id)
    .fetch_one(pool)
    .await
    .map_err(|e| PrismError::Database(format!("cloud_download_allowed_for_item failed: {e}")))?;
    Ok(allowed.unwrap_or(true))
}

pub async fn list_sources(pool: &PgPool) -> Result<Vec<SourceRow>> {
    sqlx::query_as::<_, SourceRow>(
        r#"
        SELECT id, name, driver_kind, storage_connection_id, encrypt_s3, s3_filename_mode,
               root_path_or_prefix, canonical_locator, access_mode, watch_enabled,
               scan_interval_secs, last_scanned_at, status, last_error, created_at,
                  cloud_download_enabled
        FROM sources
        ORDER BY created_at ASC
        "#,
    )
    .fetch_all(pool)
    .await
    .map_err(|e| PrismError::Database(format!("list_sources failed: {e}")))
}

pub async fn create_library(
    pool: &PgPool,
    name: &str,
    content_type: ContentType,
    description: Option<&str>,
    default_upload_source_id: Option<Uuid>,
    default_upload_subpath: Option<&str>,
) -> Result<LibraryRow> {
    let id = prism_core::new_id();
    sqlx::query_as::<_, LibraryRow>(
        r#"
        INSERT INTO libraries (id, name, content_type, description, default_upload_source_id, default_upload_subpath)
        VALUES ($1, $2, $3, $4, $5, $6)
        RETURNING id, name, content_type, description, default_upload_source_id, default_upload_subpath, image_artifact_id, color, created_at
        "#,
    )
    .bind(id)
    .bind(name)
    .bind(content_type.as_str())
    .bind(description)
    .bind(default_upload_source_id)
    .bind(default_upload_subpath)
    .fetch_one(pool)
    .await
    .map_err(|e| PrismError::Database(format!("create_library failed: {e}")))
}

/// Renames a library or changes its type, picture or color. `None` leaves a field as is;
/// `Some(None)` clears the picture, color or description.
#[allow(clippy::too_many_arguments)]
pub async fn update_library(
    pool: &PgPool,
    id: Uuid,
    name: Option<&str>,
    content_type: Option<ContentType>,
    description: Option<Option<&str>>,
    image_artifact_id: Option<Option<Uuid>>,
    color: Option<Option<&str>>,
) -> Result<LibraryRow> {
    sqlx::query_as::<_, LibraryRow>(
        r#"
        UPDATE libraries
        SET name = COALESCE($2, name),
            content_type = COALESCE($3, content_type),
            description = CASE WHEN $4 THEN $5 ELSE description END,
            image_artifact_id = CASE WHEN $6 THEN $7 ELSE image_artifact_id END,
            color = CASE WHEN $8 THEN $9 ELSE color END
        WHERE id = $1
        RETURNING id, name, content_type, description, default_upload_source_id, default_upload_subpath, image_artifact_id, color, created_at
        "#,
    )
    .bind(id)
    .bind(name)
    .bind(content_type.map(|c| c.as_str()))
    .bind(description.is_some())
    .bind(description.flatten())
    .bind(image_artifact_id.is_some())
    .bind(image_artifact_id.flatten())
    .bind(color.is_some())
    .bind(color.flatten())
    .fetch_optional(pool)
    .await
    .map_err(|e| PrismError::Database(format!("update_library failed: {e}")))?
    .ok_or_else(|| PrismError::NotFound(format!("library {id} not found")))
}

#[derive(Debug, Clone)]
pub struct LibrarySourceInput {
    pub source_id: Uuid,
    pub priority: i32,
    pub include_globs: Vec<String>,
    pub exclude_globs: Vec<String>,
    pub allow_uploads: bool,
}

pub async fn set_library_sources(
    pool: &PgPool,
    library_id: Uuid,
    attachments: &[LibrarySourceInput],
) -> Result<()> {
    let mut tx = pool
        .begin()
        .await
        .map_err(|e| PrismError::Database(format!("begin tx failed: {e}")))?;

    sqlx::query("DELETE FROM library_sources WHERE library_id = $1")
        .bind(library_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| PrismError::Database(format!("delete library_sources failed: {e}")))?;

    for att in attachments {
        sqlx::query(
            r#"
            INSERT INTO library_sources (library_id, source_id, priority, include_globs, exclude_globs, allow_uploads)
            VALUES ($1, $2, $3, $4, $5, $6)
            "#,
        )
        .bind(library_id)
        .bind(att.source_id)
        .bind(att.priority)
        .bind(serde_json::json!(&att.include_globs))
        .bind(serde_json::json!(&att.exclude_globs))
        .bind(att.allow_uploads)
        .execute(&mut *tx)
        .await
        .map_err(|e| PrismError::Database(format!("insert library_sources failed: {e}")))?;
    }

    tx.commit()
        .await
        .map_err(|e| PrismError::Database(format!("commit library_sources failed: {e}")))?;
    Ok(())
}

pub async fn list_library_sources(
    pool: &PgPool,
    library_id: Uuid,
) -> Result<Vec<LibrarySourceRow>> {
    list_sources_for_libraries(pool, &[library_id]).await
}

pub async fn list_sources_for_libraries(
    pool: &PgPool,
    library_ids: &[Uuid],
) -> Result<Vec<LibrarySourceRow>> {
    sqlx::query_as::<_, LibrarySourceRow>(
        r#"
        SELECT library_id, source_id, priority, include_globs, exclude_globs, allow_uploads
        FROM library_sources
        WHERE library_id = ANY($1)
        ORDER BY library_id, priority, added_at
        "#,
    )
    .bind(library_ids)
    .fetch_all(pool)
    .await
    .map_err(|e| PrismError::Database(format!("list_sources_for_libraries failed: {e}")))
}

pub async fn list_libraries_for_source(pool: &PgPool, source_id: Uuid) -> Result<Vec<LibraryRow>> {
    sqlx::query_as::<_, LibraryRow>(
        r#"
        SELECT l.id, l.name, l.content_type, l.description, l.default_upload_source_id, l.default_upload_subpath, l.image_artifact_id, l.color, l.created_at
        FROM libraries l
        JOIN library_sources ls ON ls.library_id = l.id
        WHERE ls.source_id = $1
        ORDER BY l.created_at ASC
        "#,
    )
    .bind(source_id)
    .fetch_all(pool)
    .await
    .map_err(|e| PrismError::Database(format!("list_libraries_for_source failed: {e}")))
}

pub async fn list_all_libraries(pool: &PgPool) -> Result<Vec<LibraryRow>> {
    sqlx::query_as::<_, LibraryRow>(
        r#"
        SELECT id, name, content_type, description, default_upload_source_id, default_upload_subpath, image_artifact_id, color, created_at
        FROM libraries
        ORDER BY created_at ASC
        "#,
    )
    .fetch_all(pool)
    .await
    .map_err(|e| PrismError::Database(format!("list_all_libraries failed: {e}")))
}

/// Files and bytes each library holds through each of its sources (missing files left out).
#[derive(Debug, Clone, FromRow)]
pub struct LibrarySourceStatsRow {
    pub library_id: Uuid,
    pub source_id: Uuid,
    pub file_count: i64,
    pub total_bytes: i64,
}

pub async fn library_source_stats(pool: &PgPool) -> Result<Vec<LibrarySourceStatsRow>> {
    sqlx::query_as::<_, LibrarySourceStatsRow>(
        r#"
        SELECT ls.library_id, ls.source_id,
               COUNT(so.id)::BIGINT AS file_count,
               COALESCE(SUM(so.size_bytes), 0)::BIGINT AS total_bytes
        FROM library_sources ls
        LEFT JOIN source_objects so ON so.source_id = ls.source_id AND NOT so.is_missing
        GROUP BY ls.library_id, ls.source_id, ls.priority
        ORDER BY ls.library_id, ls.priority
        "#,
    )
    .fetch_all(pool)
    .await
    .map_err(|e| PrismError::Database(format!("library_source_stats failed: {e}")))
}

/// Items per library and kind: `count` filed into a tab, `pending` still waiting in Pending.
#[derive(Debug, Clone, FromRow)]
pub struct LibraryKindCountRow {
    pub library_id: Uuid,
    pub item_kind: String,
    pub count: i64,
    pub pending: i64,
}

pub async fn library_kind_counts(pool: &PgPool) -> Result<Vec<LibraryKindCountRow>> {
    sqlx::query_as::<_, LibraryKindCountRow>(
        r#"
        SELECT library_id, item_kind,
               COUNT(*) FILTER (WHERE client_tab <> 'pending')::BIGINT AS count,
               COUNT(*) FILTER (WHERE client_tab = 'pending')::BIGINT AS pending
        FROM media_items
        GROUP BY library_id, item_kind
        "#,
    )
    .fetch_all(pool)
    .await
    .map_err(|e| PrismError::Database(format!("library_kind_counts failed: {e}")))
}
