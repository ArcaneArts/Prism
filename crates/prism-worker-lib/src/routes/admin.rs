use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use prism_core::{ContentType, DriverKind, JobState, JobType, PrismError, RelPath, S3FilenameMode};
use prism_crypto::hash_password;
use prism_db::repos::{
    jobs as jobs_repo, storage as storage_repo, users as users_repo, worker as worker_repo,
};
use prism_protocol::{
    BrowseEntryDto, BrowseSourceRequest, BrowseSourceResponse, CreateLibraryRequest,
    CreateSourceRequest, CreateStorageConnectionRequest, CreateUserRequest, JobDto, LibraryDto,
    LibrarySourceAttachmentDto, ProviderSettingsDto, RelaySettingsDto, SetUserPermissionsRequest,
    SourceDto, StorageConnectionDto, StorageConnectionTestResponse, UpdateLibrarySourcesRequest,
    UpdateUserRequest, UserDto, UserLibraryPermissionDto,
};
use prism_storage::{recommended_s3_cors_json, S3Credentials, StorageDriver};
use uuid::Uuid;

use crate::auth::AdminUser;
use crate::error::AppResult;
use crate::routes::info_auth::user_row_to_dto;
use crate::scanner;
use crate::state::{ResolvedDriver, WorkerState};

pub(super) fn parse_driver_kind(s: &str) -> DriverKind {
    match s {
        "s3" => DriverKind::S3,
        _ => DriverKind::LocalFs,
    }
}

fn parse_s3_filename_mode(s: &str) -> S3FilenameMode {
    match s {
        "plaintext" => S3FilenameMode::Plaintext,
        _ => S3FilenameMode::ObjectId,
    }
}

fn parse_access_mode(s: &str) -> prism_core::AccessMode {
    match s {
        "read_only" => prism_core::AccessMode::ReadOnly,
        _ => prism_core::AccessMode::ReadWrite,
    }
}

pub fn parse_content_type(s: &str) -> ContentType {
    match s {
        "movies" => ContentType::Movies,
        "tv" => ContentType::Tv,
        "music" => ContentType::Music,
        "audiobooks" => ContentType::Audiobooks,
        "podcasts" => ContentType::Podcasts,
        "ebooks" => ContentType::Ebooks,
        _ => ContentType::Mixed,
    }
}

pub fn source_row_to_dto(s: &storage_repo::SourceRow) -> SourceDto {
    SourceDto {
        id: s.id,
        name: s.name.clone(),
        driver_kind: parse_driver_kind(&s.driver_kind),
        storage_connection_id: s.storage_connection_id,
        encrypt_s3: s.encrypt_s3,
        s3_filename_mode: parse_s3_filename_mode(&s.s3_filename_mode),
        root_path_or_prefix: s.root_path_or_prefix.clone(),
        canonical_locator: s.canonical_locator.clone(),
        access_mode: parse_access_mode(&s.access_mode),
        watch_enabled: s.watch_enabled,
        scan_interval_secs: s.scan_interval_secs,
        status: s.status.clone(),
        last_error: s.last_error.clone(),
        last_scanned_at: s.last_scanned_at,
        cloud_download_enabled: s.cloud_download_enabled,
    }
}

pub fn conn_row_to_dto(c: &storage_repo::StorageConnectionRow) -> StorageConnectionDto {
    StorageConnectionDto {
        id: c.id,
        name: c.name.clone(),
        endpoint_url: c.endpoint_url.clone(),
        region: c.region.clone(),
        bucket: c.bucket.clone(),
        path_style: c.path_style,
        presign_public_endpoint_url: c.presign_public_endpoint_url.clone(),
        created_at: c.created_at,
    }
}

pub async fn build_library_dto(
    state: &WorkerState,
    lib: &storage_repo::LibraryRow,
    user_access: Option<prism_core::LibraryAccessLevel>,
) -> AppResult<LibraryDto> {
    let sources = storage_repo::list_library_sources(state.db.pool(), lib.id).await?;
    Ok(library_dto(lib, user_access, sources))
}

pub(super) fn library_dto(
    lib: &storage_repo::LibraryRow,
    user_access: Option<prism_core::LibraryAccessLevel>,
    sources: Vec<storage_repo::LibrarySourceRow>,
) -> LibraryDto {
    let mapped = sources
        .into_iter()
        .map(|ls| LibrarySourceAttachmentDto {
            source_id: ls.source_id,
            priority: ls.priority,
            include_globs: serde_json::from_value(ls.include_globs).unwrap_or_default(),
            exclude_globs: serde_json::from_value(ls.exclude_globs).unwrap_or_default(),
            allow_uploads: ls.allow_uploads,
        })
        .collect();

    LibraryDto {
        id: lib.id,
        name: lib.name.clone(),
        content_type: parse_content_type(&lib.content_type),
        description: lib.description.clone(),
        default_upload_source_id: lib.default_upload_source_id,
        default_upload_subpath: lib.default_upload_subpath.clone(),
        sources: mapped,
        user_access,
        image_artifact_id: lib.image_artifact_id,
        color: lib.color.clone(),
        created_at: lib.created_at,
    }
}

// --- Storage Connections ---

pub async fn list_storage_connections(
    State(state): State<WorkerState>,
    _admin: AdminUser,
) -> AppResult<Json<Vec<StorageConnectionDto>>> {
    let rows = storage_repo::list_storage_connections(state.db.pool()).await?;
    Ok(Json(rows.iter().map(conn_row_to_dto).collect()))
}

pub async fn create_storage_connection(
    State(state): State<WorkerState>,
    _admin: AdminUser,
    Json(req): Json<CreateStorageConnectionRequest>,
) -> AppResult<(StatusCode, Json<StorageConnectionDto>)> {
    let creds = S3Credentials {
        access_key_id: req.access_key_id,
        secret_access_key: req.secret_access_key,
    };
    let creds_raw = serde_json::to_vec(&creds)
        .map_err(|e| PrismError::Internal(format!("serialize creds failed: {e}")))?;
    let creds_blob = state.kek.wrap(&creds_raw)?;

    let row = storage_repo::create_storage_connection(
        state.db.pool(),
        req.name.trim(),
        req.endpoint_url.as_deref(),
        req.region.trim(),
        req.bucket.trim(),
        &creds_blob,
        req.path_style,
        req.presign_public_endpoint_url.as_deref(),
    )
    .await?;
    Ok((StatusCode::CREATED, Json(conn_row_to_dto(&row))))
}

pub async fn test_storage_connection(
    State(state): State<WorkerState>,
    _admin: AdminUser,
    Path(conn_id): Path<Uuid>,
) -> AppResult<Json<StorageConnectionTestResponse>> {
    let driver = state.resolve_s3_connection_driver(conn_id, "").await?;
    match driver.test_connection().await {
        Ok(()) => Ok(Json(StorageConnectionTestResponse {
            ok: true,
            message: format!("Connected to bucket '{}'", driver.bucket()),
            recommended_cors_json: recommended_s3_cors_json(),
        })),
        Err(e) => Ok(Json(StorageConnectionTestResponse {
            ok: false,
            message: e.to_string(),
            recommended_cors_json: recommended_s3_cors_json(),
        })),
    }
}

// --- Sources ---

pub async fn list_sources(
    State(state): State<WorkerState>,
    _admin: AdminUser,
) -> AppResult<Json<Vec<SourceDto>>> {
    let rows = storage_repo::list_sources(state.db.pool()).await?;
    Ok(Json(rows.iter().map(source_row_to_dto).collect()))
}

pub async fn create_source(
    State(state): State<WorkerState>,
    _admin: AdminUser,
    Json(req): Json<CreateSourceRequest>,
) -> AppResult<(StatusCode, Json<SourceDto>)> {
    let (normalized_root, canonical_locator) = match req.driver_kind {
        DriverKind::LocalFs => {
            let p = expand_home(req.root_path_or_prefix.trim());
            // Off the async runtime: in a synced folder (iCloud Drive, Dropbox) resolving the
            // path can wait on the file provider.
            let lookup = p.clone();
            let canon = tokio::task::spawn_blocking(move || std::fs::canonicalize(&lookup))
                .await
                .map_err(|e| PrismError::Internal(format!("resolve source folder: {e}")))?
                .map_err(|e| {
                    PrismError::BadRequest(format!(
                        "local source folder '{}' cannot be accessed: {e}",
                        p.display()
                    ))
                })?;
            let s = canon.to_string_lossy().into_owned();
            (s.clone(), format!("local:{s}"))
        }
        DriverKind::S3 => {
            let conn_id = req.storage_connection_id.ok_or_else(|| {
                PrismError::BadRequest("S3 source requires storage_connection_id".into())
            })?;
            let conn = storage_repo::get_storage_connection(state.db.pool(), conn_id)
                .await?
                .ok_or_else(|| PrismError::NotFound("storage connection not found".into()))?;
            let rel = RelPath::parse(req.root_path_or_prefix.trim())?;
            let ep = conn.endpoint_url.as_deref().unwrap_or("aws");
            let locator = format!("s3:{ep}/{}/{}", conn.bucket, rel.as_str());
            (rel.as_str().to_string(), locator)
        }
    };

    let encrypt_s3 = match req.driver_kind {
        DriverKind::S3 => req.encrypt_s3.unwrap_or(true),
        DriverKind::LocalFs => false,
    };
    let s3_filename_mode = req.s3_filename_mode.unwrap_or(S3FilenameMode::ObjectId);
    let watch_enabled = req.watch_enabled.unwrap_or(true);

    let row = storage_repo::create_source(
        state.db.pool(),
        req.name.trim(),
        req.driver_kind,
        req.storage_connection_id,
        encrypt_s3,
        s3_filename_mode,
        &normalized_root,
        &canonical_locator,
        req.access_mode,
        watch_enabled,
    )
    .await?;

    Ok((StatusCode::CREATED, Json(source_row_to_dto(&row))))
}

pub async fn browse_source(
    State(state): State<WorkerState>,
    _admin: AdminUser,
    Path(source_id): Path<Uuid>,
    Json(req): Json<BrowseSourceRequest>,
) -> AppResult<Json<BrowseSourceResponse>> {
    let source = storage_repo::get_source(state.db.pool(), source_id)
        .await?
        .ok_or_else(|| PrismError::NotFound("source not found".into()))?;
    let prefix = RelPath::parse(req.prefix.as_deref().unwrap_or(""))?;
    let driver = state.resolve_source_driver(&source).await?;
    let entries = match driver {
        ResolvedDriver::Local(d) => d.list_dir(&prefix).await?,
        ResolvedDriver::S3(d) => d.list_dir(&prefix).await?,
    };
    Ok(Json(BrowseSourceResponse {
        prefix: prefix.as_str().to_string(),
        entries: entries
            .into_iter()
            .map(|e| BrowseEntryDto {
                name: e.name,
                relative_path: e.relative_path,
                is_dir: e.is_dir,
                size_bytes: e.size_bytes,
            })
            .collect(),
    }))
}

pub async fn scan_source_now(
    State(state): State<WorkerState>,
    _admin: AdminUser,
    Path(source_id): Path<Uuid>,
) -> AppResult<Json<serde_json::Value>> {
    let report = scanner::scan_source(&state, source_id).await?;
    Ok(Json(serde_json::json!({
        "source_id": report.source_id,
        "total_objects": report.total_objects,
        "newly_discovered": report.newly_discovered,
    })))
}

// --- Libraries ---

pub async fn create_library(
    State(state): State<WorkerState>,
    _admin: AdminUser,
    Json(req): Json<CreateLibraryRequest>,
) -> AppResult<(StatusCode, Json<LibraryDto>)> {
    let lib = storage_repo::create_library(
        state.db.pool(),
        req.name.trim(),
        req.content_type,
        req.description.as_deref(),
        req.default_upload_source_id,
        req.default_upload_subpath.as_deref(),
    )
    .await?;

    let inputs: Vec<storage_repo::LibrarySourceInput> = req
        .sources
        .iter()
        .map(|s| storage_repo::LibrarySourceInput {
            source_id: s.source_id,
            priority: s.priority,
            include_globs: s.include_globs.clone(),
            exclude_globs: s.exclude_globs.clone(),
            allow_uploads: s.allow_uploads,
        })
        .collect();
    if !inputs.is_empty() {
        storage_repo::set_library_sources(state.db.pool(), lib.id, &inputs).await?;
        // Trigger immediate background scan jobs for attached sources.
        for s in &inputs {
            let _ = jobs_repo::enqueue_job(
                state.db.pool(),
                JobType::ScanSource,
                serde_json::json!({ "source_id": s.source_id }),
            )
            .await;
        }
    }

    let dto = build_library_dto(
        &state,
        &lib,
        Some(prism_core::LibraryAccessLevel::ReadWrite),
    )
    .await?;
    Ok((StatusCode::CREATED, Json(dto)))
}

pub async fn update_library_sources(
    State(state): State<WorkerState>,
    _admin: AdminUser,
    Path(library_id): Path<Uuid>,
    Json(req): Json<UpdateLibrarySourcesRequest>,
) -> AppResult<StatusCode> {
    let inputs: Vec<storage_repo::LibrarySourceInput> = req
        .sources
        .into_iter()
        .map(|s| storage_repo::LibrarySourceInput {
            source_id: s.source_id,
            priority: s.priority,
            include_globs: s.include_globs,
            exclude_globs: s.exclude_globs,
            allow_uploads: s.allow_uploads,
        })
        .collect();
    let before = storage_repo::list_library_sources(state.db.pool(), library_id).await?;
    storage_repo::set_library_sources(state.db.pool(), library_id, &inputs).await?;
    // A source newly attached here gets scanned right away, as one attached at creation does.
    for s in inputs
        .iter()
        .filter(|s| !before.iter().any(|b| b.source_id == s.source_id))
    {
        let _ = jobs_repo::enqueue_job(
            state.db.pool(),
            JobType::ScanSource,
            serde_json::json!({ "source_id": s.source_id }),
        )
        .await;
    }
    Ok(StatusCode::NO_CONTENT)
}

pub async fn scan_library_now(
    State(state): State<WorkerState>,
    _admin: AdminUser,
    Path(library_id): Path<Uuid>,
) -> AppResult<Json<serde_json::Value>> {
    let report = scanner::scan_library(&state, library_id, None).await?;
    report.ensure_complete()?;
    Ok(Json(serde_json::json!({
        "library_id": library_id,
        "total_objects": report.total_objects,
        "newly_discovered": report.newly_discovered,
    })))
}

// --- Users & Permissions ---

pub async fn list_users(
    State(state): State<WorkerState>,
    _admin: AdminUser,
) -> AppResult<Json<Vec<UserDto>>> {
    let rows = users_repo::list_users(state.db.pool()).await?;
    let presence = crate::routes::users::Presence::load(&state).await?;
    Ok(Json(rows.iter().map(|u| presence.dto(u)).collect()))
}

pub async fn create_user(
    State(state): State<WorkerState>,
    _admin: AdminUser,
    Json(req): Json<CreateUserRequest>,
) -> AppResult<(StatusCode, Json<UserDto>)> {
    check_limits(req.max_bitrate_bps, req.content_rating_limit.as_deref())?;
    let pw_hash = hash_password(&req.password)?;
    let user = users_repo::create_user(
        state.db.pool(),
        &req.username,
        &req.display_name,
        &pw_hash,
        req.is_admin,
        false,
        req.max_bitrate_bps,
        req.content_rating_limit.as_deref(),
    )
    .await?;
    Ok((StatusCode::CREATED, Json(user_row_to_dto(&user))))
}

/// A bitrate cap of at least 64 kbps and a content rating the server knows.
fn check_limits(bitrate: Option<i64>, rating: Option<&str>) -> AppResult<()> {
    if bitrate.is_some_and(|b| b < 64_000) {
        return Err(PrismError::BadRequest("bitrate cap must be at least 64 kbps".into()).into());
    }
    if let Some(r) = rating.map(str::trim).filter(|r| !r.is_empty()) {
        if prism_core::rating::rating_rank(Some(r)) >= 1000 {
            return Err(PrismError::BadRequest(format!("unknown content rating `{r}`")).into());
        }
    }
    Ok(())
}

/// Changes a user's role, status, password or limits. The owner can't be demoted or disabled,
/// and neither can the admin making the change. Disabling the user or setting a new password
/// signs them out everywhere.
pub async fn update_user(
    State(state): State<WorkerState>,
    admin: AdminUser,
    Path(user_id): Path<Uuid>,
    Json(req): Json<UpdateUserRequest>,
) -> AppResult<Json<UserDto>> {
    let pool = state.db.pool();
    let target = users_repo::get_user_by_id(pool, user_id)
        .await?
        .ok_or_else(|| PrismError::NotFound("user not found".into()))?;
    let demote = req.is_admin == Some(false);
    let disable = req.is_disabled == Some(true);
    if target.is_owner && (demote || disable) {
        return Err(PrismError::Forbidden("the owner can't be demoted or disabled".into()).into());
    }
    if user_id == admin.0.user.id && (demote || disable) {
        return Err(PrismError::Forbidden("you can't demote or disable yourself".into()).into());
    }
    check_limits(
        req.max_bitrate_bps.flatten(),
        req.content_rating_limit.as_ref().and_then(|r| r.as_deref()),
    )?;
    let pw_hash = match req.password.as_deref() {
        Some(p) if !p.is_empty() => {
            crate::routes::users::check_new_password(p)?;
            Some(hash_password(p)?)
        }
        _ => None,
    };
    let display_name = req
        .display_name
        .as_deref()
        .map(str::trim)
        .filter(|n| !n.is_empty());
    let rating = req
        .content_rating_limit
        .as_ref()
        .map(|r| r.as_deref().map(str::trim).filter(|r| !r.is_empty()));
    let updated = users_repo::update_user(
        pool,
        user_id,
        display_name,
        pw_hash.as_deref(),
        req.is_admin,
        req.is_disabled,
        req.max_bitrate_bps,
        rating,
    )
    .await?;
    if disable || pw_hash.is_some() {
        crate::routes::users::sign_out_everywhere(&state, user_id, &admin.0).await?;
    }
    let presence = crate::routes::users::Presence::load(&state).await?;
    Ok(Json(presence.dto(&updated)))
}

/// Deletes a user and everything that is theirs. Never the owner, and never yourself.
pub async fn delete_user(
    State(state): State<WorkerState>,
    admin: AdminUser,
    Path(user_id): Path<Uuid>,
) -> AppResult<StatusCode> {
    if user_id == admin.0.user.id {
        return Err(PrismError::Forbidden("you can't delete yourself".into()).into());
    }
    users_repo::delete_user(state.db.pool(), user_id).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn get_user_permissions(
    State(state): State<WorkerState>,
    _admin: AdminUser,
    Path(user_id): Path<Uuid>,
) -> AppResult<Json<Vec<UserLibraryPermissionDto>>> {
    let rows = users_repo::list_user_library_permissions(state.db.pool(), user_id).await?;
    Ok(Json(
        rows.into_iter()
            .map(|r| UserLibraryPermissionDto {
                library_id: r.library_id,
                access_level: r.parsed_access_level(),
                can_delete: r.can_delete,
                can_download: r.can_download,
            })
            .collect(),
    ))
}

pub async fn set_user_permissions(
    State(state): State<WorkerState>,
    _admin: AdminUser,
    Path(user_id): Path<Uuid>,
    Json(req): Json<SetUserPermissionsRequest>,
) -> AppResult<StatusCode> {
    let mapped: Vec<_> = req
        .permissions
        .into_iter()
        .map(|p| (p.library_id, p.access_level, p.can_delete, p.can_download))
        .collect();
    users_repo::set_user_library_permissions(state.db.pool(), user_id, &mapped).await?;
    Ok(StatusCode::NO_CONTENT)
}

// --- Settings & Jobs ---

pub async fn get_provider_settings(
    State(state): State<WorkerState>,
    _admin: AdminUser,
) -> AppResult<Json<ProviderSettingsDto>> {
    let secrets = state.load_provider_secrets().await?;
    Ok(Json(ProviderSettingsDto {
        tmdb_configured: secrets
            .tmdb_api_key
            .as_deref()
            .is_some_and(|k| !k.is_empty()),
        tmdb_api_key: None, // Never echo secret key back in plaintext!
    }))
}

pub async fn update_provider_settings(
    State(state): State<WorkerState>,
    _admin: AdminUser,
    Json(req): Json<ProviderSettingsDto>,
) -> AppResult<Json<ProviderSettingsDto>> {
    let mut secrets = state.load_provider_secrets().await?;
    let before = secrets.tmdb_api_key.clone();
    if let Some(key) = req.tmdb_api_key {
        let trimmed = key.trim();
        if trimmed.is_empty() && req.tmdb_configured {
            return Err(
                PrismError::BadRequest("Enter a TMDB key or read access token.".into()).into(),
            );
        }
        secrets.tmdb_api_key = (!trimmed.is_empty()).then(|| trimmed.to_owned());
    }
    state.save_provider_secrets(&secrets).await?;
    if secrets.tmdb_api_key.is_some() && secrets.tmdb_api_key != before {
        // A new key: movies already in the library get asked about their box sets.
        crate::series::queue_grouping(&state, 5).await?;
    }
    Ok(Json(ProviderSettingsDto {
        tmdb_configured: secrets
            .tmdb_api_key
            .as_deref()
            .is_some_and(|k| !k.is_empty()),
        tmdb_api_key: None,
    }))
}

pub async fn get_relay_settings(
    State(state): State<WorkerState>,
    _admin: AdminUser,
) -> AppResult<Json<RelaySettingsDto>> {
    let cfg = worker_repo::get_worker_config(state.db.pool()).await?;
    let val = cfg.and_then(|c| c.relay_config);
    let enabled = val
        .as_ref()
        .and_then(|v| v.get("enabled").and_then(|b| b.as_bool()))
        .unwrap_or(false);
    let relay_url = val
        .as_ref()
        .and_then(|v| v.get("relay_url").and_then(|s| s.as_str()))
        .map(ToString::to_string);
    Ok(Json(RelaySettingsDto {
        enabled,
        relay_url,
        worker_secret: None,
        connected: state
            .relay_connected
            .load(std::sync::atomic::Ordering::Relaxed),
    }))
}

pub async fn update_relay_settings(
    State(state): State<WorkerState>,
    _admin: AdminUser,
    Json(req): Json<RelaySettingsDto>,
) -> AppResult<Json<RelaySettingsDto>> {
    let existing = worker_repo::get_worker_config(state.db.pool())
        .await?
        .and_then(|c| c.relay_config);
    let secret = req.worker_secret.or_else(|| {
        existing
            .as_ref()
            .and_then(|v| v.get("worker_secret").and_then(|s| s.as_str()))
            .map(ToString::to_string)
    });
    let val = serde_json::json!({
        "enabled": req.enabled,
        "relay_url": req.relay_url,
        "worker_secret": secret,
    });
    worker_repo::update_relay_config(state.db.pool(), Some(&val)).await?;
    state.relay_changed.notify_one();
    Ok(Json(RelaySettingsDto {
        enabled: req.enabled,
        relay_url: req.relay_url,
        worker_secret: None,
        connected: state
            .relay_connected
            .load(std::sync::atomic::Ordering::Relaxed),
    }))
}

pub async fn list_jobs(
    State(state): State<WorkerState>,
    _admin: AdminUser,
) -> AppResult<Json<Vec<JobDto>>> {
    let rows = jobs_repo::list_recent_jobs(state.db.pool(), 100).await?;
    let out = rows
        .into_iter()
        .map(|j| JobDto {
            id: j.id,
            job_type: JobType::parse(&j.job_type).unwrap_or(JobType::CleanupUploads),
            state: match j.state.as_str() {
                "running" => JobState::Running,
                "succeeded" => JobState::Succeeded,
                "failed" => JobState::Failed,
                _ => JobState::Queued,
            },
            progress_pct: j.progress_pct,
            attempts: j.attempts,
            error_message: j.error_message,
            created_at: j.created_at,
            started_at: j.started_at,
            finished_at: j.finished_at,
        })
        .collect();
    Ok(Json(out))
}

/// `~` and `~/rest` resolve against the worker's home directory; anything else is used as given.
fn expand_home(raw: &str) -> std::path::PathBuf {
    let home = || std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"));
    match raw.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with('/') || rest.starts_with('\\') => {
            match home() {
                Some(h) => std::path::PathBuf::from(h).join(rest.trim_start_matches(['/', '\\'])),
                None => std::path::PathBuf::from(raw),
            }
        }
        _ => std::path::PathBuf::from(raw),
    }
}

#[cfg(test)]
mod expand_home_tests {
    use super::expand_home;

    #[test]
    fn expands_only_a_leading_home_marker() {
        let home = std::path::PathBuf::from(std::env::var_os("HOME").expect("HOME set in tests"));
        assert_eq!(expand_home("~"), home);
        assert_eq!(expand_home("~/Movies"), home.join("Movies"));
        assert_eq!(
            expand_home("/srv/media"),
            std::path::PathBuf::from("/srv/media")
        );
        assert_eq!(
            expand_home("~other/x"),
            std::path::PathBuf::from("~other/x")
        );
    }
}
