use std::collections::HashMap;

use axum::extract::{Path, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use prism_core::{ClientTab, ItemKind, PrismError};
use prism_db::repos::{
    playback::visible_players,
    profiles::{ContentRestrictions, ProfileScope},
};
use prism_protocol::{
    ActivePlayerDto, ControlPlayerRequest, FinishMoveRequest, PlayerAction, PlayerCommandStatus,
    PlayerState, PlayerTransport, QueueMoveDto, ReportPlayerRequest, ServerEvent,
};
use uuid::Uuid;

use crate::auth::AuthUser;
use crate::dashboard::{QueueOffer, SenderCheck};
use crate::error::AppResult;
use crate::events::Audience;
use crate::routes::playlists::{summaries, Viewer};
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
    if let Some(queue) = &update.paused_queue {
        if !current.listen
            || update.transport.is_none()
            || !update
                .playback
                .is_some_and(|sample| sample.state == PlayerState::Paused)
            || queue.item_ids.len() > 1000
            || queue.item_ids.get(queue.current_index as usize) != Some(&opened.item_id)
            || !(75..=300).contains(&queue.rate_percent)
        {
            return Err(PrismError::BadRequest("Invalid paused queue".into()).into());
        }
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
        let allowed = match action {
            PlayerAction::Release {
                destination_player_id,
            } if allowed => {
                destination_ready(
                    &state,
                    sender,
                    scope,
                    &limits,
                    sources[0].player_id,
                    destination_player_id,
                )
                .await?
            }
            _ => allowed,
        };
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
    if matches!(request.action, PlayerAction::Release { .. }) {
        return Err(PrismError::BadRequest("Use the playback move endpoint".into()).into());
    }
    let (scope, players) = authorized_players(&state, &auth).await?;
    let player = players
        .into_iter()
        .find(|row| row.player_id == player_id && row.controls.is_some())
        .ok_or_else(missing)?;
    if !valid_position(request.action, player.duration_ms) {
        return Err(PrismError::BadRequest("Seek outside this title".into()).into());
    }
    queue_and_notify(&state, scope, auth.session_id, player_id, request)
}

fn queue_and_notify(
    state: &WorkerState,
    scope: ProfileScope,
    sender: Uuid,
    player_id: Uuid,
    request: ControlPlayerRequest,
) -> AppResult<impl IntoResponse> {
    let queued = state.live.queue_command(player_id, request, sender)?;
    state.emit_to(
        ServerEvent::PlayerCommandPending,
        Audience::Profile {
            user_id: scope.user_id,
            profile_id: scope.profile_id,
        },
    );
    Ok((StatusCode::ACCEPTED, Json(queued)))
}

async fn move_source(
    state: &WorkerState,
    auth: &AuthUser,
    player_id: Uuid,
) -> AppResult<(Viewer, QueueOffer)> {
    let (scope, players) = authorized_players(state, auth).await?;
    let controls = players
        .iter()
        .find(|player| player.player_id == player_id)
        .and_then(|player| player.controls)
        .filter(|controls| controls.can_move && controls.status != PlayerCommandStatus::Pending)
        .ok_or_else(missing)?;
    let offer = state
        .live
        .queue_offer(scope, player_id)
        .filter(|offer| offer.revision == controls.revision)
        .ok_or_else(missing)?;
    let viewer = Viewer::load(state, auth).await?;
    if viewer.scope != scope {
        return Err(missing().into());
    }
    Ok((viewer, offer))
}

pub async fn prepare_move(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path(player_id): Path<Uuid>,
) -> AppResult<impl IntoResponse> {
    let (viewer, offer) = move_source(&state, &auth, player_id).await?;
    let items = summaries(&state, &viewer, &offer.queue.item_ids).await?;
    if items.len() != offer.queue.item_ids.len()
        || items.iter().any(|(_, item)| {
            item.client_tab != ClientTab::Listen
                || !matches!(
                    item.item_kind,
                    ItemKind::Track
                        | ItemKind::Audiobook
                        | ItemKind::PodcastEpisode
                        | ItemKind::UnclassifiedAudio
                )
        })
    {
        return Err(missing().into());
    }
    Ok((
        [(header::CACHE_CONTROL, "private, no-store")],
        Json(QueueMoveDto {
            revision: offer.revision,
            observed_at_ms: chrono::Utc::now().timestamp_millis(),
            media_file_id: offer.source.file_id,
            position_ms: offer.position_ms,
            queue: (*offer.queue).clone(),
            items: items.into_iter().map(|(_, item)| item).collect(),
        }),
    ))
}

async fn destination_ready(
    state: &WorkerState,
    sender: Uuid,
    scope: ProfileScope,
    limits: &ContentRestrictions,
    player_id: Uuid,
    destination_id: Uuid,
) -> AppResult<bool> {
    let Some(original) = state.live.queue_offer(scope, player_id) else {
        return Ok(false);
    };
    let Some(destination) = state.live.queue_offer(scope, destination_id) else {
        return Ok(false);
    };
    let matching = original.source.file_id == destination.source.file_id
        && original.source.item_id == destination.source.item_id
        && original.position_ms.abs_diff(destination.position_ms) <= 50
        && original.queue == destination.queue;
    if !matching {
        return Ok(false);
    }
    let rows = visible_players(
        state.db.pool(),
        sender,
        scope,
        limits,
        &[destination.source],
    )
    .await?;
    let ready = rows.iter().any(|row| row.current && row.listen);
    Ok(ready)
}

pub async fn finish_move(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path(player_id): Path<Uuid>,
    Json(request): Json<FinishMoveRequest>,
) -> AppResult<impl IntoResponse> {
    let (viewer, offer) = move_source(&state, &auth, player_id).await?;
    let destination = state
        .live
        .live_session(request.destination_session_id)
        .filter(|opened| opened.opened_at.timestamp_millis() >= request.observed_at_ms)
        .and_then(|opened| opened.player_source(viewer.scope))
        .ok_or_else(missing)?;
    if request.revision != offer.revision
        || !destination_ready(
            &state,
            auth.session_id,
            viewer.scope,
            &viewer.restrictions,
            player_id,
            destination.player_id,
        )
        .await?
    {
        return Err(PrismError::Conflict("The player changed during the move".into()).into());
    }
    let visible = viewer.visible_items(&state, &offer.queue.item_ids).await?;
    if offer
        .queue
        .item_ids
        .iter()
        .any(|id| !visible.contains_key(id))
    {
        return Err(missing().into());
    }
    queue_and_notify(
        &state,
        viewer.scope,
        auth.session_id,
        player_id,
        ControlPlayerRequest {
            revision: request.revision,
            observed_at_ms: request.observed_at_ms,
            action: PlayerAction::Release {
                destination_player_id: destination.player_id,
            },
        },
    )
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
