//! Resume on launch: each profile's last app state per device (`/api/v1/me/launch-state`).

use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::Json;
use prism_core::PrismError;
use prism_db::repos::launch as launch_repo;
use prism_protocol::{
    LaunchStateDto, LaunchStateQuery, PutLaunchStateRequest, MAX_LAUNCH_STATE_BYTES,
};

use crate::auth::AuthUser;
use crate::error::AppResult;
use crate::state::WorkerState;

fn check_device(device_id: &str) -> AppResult<()> {
    if device_id.trim().is_empty() || device_id.len() > 128 {
        return Err(PrismError::BadRequest("device_id must be 1–128 characters".into()).into());
    }
    Ok(())
}

/// The session's profile's state for this device, else the newest from the same platform, else
/// the newest anywhere; `null` when the profile has saved none.
pub async fn get_launch_state(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Query(q): Query<LaunchStateQuery>,
) -> AppResult<Json<Option<LaunchStateDto>>> {
    check_device(&q.device_id)?;
    let scope = auth.scope(&state).await?;
    let row =
        launch_repo::get_for_device(state.db.pool(), &scope, &q.device_id, q.platform.as_deref())
            .await?;
    Ok(Json(row.map(|r| LaunchStateDto {
        device_id: r.device_id,
        platform: r.platform,
        state: r.state,
        client_updated_at: r.client_updated_at,
        updated_at: r.updated_at,
    })))
}

/// Saves this device's state for the session's profile (newest write wins).
pub async fn put_launch_state(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Json(req): Json<PutLaunchStateRequest>,
) -> AppResult<StatusCode> {
    check_device(&req.device_id)?;
    if req.platform.trim().is_empty() || req.platform.len() > 32 {
        return Err(PrismError::BadRequest("platform must be 1–32 characters".into()).into());
    }
    if !req.state.is_object() {
        return Err(PrismError::BadRequest("state must be a JSON object".into()).into());
    }
    let size = serde_json::to_vec(&req.state)
        .map(|v| v.len())
        .unwrap_or(usize::MAX);
    if size > MAX_LAUNCH_STATE_BYTES {
        return Err(PrismError::BadRequest(format!(
            "state is {size} bytes; at most {MAX_LAUNCH_STATE_BYTES} are kept"
        ))
        .into());
    }
    let scope = auth.scope(&state).await?;
    launch_repo::put(
        state.db.pool(),
        &scope,
        &req.device_id,
        &req.platform,
        &req.state,
        req.client_updated_at,
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}
