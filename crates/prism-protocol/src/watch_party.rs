//! Watch Together (Watch Party) REST DTOs and the WebSocket sync protocol.
//!
//! The worker is authoritative: it owns the room clock and broadcasts [`WatchPartyStateDto`]
//! snapshots. A client derives the expected position at server time `t` as
//! `position_ms + (t - anchor_server_time_ms) * playback_rate` while `status == playing`.
//! Every start / resume / seek goes through a **buffer barrier**: the server moves the room to
//! `buffering` with a new `barrier_epoch`, every member seeks to `position_ms` paused and replies
//! `buffer_state { epoch, ready: true }`; only when all active members are ready does the server
//! schedule playback to begin at a common `anchor_server_time_ms` slightly in the future.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum WatchPartyControlMode {
    /// Only the host may play / pause / seek.
    HostOnly,
    /// Every member may control playback.
    Open,
}

impl WatchPartyControlMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::HostOnly => "host_only",
            Self::Open => "open",
        }
    }

    pub fn parse(s: &str) -> Self {
        if s == "open" {
            Self::Open
        } else {
            Self::HostOnly
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum WatchPartyStatus {
    /// Created; nobody has pressed play yet (paused at `position_ms`).
    Idle,
    /// A buffer barrier is in progress; playback (re)starts when every member is ready.
    Buffering,
    Playing,
    Paused,
    Ended,
    Closed,
}

impl WatchPartyStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Buffering => "buffering",
            Self::Playing => "playing",
            Self::Paused => "paused",
            Self::Ended => "ended",
            Self::Closed => "closed",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "buffering" => Self::Buffering,
            "playing" => Self::Playing,
            "paused" => Self::Paused,
            "ended" => Self::Ended,
            "closed" => Self::Closed,
            _ => Self::Idle,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum WatchPartyRole {
    Host,
    Member,
}

/// Authoritative playback state of a room.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct WatchPartyStateDto {
    pub status: WatchPartyStatus,
    /// Media position at `anchor_server_time_ms`.
    pub position_ms: i64,
    /// Server wall-clock (Unix ms) the position is anchored to. While playing it may be slightly
    /// in the future: the coordinated start instant after a barrier.
    pub anchor_server_time_ms: i64,
    pub playback_rate: f32,
    /// Increments on every new buffer barrier (start / resume / seek).
    pub barrier_epoch: u64,
    /// Whether playback resumes automatically once the current barrier completes.
    pub resume_after_barrier: bool,
    /// Members the current barrier is still waiting for.
    pub waiting_for: Vec<Uuid>,
    /// Monotonic version, bumped on every state change.
    pub version: u64,
    pub control_mode: WatchPartyControlMode,
    pub host_user_id: Uuid,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct WatchPartyMemberDto {
    pub user_id: Uuid,
    pub display_name: String,
    pub role: WatchPartyRole,
    /// Connected over WebSocket right now.
    pub connected: bool,
    /// Ready for the current barrier epoch.
    pub ready: bool,
    /// Last reported position / drift (for the member list buffering indicator).
    pub last_position_ms: Option<i64>,
    pub drift_ms: Option<i64>,
    pub joined_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct WatchPartyRoomDto {
    pub id: Uuid,
    pub invite_code: String,
    pub name: String,
    pub item_id: Uuid,
    pub item_title: String,
    pub media_file_id: Option<Uuid>,
    pub state: WatchPartyStateDto,
    pub members: Vec<WatchPartyMemberDto>,
    pub created_at: DateTime<Utc>,
    /// Relative WebSocket path (append `?token=<access token>`).
    pub ws_path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CreateWatchPartyRequest {
    pub item_id: Uuid,
    pub media_file_id: Option<Uuid>,
    pub name: Option<String>,
    pub control_mode: Option<WatchPartyControlMode>,
    pub start_position_ms: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct JoinWatchPartyRequest {
    pub invite_code: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct WatchPartyChatDto {
    pub id: Uuid,
    pub user_id: Uuid,
    pub display_name: String,
    /// `chat` or `reaction`.
    pub kind: String,
    pub text: String,
    pub position_ms: Option<i64>,
    pub created_at: DateTime<Utc>,
}

/// Messages a client sends over the Watch Party WebSocket.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum WatchPartyClientMessage {
    /// Clock-sync probe; answered with `pong`.
    Ping {
        client_time_ms: i64,
    },
    /// Readiness for a barrier epoch (`ready=false` when the member starts re-buffering).
    BufferState {
        epoch: u64,
        ready: bool,
        position_ms: i64,
    },
    /// Periodic playback report (~every 500 ms while playing) used for drift correction.
    Report {
        position_ms: i64,
        playing: bool,
        playback_rate: f32,
        /// Server time the client believes this sample was taken at (after clock-offset correction).
        sampled_server_time_ms: i64,
    },
    Play,
    Pause {
        position_ms: Option<i64>,
    },
    Seek {
        position_ms: i64,
    },
    SetControlMode {
        mode: WatchPartyControlMode,
    },
    TransferHost {
        user_id: Uuid,
    },
    Chat {
        text: String,
    },
    Reaction {
        emoji: String,
    },
    /// The local media finished.
    Ended,
}

/// Messages the server sends over the Watch Party WebSocket.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum WatchPartyServerMessage {
    Welcome {
        room: WatchPartyRoomDto,
        you: Uuid,
        server_time_ms: i64,
        recent_chat: Vec<WatchPartyChatDto>,
    },
    Pong {
        client_time_ms: i64,
        server_time_ms: i64,
    },
    State {
        state: WatchPartyStateDto,
        server_time_ms: i64,
    },
    Members {
        members: Vec<WatchPartyMemberDto>,
    },
    /// Per-member drift correction: nudge `playback_rate` (|drift| below the hard bound) or, past
    /// the hard bound, seek to `hard_seek_to_ms`.
    Correction {
        drift_ms: i64,
        playback_rate: f32,
        hard_seek_to_ms: Option<i64>,
    },
    Chat {
        message: WatchPartyChatDto,
    },
    Error {
        code: String,
        message: String,
    },
    Closed {
        reason: String,
    },
}
