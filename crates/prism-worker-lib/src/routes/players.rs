use std::collections::HashMap;

use axum::extract::{Path, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use prism_core::PrismError;
use prism_db::repos::{playback::visible_players, profiles::ProfileScope};
use prism_protocol::{
    ActivePlayerDto, ControlPlayerRequest, PlayerAction, PlayerTransport, ReportPlayerRequest,
    ServerEvent,
};
use uuid::Uuid;

use crate::auth::AuthUser;
use crate::dashboard::SenderCheck;
use crate::error::AppResult;
use crate::events::Audience;
use crate::state::WorkerState;

const MAX_SAFE_POSITION_MS: u64 = (1 << 53) - 1;

fn missing() -> PrismError {
    PrismError::NotFound("Player unavailable".into())
}

fn valid_position(action: PlayerAction, duration_ms: Option<i64>) -> bool {
    match action {
        PlayerAction::Seek { position_ms } => {
            position_ms <= MAX_SAFE_POSITION_MS
                && duration_ms
                    .is_some_and(|duration| duration > 0 && position_ms <= duration as u64)
        }
        _ => true,
    }
}

pub async fn report(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path(session_id): Path<Uuid>,
    Json(mut update): Json<ReportPlayerRequest>,
) -> AppResult<Response> {
    if update.sequence == 0 {
        return Err(PrismError::BadRequest("Player sequence starts at 1".into()).into());
    }
    if update
        .playback
        .is_some_and(|snapshot| snapshot.position_ms > MAX_SAFE_POSITION_MS)
    {
        return Err(PrismError::BadRequest("Invalid player position".into()).into());
    }
    let limits = auth.restrictions(&state).await?;
    let scope = ProfileScope::new(auth.user.id, limits.profile_id);
    let opened = state.live.live_session(session_id).ok_or_else(missing)?;
    let sources = [opened.player_source(scope).ok_or_else(missing)?];
    let current = visible_players(state.db.pool(), auth.session_id, scope, &limits, &sources)
        .await?
        .into_iter()
        .find(|row| row.current)
        .ok_or_else(missing)?;
    if !current.listen && update.transport.is_some() {
        update.transport = Some(PlayerTransport::Single);
    }
    let checked = if let Some((revision, sender, action)) =
        opened.player.as_ref().and_then(|player| player.pending())
    {
        let allowed = opened.failure().is_none()
            && (opened.delivery != "transcode"
                || state
                    .transcoder
                    .active_sessions()
                    .await
                    .iter()
                    .any(|(id, _)| *id == session_id))
            && visible_players(state.db.pool(), sender, scope, &limits, &sources)
                .await?
                .iter()
                .any(|row| !row.current && valid_position(action, row.duration_ms));
        Some(SenderCheck { revision, allowed })
    } else {
        None
    };
    let command = state.live.report_player(session_id, update, checked)?;
    Ok(match command {
        Some(command) => (
            [(header::CACHE_CONTROL, "private, no-store")],
            Json(command),
        )
            .into_response(),
        None => StatusCode::NO_CONTENT.into_response(),
    })
}

pub async fn list(
    State(state): State<WorkerState>,
    auth: AuthUser,
) -> AppResult<impl IntoResponse> {
    let (_, players) = authorized_players(&state, &auth).await?;
    Ok((
        [(header::CACHE_CONTROL, "private, no-store")],
        Json(players),
    ))
}

pub async fn command(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path(player_id): Path<Uuid>,
    Json(request): Json<ControlPlayerRequest>,
) -> AppResult<impl IntoResponse> {
    let (scope, players) = authorized_players(&state, &auth).await?;
    let player = players
        .into_iter()
        .find(|row| row.player_id == player_id && row.controls.is_some())
        .ok_or_else(missing)?;
    if !valid_position(request.action, player.duration_ms) {
        return Err(PrismError::BadRequest("Seek outside this title".into()).into());
    }
    let queued = state
        .live
        .queue_command(player_id, request, auth.session_id)?;
    state.emit_to(
        ServerEvent::PlayerCommandPending,
        Audience::Profile {
            user_id: scope.user_id,
            profile_id: scope.profile_id,
        },
    );
    Ok((StatusCode::ACCEPTED, Json(queued)))
}

async fn authorized_players(
    state: &WorkerState,
    auth: &AuthUser,
) -> AppResult<(ProfileScope, Vec<ActivePlayerDto>)> {
    let limits = auth.restrictions(state).await?;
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
    for (source, snapshot, controls) in state.live.active_players(scope, &active) {
        snapshots.insert(source.player_id, (snapshot, controls));
        sources.push(source);
    }
    let players =
        visible_players(state.db.pool(), auth.session_id, scope, &limits, &sources).await?;
    let result: Vec<_> = players
        .into_iter()
        .filter_map(|row| {
            let (playback, controls) = snapshots.remove(&row.player_id)?;
            Some(ActivePlayerDto {
                player_id: row.player_id,
                current: row.current,
                device_name: row.device_name,
                platform: row.platform,
                title: row.title,
                duration_ms: row.duration_ms,
                playback,
                controls: controls.filter(|_| !row.current),
            })
        })
        .collect();
    Ok((scope, result))
}
