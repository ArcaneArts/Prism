//! Watch Together REST endpoints and the per-room sync WebSocket.

use std::collections::HashMap;
use std::sync::Arc;

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, State};
use axum::response::IntoResponse;
use axum::Json;
use prism_core::PrismError;
use prism_db::repos::{
    catalog as catalog_repo, phase2 as phase2_repo, profiles as profiles_repo, users as users_repo,
    watch_party as wp_repo,
};
use prism_protocol::{
    CreateWatchPartyRequest, JoinWatchPartyRequest, WatchPartyChatDto, WatchPartyClientMessage,
    WatchPartyControlMode, WatchPartyRoomDto, WatchPartyServerMessage,
};
use uuid::Uuid;

use crate::auth::AuthUser;
use crate::error::AppResult;
use crate::state::WorkerState;
use crate::watch_party::{chat_row_to_dto, generate_invite_code, now_ms, LiveRoom};

const MAX_CHAT_LEN: usize = 500;
const MAX_REACTION_LEN: usize = 16;

/// Ensures the caller may watch `item_id` together: a video item in a library they can read and
/// within their (profile) rating ceiling. Enforced on create *and* on every join.
async fn ensure_watchable(
    state: &WorkerState,
    auth: &AuthUser,
    item_id: Uuid,
) -> AppResult<catalog_repo::MediaItemRow> {
    let pool = state.db.pool();
    let item = catalog_repo::get_media_item(pool, item_id)
        .await?
        .ok_or_else(|| PrismError::NotFound("media item not found".into()))?;
    if !users_repo::check_library_access(pool, &auth.user, item.library_id, false).await? {
        return Err(PrismError::Forbidden("no access to library".into()).into());
    }
    let video = match item.item_kind.as_str() {
        "movie" | "episode" | "extra" | "unclassified_video" => true,
        "podcast_episode" => phase2_repo::get_podcast_episode_details(pool, item_id)
            .await?
            .map(|d| d.is_video)
            .unwrap_or(false),
        _ => false,
    };
    if !video {
        return Err(PrismError::BadRequest(
            "watch parties support movies, TV episodes and video podcasts".into(),
        )
        .into());
    }
    let restrictions = auth.restrictions(state).await?;
    if !profiles_repo::item_allowed(pool, item_id, &restrictions).await? {
        return Err(PrismError::Forbidden(
            "this title is above the active profile's rating limit".into(),
        )
        .into());
    }
    Ok(item)
}

async fn member_room(
    state: &WorkerState,
    auth: &AuthUser,
    room_id: Uuid,
) -> AppResult<Arc<LiveRoom>> {
    let room = state.watch_parties.get_or_load(state, room_id).await?;
    let is_member = room.engine.lock().await.is_member(auth.user.id);
    if !is_member {
        return Err(PrismError::Forbidden(
            "join this watch party with its invite code first".into(),
        )
        .into());
    }
    Ok(room)
}

pub async fn create_watch_party(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Json(req): Json<CreateWatchPartyRequest>,
) -> AppResult<Json<WatchPartyRoomDto>> {
    let item = ensure_watchable(&state, &auth, req.item_id).await?;
    let pool = state.db.pool();
    if let Some(file_id) = req.media_file_id {
        let belongs = catalog_repo::list_media_files_for_item(pool, item.id)
            .await?
            .iter()
            .any(|f| f.id == file_id);
        if !belongs {
            return Err(PrismError::BadRequest(
                "media_file_id does not belong to this item".into(),
            )
            .into());
        }
    }
    let name = req
        .name
        .as_deref()
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .map(|n| n.chars().take(80).collect::<String>())
        .unwrap_or_else(|| format!("{}'s Watch Party", auth.user.display_name));
    let mode = req.control_mode.unwrap_or(WatchPartyControlMode::HostOnly);
    let profile = auth.active_profile_id(&state).await?;
    let mut row = None;
    for _ in 0..8 {
        match wp_repo::create_room(
            pool,
            &generate_invite_code(),
            &name,
            auth.user.id,
            profile,
            &auth.user.display_name,
            item.id,
            req.media_file_id,
            mode.as_str(),
        )
        .await
        {
            Ok(r) => {
                row = Some(r);
                break;
            }
            Err(PrismError::Conflict(_)) => continue, // invite code collision; retry
            Err(e) => return Err(e.into()),
        }
    }
    let mut row =
        row.ok_or_else(|| PrismError::Internal("could not allocate an invite code".into()))?;
    if let Some(start) = req.start_position_ms.filter(|p| *p > 0) {
        wp_repo::save_room_state(pool, row.id, "idle", start, 1.0, 1).await?;
        row.position_ms = start;
        row.state_version = 1;
    }
    let room = state
        .watch_parties
        .insert_new(&state, &row, &auth.user.display_name)
        .await?;
    wp_repo::append_event(
        pool,
        row.id,
        Some(auth.user.id),
        "create",
        Some(row.position_ms),
        &serde_json::json!({}),
    )
    .await?;
    Ok(Json(room.dto().await))
}

pub async fn list_watch_parties(
    State(state): State<WorkerState>,
    auth: AuthUser,
) -> AppResult<Json<Vec<WatchPartyRoomDto>>> {
    let rows = wp_repo::list_rooms_for_user(state.db.pool(), auth.user.id).await?;
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        if let Ok(room) = state.watch_parties.get_or_load(&state, row.id).await {
            out.push(room.dto().await);
        }
    }
    Ok(Json(out))
}

pub async fn get_watch_party(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path(room_id): Path<Uuid>,
) -> AppResult<Json<WatchPartyRoomDto>> {
    let room = member_room(&state, &auth, room_id).await?;
    Ok(Json(room.dto().await))
}

pub async fn join_watch_party(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Json(req): Json<JoinWatchPartyRequest>,
) -> AppResult<Json<WatchPartyRoomDto>> {
    let pool = state.db.pool();
    let row = wp_repo::get_room_by_code(pool, &req.invite_code)
        .await?
        .filter(|r| r.closed_at.is_none())
        .ok_or_else(|| {
            PrismError::NotFound("no active watch party with that invite code".into())
        })?;
    // Library + kids-profile enforcement for every joiner, not only the host.
    ensure_watchable(&state, &auth, row.item_id).await?;
    let room = state.watch_parties.get_or_load(&state, row.id).await?;
    let profile = auth.active_profile_id(&state).await?;
    wp_repo::upsert_member(pool, row.id, auth.user.id, profile, &auth.user.display_name).await?;
    let name = auth.user.display_name.clone();
    let user = auth.user.id;
    state
        .watch_parties
        .run(&state, &room, move |e, now| e.add_member(user, &name, now))
        .await?;
    wp_repo::append_event(
        pool,
        row.id,
        Some(user),
        "join",
        None,
        &serde_json::json!({}),
    )
    .await?;
    Ok(Json(room.dto().await))
}

pub async fn leave_watch_party(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path(room_id): Path<Uuid>,
) -> AppResult<Json<serde_json::Value>> {
    let room = member_room(&state, &auth, room_id).await?;
    wp_repo::mark_member_left(state.db.pool(), room_id, auth.user.id).await?;
    let user = auth.user.id;
    state
        .watch_parties
        .run(&state, &room, move |e, now| e.remove_member(user, now))
        .await?;
    Ok(Json(serde_json::json!({ "left": true })))
}

pub async fn close_watch_party(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path(room_id): Path<Uuid>,
) -> AppResult<Json<serde_json::Value>> {
    let room = member_room(&state, &auth, room_id).await?;
    if room.engine.lock().await.host() != auth.user.id {
        return Err(PrismError::Forbidden("only the host can end the watch party".into()).into());
    }
    state
        .watch_parties
        .run(&state, &room, |e, _| e.close())
        .await?;
    Ok(Json(serde_json::json!({ "closed": true })))
}

pub async fn watch_party_ws(
    ws: WebSocketUpgrade,
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path(room_id): Path<Uuid>,
) -> AppResult<impl IntoResponse> {
    let room = member_room(&state, &auth, room_id).await?;
    Ok(ws.on_upgrade(move |socket| handle_socket(socket, state, room, auth)))
}

async fn recent_chat(state: &WorkerState, room: &LiveRoom) -> Vec<WatchPartyChatDto> {
    let pool = state.db.pool();
    let names: HashMap<Uuid, String> = wp_repo::list_members(pool, room.id, false)
        .await
        .unwrap_or_default()
        .into_iter()
        .map(|m| (m.user_id, m.display_name))
        .collect();
    wp_repo::recent_events(pool, room.id, &["chat", "reaction"], 50)
        .await
        .unwrap_or_default()
        .iter()
        .filter_map(|r| chat_row_to_dto(r, &names))
        .collect()
}

async fn send_json(socket: &mut WebSocket, msg: &WatchPartyServerMessage) -> bool {
    match serde_json::to_string(msg) {
        Ok(text) => socket.send(Message::Text(text.into())).await.is_ok(),
        Err(_) => true,
    }
}

async fn handle_socket(
    mut socket: WebSocket,
    state: WorkerState,
    room: Arc<LiveRoom>,
    auth: AuthUser,
) {
    let user = auth.user.id;
    let mut rx = room.tx.subscribe();
    let welcome = WatchPartyServerMessage::Welcome {
        room: room.dto().await,
        you: user,
        server_time_ms: now_ms(),
        recent_chat: recent_chat(&state, &room).await,
    };
    if !send_json(&mut socket, &welcome).await {
        return;
    }
    let hub = state.watch_parties.clone();
    let _ = hub
        .run(&state, &room, move |e, now| e.connect(user, now))
        .await;

    loop {
        tokio::select! {
            out = rx.recv() => match out {
                Ok(out) => {
                    if out.target.is_some_and(|t| t != user) {
                        continue;
                    }
                    if socket.send(Message::Text(out.json.to_string().into())).await.is_err() {
                        break;
                    }
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                    // Fell behind: resync with a full snapshot.
                    let dto = room.dto().await;
                    let ok = send_json(&mut socket, &WatchPartyServerMessage::State { state: dto.state, server_time_ms: now_ms() }).await
                        && send_json(&mut socket, &WatchPartyServerMessage::Members { members: dto.members }).await;
                    if !ok { break; }
                }
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            },
            incoming = socket.recv() => {
                let text = match incoming {
                    Some(Ok(Message::Text(t))) => t.to_string(),
                    Some(Ok(Message::Ping(p))) => {
                        if socket.send(Message::Pong(p)).await.is_err() { break; }
                        continue;
                    }
                    Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                    _ => continue,
                };
                let msg: WatchPartyClientMessage = match serde_json::from_str(&text) {
                    Ok(m) => m,
                    Err(e) => {
                        let err = WatchPartyServerMessage::Error { code: "bad_message".into(), message: e.to_string() };
                        if !send_json(&mut socket, &err).await { break; }
                        continue;
                    }
                };
                match msg {
                    WatchPartyClientMessage::Ping { client_time_ms } => {
                        let pong = WatchPartyServerMessage::Pong { client_time_ms, server_time_ms: now_ms() };
                        if !send_json(&mut socket, &pong).await { break; }
                    }
                    WatchPartyClientMessage::Chat { ref text } | WatchPartyClientMessage::Reaction { emoji: ref text } => {
                        let is_chat = matches!(msg, WatchPartyClientMessage::Chat { .. });
                        let limit = if is_chat { MAX_CHAT_LEN } else { MAX_REACTION_LEN };
                        let text: String = text.trim().chars().take(limit).collect();
                        if text.is_empty() { continue; }
                        let position = Some(room.engine.lock().await.projected_position(now_ms()));
                        let kind = if is_chat { "chat" } else { "reaction" };
                        match wp_repo::append_event(state.db.pool(), room.id, Some(user), kind, position, &serde_json::json!({ "text": text })).await {
                            Ok(row) => {
                                let names = HashMap::from([(user, auth.user.display_name.clone())]);
                                if let Some(message) = chat_row_to_dto(&row, &names) {
                                    room.send(None, &WatchPartyServerMessage::Chat { message });
                                }
                            }
                            Err(e) => tracing::warn!("watch party chat persist failed: {e}"),
                        }
                    }
                    other => {
                        let _ = hub.run(&state, &room, move |e, now| e.handle(user, &other, now)).await;
                    }
                }
            }
        }
    }
    let _ = hub
        .run(&state, &room, move |e, now| e.disconnect(user, now))
        .await;
    let _ = wp_repo::touch_member(state.db.pool(), room.id, user).await;
}
