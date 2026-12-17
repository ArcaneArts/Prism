//! Resume on launch: what the app showed and had open on a device, kept per profile.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

/// The most a launch state may hold, serialized.
pub const MAX_LAUNCH_STATE_BYTES: usize = 64 * 1024;

/// What the app showed and had open when it last ran on a device, for the session's profile: the
/// mode, section and pages, and the audio, video or book that was open. The app restores it on
/// its next start. `state` belongs to the client; the worker keeps it as given (at most 64 KiB).
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct LaunchStateDto {
    /// The device it was saved on. A device with nothing saved gets another device's state.
    pub device_id: String,
    pub platform: String,
    pub state: serde_json::Value,
    /// When the device saved it.
    pub client_updated_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// `PUT /api/v1/me/launch-state`. An older `client_updated_at` than the one kept is ignored, so a
/// late write can't replace a newer state.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PutLaunchStateRequest {
    pub device_id: String,
    /// `web`, `desktop`, `ios` or `android`.
    pub platform: String,
    pub state: serde_json::Value,
    pub client_updated_at: DateTime<Utc>,
}

/// `GET /api/v1/me/launch-state`: this device's state, else the newest saved on the same
/// platform, else the newest anywhere (a fresh install or a cleared browser).
#[derive(Debug, Clone, Deserialize, IntoParams)]
pub struct LaunchStateQuery {
    pub device_id: String,
    pub platform: Option<String>,
}
