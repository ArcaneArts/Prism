use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum PlayerState {
    Playing,
    Paused,
    Buffering,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct PlayerSnapshot {
    pub state: PlayerState,
    pub position_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ReportPlayerRequest {
    pub sequence: u32,
    pub playback: Option<PlayerSnapshot>,
    pub transport: Option<PlayerTransport>,
    pub acknowledgement: Option<PlayerAcknowledgement>,
    pub paused_queue: Option<PausedQueue>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum QueueRepeat {
    Off,
    All,
    One,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PausedQueue {
    pub item_ids: Vec<Uuid>,
    pub current_index: u32,
    pub shuffle: bool,
    pub repeat: QueueRepeat,
    pub rate_percent: u16,
    pub skip_silence: bool,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct QueueMoveDto {
    pub revision: Uuid,
    pub observed_at_ms: i64,
    pub media_file_id: Uuid,
    pub position_ms: u64,
    pub queue: PausedQueue,
    pub items: Vec<crate::MediaItemSummaryDto>,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct FinishMoveRequest {
    pub revision: Uuid,
    pub observed_at_ms: i64,
    pub destination_session_id: Uuid,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum PlayerTransport {
    Single,
    Queue { previous: bool, next: bool },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum PlayerAction {
    Play,
    Pause,
    Seek { position_ms: u64 },
    Previous,
    Next,
    Release { destination_player_id: Uuid },
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ControlPlayerRequest {
    pub revision: Uuid,
    pub observed_at_ms: i64,
    pub action: PlayerAction,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, ToSchema)]
pub struct PlayerCommand {
    pub revision: Uuid,
    pub action: PlayerAction,
    pub expires_in_ms: u32,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, ToSchema)]
pub struct PlayerAcknowledgement {
    pub revision: Uuid,
    pub applied: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum PlayerCommandStatus {
    Ready,
    Pending,
    Rejected,
    Expired,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, ToSchema)]
pub struct PlayerControls {
    pub revision: Uuid,
    pub observed_at_ms: i64,
    pub transport: PlayerTransport,
    pub status: PlayerCommandStatus,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub can_move: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ActivePlayerDto {
    pub player_id: Uuid,
    pub current: bool,
    pub device_name: String,
    pub platform: String,
    pub title: String,
    pub duration_ms: Option<i64>,
    pub playback: PlayerSnapshot,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub controls: Option<PlayerControls>,
}
