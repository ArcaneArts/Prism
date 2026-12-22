//! Watch Together runtime: live rooms (engine + WebSocket fan-out), persistence of engine
//! effects, and the periodic ticker.

pub mod engine;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Utc};
use prism_core::{PrismError, Result};
use prism_db::repos::{catalog as catalog_repo, watch_party as wp_repo};
use prism_protocol::{
    WatchPartyChatDto, WatchPartyControlMode, WatchPartyRoomDto, WatchPartyServerMessage,
    WatchPartyStatus,
};
use tokio::sync::{broadcast, watch, Mutex};
use uuid::Uuid;

use crate::state::WorkerState;
use engine::{Effect, RoomEngine, SyncConfig};

pub fn now_ms() -> i64 {
    Utc::now().timestamp_millis()
}

/// A serialized server message, optionally addressed to a single member.
#[derive(Debug, Clone)]
pub struct Outbound {
    pub target: Option<Uuid>,
    pub json: Arc<str>,
}

pub struct LiveRoom {
    pub id: Uuid,
    pub invite_code: String,
    pub name: String,
    pub item_id: Uuid,
    pub item_title: String,
    pub media_file_id: Option<Uuid>,
    pub created_at: DateTime<Utc>,
    pub engine: Mutex<RoomEngine>,
    pub(crate) membership_change: Mutex<()>,
    pub tx: broadcast::Sender<Outbound>,
}

impl LiveRoom {
    pub fn send(&self, target: Option<Uuid>, msg: &WatchPartyServerMessage) {
        if let Ok(json) = serde_json::to_string(msg) {
            let _ = self.tx.send(Outbound {
                target,
                json: json.into(),
            });
        }
    }

    pub fn dto_from(&self, engine: &RoomEngine) -> WatchPartyRoomDto {
        WatchPartyRoomDto {
            id: self.id,
            invite_code: self.invite_code.clone(),
            name: self.name.clone(),
            item_id: self.item_id,
            item_title: self.item_title.clone(),
            media_file_id: self.media_file_id,
            state: engine.state(),
            members: engine.members(),
            created_at: self.created_at,
            ws_path: format!("/api/v1/watch-party/{}/ws", self.id),
        }
    }

    pub async fn dto(&self) -> WatchPartyRoomDto {
        let engine = self.engine.lock().await;
        self.dto_from(&engine)
    }
}

pub struct WatchPartyHub {
    rooms: Mutex<HashMap<Uuid, Arc<LiveRoom>>>,
    cfg: SyncConfig,
}

impl Default for WatchPartyHub {
    fn default() -> Self {
        Self::new(SyncConfig::default())
    }
}

impl WatchPartyHub {
    pub fn new(cfg: SyncConfig) -> Self {
        Self {
            rooms: Mutex::new(HashMap::new()),
            cfg,
        }
    }

    pub fn config(&self) -> SyncConfig {
        self.cfg
    }

    async fn item_meta(state: &WorkerState, item_id: Uuid) -> Result<(String, Option<i64>)> {
        let item = catalog_repo::get_media_item(state.db.pool(), item_id)
            .await?
            .ok_or_else(|| PrismError::NotFound(format!("item {item_id}")))?;
        Ok((item.title, item.duration_ms))
    }

    /// Registers a freshly created room.
    pub async fn insert_new(
        &self,
        state: &WorkerState,
        row: &wp_repo::WatchPartyRoomRow,
        host_name: &str,
    ) -> Result<Arc<LiveRoom>> {
        let (item_title, duration) = Self::item_meta(state, row.item_id).await?;
        let engine = RoomEngine::new(
            self.cfg,
            row.host_user_id,
            host_name,
            WatchPartyControlMode::parse(&row.control_mode),
            row.position_ms,
            duration,
            now_ms(),
        );
        let room = Arc::new(Self::live(row, item_title, engine));
        self.rooms.lock().await.insert(row.id, room.clone());
        Ok(room)
    }

    fn live(row: &wp_repo::WatchPartyRoomRow, item_title: String, engine: RoomEngine) -> LiveRoom {
        let (tx, _) = broadcast::channel(256);
        LiveRoom {
            id: row.id,
            invite_code: row.invite_code.clone(),
            name: row.name.clone(),
            item_id: row.item_id,
            item_title,
            media_file_id: row.media_file_id,
            created_at: row.created_at,
            engine: Mutex::new(engine),
            membership_change: Mutex::new(()),
            tx,
        }
    }

    /// Returns the live room, loading (restoring) it from Postgres when not in memory.
    pub async fn get_or_load(&self, state: &WorkerState, room_id: Uuid) -> Result<Arc<LiveRoom>> {
        if let Some(room) = self.rooms.lock().await.get(&room_id).cloned() {
            return Ok(room);
        }
        let row = wp_repo::get_room(state.db.pool(), room_id)
            .await?
            .ok_or_else(|| PrismError::NotFound(format!("watch party {room_id}")))?;
        if row.closed_at.is_some() {
            return Err(PrismError::NotFound(format!(
                "watch party {room_id} has ended"
            )));
        }
        let (item_title, duration) = Self::item_meta(state, row.item_id).await?;
        let members: Vec<(Uuid, String, DateTime<Utc>)> =
            wp_repo::list_members(state.db.pool(), room_id, true)
                .await?
                .into_iter()
                .map(|m| (m.user_id, m.display_name, m.joined_at))
                .collect();
        let engine = RoomEngine::restore(
            self.cfg,
            row.host_user_id,
            WatchPartyControlMode::parse(&row.control_mode),
            WatchPartyStatus::parse(&row.status),
            row.position_ms,
            row.state_version.max(1) as u64,
            duration,
            &members,
            now_ms(),
        );
        let mut rooms = self.rooms.lock().await;
        let room = rooms
            .entry(room_id)
            .or_insert_with(|| Arc::new(Self::live(&row, item_title, engine)))
            .clone();
        Ok(room)
    }

    pub async fn get_loaded(&self, room_id: Uuid) -> Option<Arc<LiveRoom>> {
        self.rooms.lock().await.get(&room_id).cloned()
    }

    pub async fn remove(&self, room_id: Uuid) {
        self.rooms.lock().await.remove(&room_id);
    }

    pub async fn loaded_rooms(&self) -> Vec<Arc<LiveRoom>> {
        self.rooms.lock().await.values().cloned().collect()
    }

    /// Runs an engine operation and applies its effects (WS fan-out + persistence).
    pub async fn run<F>(&self, state: &WorkerState, room: &Arc<LiveRoom>, op: F) -> Result<()>
    where
        F: FnOnce(&mut RoomEngine, i64) -> Result<Vec<Effect>>,
    {
        let (effects, snapshot) = {
            let mut engine = room.engine.lock().await;
            let now = now_ms();
            let fx = op(&mut engine, now)?;
            let snapshot = (
                engine.state(),
                engine.members(),
                engine.projected_position(now),
            );
            // Fan-out happens under the engine lock so messages are totally ordered per room.
            emit_effects(room, &fx, &snapshot.0, &snapshot.1, now);
            (fx, snapshot)
        };
        persist_effects(state, room, &effects, &snapshot.0, snapshot.2).await;
        if effects.contains(&Effect::Close) {
            self.remove(room.id).await;
        }
        Ok(())
    }

    /// Spawns the periodic ticker (barrier timeouts, auto-end, member presence refresh).
    pub fn spawn_ticker(
        state: WorkerState,
        mut shutdown: watch::Receiver<bool>,
    ) -> tokio::task::JoinHandle<()> {
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_millis(250));
            let mut presence_tick = 0u32;
            loop {
                tokio::select! {
                    _ = interval.tick() => {}
                    changed = shutdown.changed() => {
                        if changed.is_err() || *shutdown.borrow() { break; }
                    }
                }
                presence_tick = presence_tick.wrapping_add(1);
                let hub = state.watch_parties.clone();
                for room in hub.loaded_rooms().await {
                    let refresh_members = presence_tick.is_multiple_of(8);
                    let _ = hub
                        .run(&state, &room, |e, now| {
                            let mut fx = e.tick(now);
                            if refresh_members && !e.connected_members().is_empty() {
                                fx.push(Effect::BroadcastMembers);
                            }
                            Ok(fx)
                        })
                        .await;
                }
            }
        })
    }
}

fn emit_effects(
    room: &LiveRoom,
    effects: &[Effect],
    state_dto: &prism_protocol::WatchPartyStateDto,
    members: &[prism_protocol::WatchPartyMemberDto],
    now: i64,
) {
    let mut sent_state = false;
    let mut sent_members = false;
    for fx in effects {
        match fx {
            Effect::BroadcastState if !sent_state => {
                sent_state = true;
                room.send(
                    None,
                    &WatchPartyServerMessage::State {
                        state: state_dto.clone(),
                        server_time_ms: now,
                    },
                );
            }
            Effect::BroadcastMembers if !sent_members => {
                sent_members = true;
                room.send(
                    None,
                    &WatchPartyServerMessage::Members {
                        members: members.to_vec(),
                    },
                );
            }
            Effect::Correct {
                user,
                drift_ms,
                playback_rate,
                hard_seek_to_ms,
            } => {
                room.send(
                    Some(*user),
                    &WatchPartyServerMessage::Correction {
                        drift_ms: *drift_ms,
                        playback_rate: *playback_rate,
                        hard_seek_to_ms: *hard_seek_to_ms,
                    },
                );
            }
            Effect::Error {
                user,
                code,
                message,
            } => {
                room.send(
                    Some(*user),
                    &WatchPartyServerMessage::Error {
                        code: code.to_string(),
                        message: message.clone(),
                    },
                );
            }
            Effect::Close => {
                room.send(
                    None,
                    &WatchPartyServerMessage::Closed {
                        reason: "the watch party has ended".into(),
                    },
                );
            }
            _ => {}
        }
    }
}

async fn persist_effects(
    state: &WorkerState,
    room: &LiveRoom,
    effects: &[Effect],
    snapshot: &prism_protocol::WatchPartyStateDto,
    position_now: i64,
) {
    let pool = state.db.pool();
    if effects.contains(&Effect::Persist) {
        // Persist the *current* position so a restart resumes where the room actually is.
        if let Err(e) = wp_repo::save_room_state(
            pool,
            room.id,
            snapshot.status.as_str(),
            position_now,
            snapshot.playback_rate,
            snapshot.version as i64,
        )
        .await
        {
            tracing::warn!("watch party {}: failed to persist state: {e}", room.id);
        }
        if let Err(e) = sync_host_and_mode(state, room.id, snapshot).await {
            tracing::warn!("watch party {}: failed to persist host/mode: {e}", room.id);
        }
    }
    for fx in effects {
        if let Effect::Log {
            user,
            event_type,
            position_ms,
        } = fx
        {
            let _ = wp_repo::append_event(
                pool,
                room.id,
                *user,
                event_type,
                *position_ms,
                &serde_json::json!({}),
            )
            .await;
        }
    }
    if effects.contains(&Effect::Close) {
        let _ = wp_repo::close_room(pool, room.id).await;
    }
}

async fn sync_host_and_mode(
    state: &WorkerState,
    room_id: Uuid,
    snapshot: &prism_protocol::WatchPartyStateDto,
) -> Result<()> {
    let pool = state.db.pool();
    let row = wp_repo::get_room(pool, room_id).await?;
    if let Some(row) = row {
        if row.host_user_id != snapshot.host_user_id {
            wp_repo::set_host(pool, room_id, snapshot.host_user_id).await?;
        }
        if row.control_mode != snapshot.control_mode.as_str() {
            wp_repo::set_control_mode(pool, room_id, snapshot.control_mode.as_str()).await?;
        }
    }
    Ok(())
}

pub fn chat_row_to_dto(
    row: &wp_repo::WatchPartyEventRow,
    names: &HashMap<Uuid, String>,
) -> Option<WatchPartyChatDto> {
    let user_id = row.user_id?;
    Some(WatchPartyChatDto {
        id: row.id,
        user_id,
        display_name: names
            .get(&user_id)
            .cloned()
            .unwrap_or_else(|| "Someone".into()),
        kind: row.event_type.clone(),
        text: row
            .payload
            .get("text")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string(),
        position_ms: row.position_ms,
        created_at: row.created_at,
    })
}

/// Human-friendly invite code alphabet (no 0/O/1/I/L).
const CODE_ALPHABET: &[u8] = b"ABCDEFGHJKMNPQRSTUVWXYZ23456789";

pub fn generate_invite_code() -> String {
    let bytes = *Uuid::new_v4().as_bytes();
    bytes
        .iter()
        .take(6)
        .map(|b| CODE_ALPHABET[*b as usize % CODE_ALPHABET.len()] as char)
        .collect()
}
