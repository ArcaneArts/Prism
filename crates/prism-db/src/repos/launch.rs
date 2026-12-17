//! Resume on launch: each profile's last app state per device (migration 0016).

use chrono::{DateTime, Utc};
use prism_core::Result;
use sqlx::{FromRow, PgPool};

use super::db_err;
use super::profiles::ProfileScope;

#[derive(Debug, Clone, FromRow)]
pub struct LaunchStateRow {
    pub device_id: String,
    pub platform: String,
    pub state: serde_json::Value,
    pub client_updated_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

const COLS: &str = "device_id, platform, state, client_updated_at, updated_at";

/// The state to restore on `device_id`: its own, else the newest saved on `platform`, else the
/// newest the profile saved anywhere.
pub async fn get_for_device(
    pool: &PgPool,
    scope: &ProfileScope,
    device_id: &str,
    platform: Option<&str>,
) -> Result<Option<LaunchStateRow>> {
    sqlx::query_as::<_, LaunchStateRow>(&format!(
        "SELECT {COLS} FROM launch_states
         WHERE profile_key = $1
         ORDER BY (device_id = $2) DESC, (platform = $3) DESC NULLS LAST, client_updated_at DESC
         LIMIT 1"
    ))
    .bind(scope.key())
    .bind(device_id)
    .bind(platform)
    .fetch_optional(pool)
    .await
    .map_err(db_err("get_launch_state"))
}

/// Saves a device's state unless it already holds a newer one. Returns whether it was saved. A
/// clock ahead of the server's counts as now, so it can't lock out later writes.
pub async fn put(
    pool: &PgPool,
    scope: &ProfileScope,
    device_id: &str,
    platform: &str,
    state: &serde_json::Value,
    client_updated_at: DateTime<Utc>,
) -> Result<bool> {
    let saved = sqlx::query(
        "INSERT INTO launch_states (user_id, profile_id, device_id, platform, state, client_updated_at)
         VALUES ($1, $2, $3, $4, $5, LEAST($6, NOW()))
         ON CONFLICT (profile_key, device_id) DO UPDATE
         SET platform = EXCLUDED.platform, state = EXCLUDED.state,
             client_updated_at = EXCLUDED.client_updated_at, updated_at = NOW()
         WHERE launch_states.client_updated_at <= EXCLUDED.client_updated_at",
    )
    .bind(scope.user_id)
    .bind(scope.profile_id)
    .bind(device_id)
    .bind(platform)
    .bind(state)
    .bind(client_updated_at)
    .execute(pool)
    .await
    .map_err(db_err("put_launch_state"))?;
    Ok(saved.rows_affected() > 0)
}
