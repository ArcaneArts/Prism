use std::collections::HashMap;

use axum::extract::{Path, State};
use axum::http::{header, StatusCode};
use axum::response::IntoResponse;
use axum::Json;
use prism_core::PrismError;
use prism_db::repos::{playback::visible_players, profiles::ProfileScope};
use prism_protocol::{ActivePlayerDto, ReportPlayerRequest};
use uuid::Uuid;

use crate::auth::AuthUser;
use crate::error::AppResult;
use crate::state::WorkerState;

const MAX_SAFE_POSITION_MS: u64 = (1 << 53) - 1;

pub async fn report(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path(session_id): Path<Uuid>,
    Json(update): Json<ReportPlayerRequest>,
) -> AppResult<StatusCode> {
    if update.sequence == 0 {
        return Err(PrismError::BadRequest("Player sequence starts at 1".into()).into());
    }
    if update
        .playback
        .is_some_and(|snapshot| snapshot.position_ms > MAX_SAFE_POSITION_MS)
    {
        return Err(PrismError::BadRequest("Invalid player position".into()).into());
    }
    let missing = || PrismError::NotFound("Player unavailable".into());
    let limits = auth.restrictions(&state).await?;
    let scope = ProfileScope::new(auth.user.id, limits.profile_id);
    let source = state
        .live
        .live_session(session_id)
        .and_then(|opened| opened.player_source(scope))
        .ok_or_else(missing)?;
    let players =
        visible_players(state.db.pool(), auth.session_id, scope, &limits, &[source]).await?;
    if !players.iter().any(|row| row.current) || !state.live.report_player(session_id, update) {
        return Err(missing().into());
    }
    Ok(StatusCode::NO_CONTENT)
}

pub async fn list(
    State(state): State<WorkerState>,
    auth: AuthUser,
) -> AppResult<impl IntoResponse> {
    let limits = auth.restrictions(&state).await?;
    let scope = ProfileScope::new(auth.user.id, limits.profile_id);
    let active = state
        .transcoder
        .active_sessions()
        .await
        .into_iter()
        .map(|(id, _)| id)
        .collect();
    let mut snapshots = HashMap::new();
    let mut sources = Vec::new();
    for (source, snapshot) in state.live.active_players(scope, &active) {
        snapshots.insert(source.player_id, snapshot);
        sources.push(source);
    }
    let players =
        visible_players(state.db.pool(), auth.session_id, scope, &limits, &sources).await?;
    let result: Vec<_> = players
        .into_iter()
        .filter_map(|row| {
            Some(ActivePlayerDto {
                player_id: row.player_id,
                current: row.current,
                device_name: row.device_name,
                platform: row.platform,
                title: row.title,
                duration_ms: row.duration_ms,
                playback: snapshots.remove(&row.player_id)?,
            })
        })
        .collect();
    Ok(([(header::CACHE_CONTROL, "private, no-store")], Json(result)))
}
