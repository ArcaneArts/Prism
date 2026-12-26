//! Admin controls for automatic identification: rescanning a library from scratch, a source's
//! switch for downloading cloud-only files for analysis, and removing sources and libraries.

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::Json;
use prism_core::{JobType, PrismError};
use prism_db::repos::{jobs as jobs_repo, storage as storage_repo};
use prism_protocol::{ReidentifyLibraryResponse, SourceDto, UpdateSourceRequest};
use serde_json::json;
use uuid::Uuid;

use crate::auth::AdminUser;
use crate::error::AppResult;
use crate::routes::admin::source_row_to_dto;
use crate::state::WorkerState;

/// `PATCH /api/v1/admin/sources/{source_id}`
pub async fn update_source(
    State(state): State<WorkerState>,
    _admin: AdminUser,
    Path(source_id): Path<Uuid>,
    Json(req): Json<UpdateSourceRequest>,
) -> AppResult<Json<SourceDto>> {
    let pool = state.db.pool();
    if let Some(scanning) = req.scanning {
        if scanning
            .interval_secs
            .is_some_and(|secs| !(60..=7 * 86_400).contains(&secs))
        {
            return Err(PrismError::BadRequest(
                "Choose between one minute and seven days for automatic scans.".into(),
            )
            .into());
        }
        storage_repo::set_source_scanning(
            pool,
            source_id,
            scanning.automatic,
            scanning.interval_secs,
        )
        .await?;
    }
    let row = match req.cloud_download_enabled {
        Some(enabled) => storage_repo::set_source_cloud_download(pool, source_id, enabled).await?,
        None => storage_repo::get_source(pool, source_id).await?,
    }
    .ok_or_else(|| PrismError::NotFound("source not found".into()))?;
    Ok(Json(source_row_to_dto(&row)))
}

/// `POST /api/v1/admin/libraries/{library_id}/reidentify` (Rescan everything): queues a job that
/// scans the library's sources and runs identification again for its automatically identified,
/// failed, unidentified and needs-review items. Manual and locked identifications are left alone,
/// and nothing is downloaded.
pub async fn reidentify_library(
    State(state): State<WorkerState>,
    _admin: AdminUser,
    Path(library_id): Path<Uuid>,
) -> AppResult<(StatusCode, Json<ReidentifyLibraryResponse>)> {
    let pool = state.db.pool();
    let exists: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM libraries WHERE id = $1)")
        .bind(library_id)
        .fetch_one(pool)
        .await
        .map_err(|e| PrismError::Database(format!("look up library: {e}")))?;
    if !exists {
        return Err(PrismError::NotFound("library not found".into()).into());
    }
    let job = jobs_repo::enqueue_job(
        pool,
        JobType::ReidentifyLibrary,
        json!({ "library_id": library_id.to_string() }),
    )
    .await?;
    Ok((
        StatusCode::ACCEPTED,
        Json(ReidentifyLibraryResponse { job_id: job.id }),
    ))
}

#[derive(Debug, serde::Deserialize)]
pub struct DeleteSourceQuery {
    /// Required for an encrypted source: its files' keys go with it.
    #[serde(default)]
    pub forget_encryption_keys: bool,
}

/// `DELETE /api/v1/admin/sources/{source_id}`: removes the source from Prism with what was filed
/// from it. The files themselves are never touched.
pub async fn delete_source(
    State(state): State<WorkerState>,
    _admin: AdminUser,
    Path(source_id): Path<Uuid>,
    Query(q): Query<DeleteSourceQuery>,
) -> AppResult<Json<crate::removal::Removed>> {
    let removed = crate::removal::remove_source(&state, source_id, q.forget_encryption_keys)
        .await?
        .ok_or_else(|| PrismError::NotFound("source not found".into()))?;
    Ok(Json(removed))
}

/// `DELETE /api/v1/admin/libraries/{library_id}`: removes the library and everything filed in it.
/// Its sources and their files stay.
pub async fn delete_library(
    State(state): State<WorkerState>,
    _admin: AdminUser,
    Path(library_id): Path<Uuid>,
) -> AppResult<Json<crate::removal::Removed>> {
    let removed = crate::removal::remove_library(&state, library_id)
        .await?
        .ok_or_else(|| PrismError::NotFound("library not found".into()))?;
    Ok(Json(removed))
}
