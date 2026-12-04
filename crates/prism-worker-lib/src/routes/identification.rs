//! Admin controls for automatic identification: re-identifying a library, and a source's switch
//! for downloading cloud-only files for analysis.

use axum::extract::{Path, State};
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
    let row = match req.cloud_download_enabled {
        Some(enabled) => storage_repo::set_source_cloud_download(pool, source_id, enabled).await?,
        None => storage_repo::get_source(pool, source_id).await?,
    }
    .ok_or_else(|| PrismError::NotFound("source not found".into()))?;
    Ok(Json(source_row_to_dto(&row)))
}

/// `POST /api/v1/admin/libraries/{library_id}/reidentify`: queues a job that runs identification
/// again for the library's automatically identified, unidentified and needs-review items. Manual
/// and locked identifications are left alone, and nothing is downloaded.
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
