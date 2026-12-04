//! Intro / credits / recap markers for skip buttons.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use prism_core::PrismError;
use prism_db::repos::markers as markers_repo;
use prism_protocol::{MarkerType, MediaMarkerDto, ServerEvent, SetMarkerRequest};
use uuid::Uuid;

use crate::auth::{AdminUser, AuthUser};
use crate::error::AppResult;
use crate::routes::playlists::visible_item;
use crate::state::WorkerState;

/// Effective markers (one per type; manual > chapter > fingerprint).
pub async fn list_markers(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path(item_id): Path<Uuid>,
) -> AppResult<Json<Vec<MediaMarkerDto>>> {
    visible_item(&state, &auth, item_id).await?;
    Ok(Json(crate::markers::marker_dtos(&state, item_id).await?))
}

/// Admin override: a manual range for one marker type.
pub async fn set_marker(
    State(state): State<WorkerState>,
    _admin: AdminUser,
    Path((item_id, marker_type)): Path<(Uuid, String)>,
    Json(req): Json<SetMarkerRequest>,
) -> AppResult<Json<Vec<MediaMarkerDto>>> {
    let parsed = MarkerType::parse(&marker_type)
        .ok_or_else(|| PrismError::BadRequest("unknown marker type".into()))?;
    if parsed != req.marker_type {
        return Err(PrismError::BadRequest("marker type in path and body differ".into()).into());
    }
    if req.start_ms < 0 || req.end_ms <= req.start_ms {
        return Err(PrismError::BadRequest(
            "marker range must satisfy 0 <= start_ms < end_ms".into(),
        )
        .into());
    }
    prism_db::repos::catalog::get_media_item(state.db.pool(), item_id)
        .await?
        .ok_or_else(|| PrismError::NotFound("item not found".into()))?;
    markers_repo::upsert_marker(
        state.db.pool(),
        item_id,
        None,
        parsed.as_str(),
        req.start_ms,
        req.end_ms,
        "manual",
        1.0,
    )
    .await?;
    state.emit(ServerEvent::MarkersUpdated { item_id });
    Ok(Json(crate::markers::marker_dtos(&state, item_id).await?))
}

/// Removes the manual override for a marker type (detected markers become effective again).
pub async fn delete_marker(
    State(state): State<WorkerState>,
    _admin: AdminUser,
    Path((item_id, marker_type)): Path<(Uuid, String)>,
) -> AppResult<StatusCode> {
    let parsed = MarkerType::parse(&marker_type)
        .ok_or_else(|| PrismError::BadRequest("unknown marker type".into()))?;
    let removed = sqlx::query(
        "DELETE FROM media_markers WHERE item_id = $1 AND marker_type = $2 AND source = 'manual'",
    )
    .bind(item_id)
    .bind(parsed.as_str())
    .execute(state.db.pool())
    .await
    .map_err(|e| PrismError::Database(format!("delete manual marker: {e}")))?
    .rows_affected();
    if removed == 0 {
        return Err(PrismError::NotFound("no manual marker of that type".into()).into());
    }
    state.emit(ServerEvent::MarkersUpdated { item_id });
    Ok(StatusCode::NO_CONTENT)
}

/// Admin: re-run detection for the item's season (or the item).
pub async fn detect_markers(
    State(state): State<WorkerState>,
    _admin: AdminUser,
    Path(item_id): Path<Uuid>,
) -> AppResult<(StatusCode, Json<serde_json::Value>)> {
    let queued = crate::markers::enqueue_for_item(&state, item_id).await?;
    if !queued {
        // Already queued (debounce bumped) or not a video item.
        let kind: Option<String> =
            sqlx::query_scalar("SELECT item_kind FROM media_items WHERE id = $1")
                .bind(item_id)
                .fetch_optional(state.db.pool())
                .await
                .map_err(|e| PrismError::Database(format!("detect_markers: {e}")))?;
        match kind.as_deref() {
            None => return Err(PrismError::NotFound("item not found".into()).into()),
            Some("episode" | "movie") => {}
            Some(_) => {
                return Err(PrismError::BadRequest(
                    "intro/credits detection applies to movies and episodes".into(),
                )
                .into())
            }
        }
    }
    // `queued: false` means an already-queued run for the same season was pushed back instead.
    Ok((
        StatusCode::ACCEPTED,
        Json(serde_json::json!({ "queued": queued })),
    ))
}
