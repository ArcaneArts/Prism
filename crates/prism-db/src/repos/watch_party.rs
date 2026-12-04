//! Watch Together persistence. The live, authoritative room clock lives in the worker's in-memory
//! engine; these tables persist rooms, membership/presence, snapshots of the playback state (so a
//! worker restart resumes paused at the last known position) and the event / chat log.

use chrono::{DateTime, Utc};
use prism_core::{PrismError, Result};
use sqlx::{FromRow, PgPool};
use uuid::Uuid;

use super::db_err;

#[derive(Debug, Clone, FromRow)]
pub struct WatchPartyRoomRow {
    pub id: Uuid,
    pub invite_code: String,
    pub name: String,
    pub host_user_id: Uuid,
    pub host_profile_id: Option<Uuid>,
    pub item_id: Uuid,
    pub media_file_id: Option<Uuid>,
    pub control_mode: String,
    pub status: String,
    pub position_ms: i64,
    pub playback_rate: f32,
    pub state_version: i64,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub closed_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, FromRow)]
pub struct WatchPartyMemberRow {
    pub room_id: Uuid,
    pub user_id: Uuid,
    pub profile_id: Option<Uuid>,
    pub display_name: String,
    pub role: String,
    pub joined_at: DateTime<Utc>,
    pub last_seen_at: DateTime<Utc>,
    pub left_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, FromRow)]
pub struct WatchPartyEventRow {
    pub id: Uuid,
    pub room_id: Uuid,
    pub user_id: Option<Uuid>,
    pub event_type: String,
    pub position_ms: Option<i64>,
    pub payload: serde_json::Value,
    pub created_at: DateTime<Utc>,
}

const ROOM_COLS: &str =
    "id, invite_code, name, host_user_id, host_profile_id, item_id, media_file_id, control_mode, \
    status, position_ms, playback_rate, state_version, created_at, updated_at, closed_at";
const MEMBER_COLS: &str =
    "room_id, user_id, profile_id, display_name, role, joined_at, last_seen_at, left_at";

#[allow(clippy::too_many_arguments)]
pub async fn create_room(
    pool: &PgPool,
    invite_code: &str,
    name: &str,
    host_user_id: Uuid,
    host_profile_id: Option<Uuid>,
    host_display_name: &str,
    item_id: Uuid,
    media_file_id: Option<Uuid>,
    control_mode: &str,
) -> Result<WatchPartyRoomRow> {
    let mut tx = pool.begin().await.map_err(db_err("create_room"))?;
    let room = sqlx::query_as::<_, WatchPartyRoomRow>(&format!(
        "INSERT INTO watch_party_rooms (id, invite_code, name, host_user_id, host_profile_id, item_id, media_file_id, control_mode)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8) RETURNING {ROOM_COLS}"
    ))
    .bind(prism_core::new_id())
    .bind(invite_code)
    .bind(name.trim())
    .bind(host_user_id)
    .bind(host_profile_id)
    .bind(item_id)
    .bind(media_file_id)
    .bind(control_mode)
    .fetch_one(&mut *tx)
    .await
    .map_err(db_err("create_room"))?;
    sqlx::query(
        "INSERT INTO watch_party_members (room_id, user_id, profile_id, display_name, role) VALUES ($1, $2, $3, $4, 'host')",
    )
    .bind(room.id)
    .bind(host_user_id)
    .bind(host_profile_id)
    .bind(host_display_name)
    .execute(&mut *tx)
    .await
    .map_err(db_err("create_room"))?;
    tx.commit().await.map_err(db_err("create_room"))?;
    Ok(room)
}

pub async fn get_room(pool: &PgPool, room_id: Uuid) -> Result<Option<WatchPartyRoomRow>> {
    sqlx::query_as::<_, WatchPartyRoomRow>(&format!(
        "SELECT {ROOM_COLS} FROM watch_party_rooms WHERE id = $1"
    ))
    .bind(room_id)
    .fetch_optional(pool)
    .await
    .map_err(db_err("get_room"))
}

pub async fn get_room_by_code(
    pool: &PgPool,
    invite_code: &str,
) -> Result<Option<WatchPartyRoomRow>> {
    sqlx::query_as::<_, WatchPartyRoomRow>(&format!(
        "SELECT {ROOM_COLS} FROM watch_party_rooms WHERE UPPER(invite_code) = UPPER($1)"
    ))
    .bind(invite_code.trim())
    .fetch_optional(pool)
    .await
    .map_err(db_err("get_room_by_code"))
}

/// Open rooms the user hosts or is an active member of.
pub async fn list_rooms_for_user(pool: &PgPool, user_id: Uuid) -> Result<Vec<WatchPartyRoomRow>> {
    sqlx::query_as::<_, WatchPartyRoomRow>(&format!(
        "SELECT {} FROM watch_party_rooms r
         WHERE r.closed_at IS NULL
           AND (r.host_user_id = $1 OR EXISTS (
                SELECT 1 FROM watch_party_members m WHERE m.room_id = r.id AND m.user_id = $1 AND m.left_at IS NULL))
         ORDER BY r.created_at DESC",
        ROOM_COLS.split(", ").map(|c| format!("r.{c}")).collect::<Vec<_>>().join(", ")
    ))
    .bind(user_id)
    .fetch_all(pool)
    .await
    .map_err(db_err("list_rooms_for_user"))
}

/// Adds (or re-activates) a member. Returns the member row.
pub async fn upsert_member(
    pool: &PgPool,
    room_id: Uuid,
    user_id: Uuid,
    profile_id: Option<Uuid>,
    display_name: &str,
) -> Result<WatchPartyMemberRow> {
    sqlx::query_as::<_, WatchPartyMemberRow>(&format!(
        "INSERT INTO watch_party_members (room_id, user_id, profile_id, display_name)
         VALUES ($1, $2, $3, $4)
         ON CONFLICT (room_id, user_id) DO UPDATE
            SET profile_id = EXCLUDED.profile_id, display_name = EXCLUDED.display_name,
                left_at = NULL, last_seen_at = NOW()
         RETURNING {MEMBER_COLS}"
    ))
    .bind(room_id)
    .bind(user_id)
    .bind(profile_id)
    .bind(display_name)
    .fetch_one(pool)
    .await
    .map_err(db_err("upsert_member"))
}

pub async fn mark_member_left(pool: &PgPool, room_id: Uuid, user_id: Uuid) -> Result<()> {
    sqlx::query(
        "UPDATE watch_party_members SET left_at = NOW() WHERE room_id = $1 AND user_id = $2",
    )
    .bind(room_id)
    .bind(user_id)
    .execute(pool)
    .await
    .map_err(db_err("mark_member_left"))?;
    Ok(())
}

pub async fn touch_member(pool: &PgPool, room_id: Uuid, user_id: Uuid) -> Result<()> {
    sqlx::query(
        "UPDATE watch_party_members SET last_seen_at = NOW() WHERE room_id = $1 AND user_id = $2",
    )
    .bind(room_id)
    .bind(user_id)
    .execute(pool)
    .await
    .map_err(db_err("touch_member"))?;
    Ok(())
}

pub async fn list_members(
    pool: &PgPool,
    room_id: Uuid,
    active_only: bool,
) -> Result<Vec<WatchPartyMemberRow>> {
    sqlx::query_as::<_, WatchPartyMemberRow>(&format!(
        "SELECT {MEMBER_COLS} FROM watch_party_members
         WHERE room_id = $1 AND ($2 = FALSE OR left_at IS NULL)
         ORDER BY joined_at"
    ))
    .bind(room_id)
    .bind(active_only)
    .fetch_all(pool)
    .await
    .map_err(db_err("list_members"))
}

/// Transfers the host role (the previous host stays a member).
pub async fn set_host(pool: &PgPool, room_id: Uuid, new_host_user_id: Uuid) -> Result<()> {
    let mut tx = pool.begin().await.map_err(db_err("set_host"))?;
    let updated = sqlx::query(
        "UPDATE watch_party_members SET role = CASE WHEN user_id = $2 THEN 'host' ELSE 'member' END WHERE room_id = $1",
    )
    .bind(room_id)
    .bind(new_host_user_id)
    .execute(&mut *tx)
    .await
    .map_err(db_err("set_host"))?;
    if updated.rows_affected() == 0 {
        return Err(PrismError::NotFound(format!("watch party {room_id}")));
    }
    sqlx::query("UPDATE watch_party_rooms SET host_user_id = $2, updated_at = NOW() WHERE id = $1")
        .bind(room_id)
        .bind(new_host_user_id)
        .execute(&mut *tx)
        .await
        .map_err(db_err("set_host"))?;
    tx.commit().await.map_err(db_err("set_host"))
}

pub async fn set_control_mode(pool: &PgPool, room_id: Uuid, control_mode: &str) -> Result<()> {
    sqlx::query("UPDATE watch_party_rooms SET control_mode = $2, updated_at = NOW() WHERE id = $1")
        .bind(room_id)
        .bind(control_mode)
        .execute(pool)
        .await
        .map_err(db_err("set_control_mode"))?;
    Ok(())
}

/// Persists a snapshot of the authoritative playback state. Only applies when `state_version`
/// is newer than what is stored, so out-of-order writes from concurrent tasks never regress it.
pub async fn save_room_state(
    pool: &PgPool,
    room_id: Uuid,
    status: &str,
    position_ms: i64,
    playback_rate: f32,
    state_version: i64,
) -> Result<bool> {
    let res = sqlx::query(
        "UPDATE watch_party_rooms
         SET status = $2, position_ms = $3, playback_rate = $4, state_version = $5, updated_at = NOW()
         WHERE id = $1 AND state_version < $5 AND closed_at IS NULL",
    )
    .bind(room_id)
    .bind(status)
    .bind(position_ms)
    .bind(playback_rate)
    .bind(state_version)
    .execute(pool)
    .await
    .map_err(db_err("save_room_state"))?;
    Ok(res.rows_affected() == 1)
}

pub async fn close_room(pool: &PgPool, room_id: Uuid) -> Result<()> {
    sqlx::query(
        "UPDATE watch_party_rooms SET status = 'closed', closed_at = COALESCE(closed_at, NOW()), updated_at = NOW() WHERE id = $1",
    )
    .bind(room_id)
    .execute(pool)
    .await
    .map_err(db_err("close_room"))?;
    Ok(())
}

pub async fn append_event(
    pool: &PgPool,
    room_id: Uuid,
    user_id: Option<Uuid>,
    event_type: &str,
    position_ms: Option<i64>,
    payload: &serde_json::Value,
) -> Result<WatchPartyEventRow> {
    sqlx::query_as::<_, WatchPartyEventRow>(
        "INSERT INTO watch_party_events (id, room_id, user_id, event_type, position_ms, payload)
         VALUES ($1, $2, $3, $4, $5, $6)
         RETURNING id, room_id, user_id, event_type, position_ms, payload, created_at",
    )
    .bind(prism_core::new_id())
    .bind(room_id)
    .bind(user_id)
    .bind(event_type)
    .bind(position_ms)
    .bind(payload)
    .fetch_one(pool)
    .await
    .map_err(db_err("append_event"))
}

/// Most recent events of the given types (e.g. `["chat", "reaction"]`), oldest first.
pub async fn recent_events(
    pool: &PgPool,
    room_id: Uuid,
    event_types: &[&str],
    limit: i64,
) -> Result<Vec<WatchPartyEventRow>> {
    let types: Vec<String> = event_types.iter().map(|s| s.to_string()).collect();
    let mut rows = sqlx::query_as::<_, WatchPartyEventRow>(
        "SELECT id, room_id, user_id, event_type, position_ms, payload, created_at
         FROM watch_party_events WHERE room_id = $1 AND event_type = ANY($2)
         ORDER BY created_at DESC, id DESC LIMIT $3",
    )
    .bind(room_id)
    .bind(&types)
    .bind(limit)
    .fetch_all(pool)
    .await
    .map_err(db_err("recent_events"))?;
    rows.reverse();
    Ok(rows)
}
