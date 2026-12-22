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
}
