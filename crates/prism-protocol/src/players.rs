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

#[derive(Debug, Clone, Copy, Serialize, Deserialize, ToSchema)]
pub struct ReportPlayerRequest {
    pub sequence: u32,
    pub playback: Option<PlayerSnapshot>,
    pub transport: Option<PlayerTransport>,
    pub acknowledgement: Option<PlayerAcknowledgement>,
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
