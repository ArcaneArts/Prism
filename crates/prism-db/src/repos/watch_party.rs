//! Watch Together persistence. The live, authoritative room clock lives in the worker's in-memory
//! engine; these tables persist rooms, membership/presence, snapshots of the playback state (so a
//! worker restart resumes paused at the last known position) and the event / chat log.

use chrono::{DateTime, Utc};
use prism_core::{PrismError, Result};
use sqlx::{FromRow, PgConnection, PgPool};
use uuid::Uuid;

use super::db_err;
use super::profiles::{ContentRestrictions, ProfileScope};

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

#[derive(FromRow)]
struct RoomAccess {
    room_id: Uuid,
    content_rating_limit: Option<String>,
    max_content_rating: Option<String>,
    allow_unrated: Option<bool>,
    effective_rating: Option<String>,
}

pub async fn visible_room_ids(
    pool: &PgPool,
    session_id: Uuid,
    scope: ProfileScope,
    room_id: Option<Uuid>,
) -> Result<Vec<Uuid>> {
    let rows = sqlx::query_as::<_, RoomAccess>(
        "SELECT member.room_id, account.content_rating_limit, profile.max_content_rating,
                profile.allow_unrated, rating.effective_rating
         FROM sessions viewer
         JOIN users account ON account.id = viewer.user_id AND NOT account.is_disabled
         LEFT JOIN user_profiles profile ON profile.id = viewer.active_profile_id AND profile.user_id = account.id
         JOIN watch_party_members member ON member.user_id = account.id AND member.left_at IS NULL
         JOIN watch_party_rooms room ON room.id = member.room_id AND room.closed_at IS NULL
         JOIN media_items item ON item.id = room.item_id
         JOIN media_item_effective_ratings rating ON rating.item_id = item.id
         WHERE viewer.id = $1 AND account.id = $2 AND viewer.revoked_at IS NULL AND viewer.expires_at > NOW()
           AND viewer.active_profile_id IS NOT DISTINCT FROM $3
           AND profile.id IS NOT DISTINCT FROM $3 AND member.profile_id IS NOT DISTINCT FROM $3
           AND ($4::uuid IS NULL OR member.room_id = $4)
           AND (account.is_admin OR account.is_owner OR EXISTS (
                SELECT 1 FROM user_library_permissions permission
                WHERE permission.user_id = account.id AND permission.library_id = item.library_id))
         ORDER BY room.created_at DESC",
    )
    .bind(session_id)
    .bind(scope.user_id)
    .bind(scope.profile_id)
    .bind(room_id)
    .fetch_all(pool)
    .await
    .map_err(db_err("check watch party access"))?;
    Ok(rows
        .into_iter()
        .filter_map(|row| {
            let mut limits = ContentRestrictions::account(row.content_rating_limit, None);
            if let Some(profile_id) = scope.profile_id {
                limits.apply_profile(profile_id, row.max_content_rating, row.allow_unrated?, None);
            }
            limits
                .allows(row.effective_rating.as_deref())
                .then_some(row.room_id)
        })
        .collect())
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
                joined_at = CASE WHEN watch_party_members.left_at IS NULL THEN watch_party_members.joined_at ELSE NOW() END,
                left_at = NULL, last_seen_at = NOW()
         WHERE watch_party_members.left_at IS NOT NULL OR watch_party_members.profile_id IS NOT DISTINCT FROM EXCLUDED.profile_id
         RETURNING {MEMBER_COLS}"
    ))
    .bind(room_id)
    .bind(user_id)
    .bind(profile_id)
    .bind(display_name)
    .fetch_optional(pool)
    .await
    .map_err(db_err("upsert_member"))?
    .ok_or_else(|| PrismError::Conflict("leave this watch party on the other profile first".into()))
}

pub enum Departure {
    Member,
    TransferTo(Uuid),
    LastMember,
}

pub async fn leave_room(
    pool: &PgPool,
    room_id: Uuid,
    scope: ProfileScope,
    departure: Departure,
) -> Result<()> {
    let mut tx = pool.begin().await.map_err(db_err("leave_room"))?;
    let result = sqlx::query(
        "UPDATE watch_party_members SET left_at = NOW() WHERE room_id = $1 AND user_id = $2
         AND profile_id IS NOT DISTINCT FROM $3 AND left_at IS NULL",
    )
    .bind(room_id)
    .bind(scope.user_id)
    .bind(scope.profile_id)
    .execute(&mut *tx)
    .await
    .map_err(db_err("leave_room"))?;
    if result.rows_affected() == 0 {
        return Err(PrismError::Forbidden(
            "watch party membership changed".into(),
        ));
    }
    match departure {
        Departure::Member => {}
        Departure::TransferTo(successor) => transfer_host(&mut tx, room_id, successor).await?,
        Departure::LastMember => close_room(&mut *tx, room_id).await?,
    }
    tx.commit().await.map_err(db_err("leave_room"))
}

pub(super) async fn leave_profile_rooms(
    connection: &mut PgConnection,
    profile_id: Uuid,
) -> Result<Vec<Uuid>> {
    let rooms: Vec<Uuid> = sqlx::query_scalar(
        "UPDATE watch_party_members member SET left_at = NOW() FROM watch_party_rooms room
         WHERE member.profile_id = $1 AND member.left_at IS NULL
           AND room.id = member.room_id AND room.closed_at IS NULL RETURNING member.room_id",
    )
    .bind(profile_id)
    .fetch_all(&mut *connection)
    .await
    .map_err(db_err("leave deleted profile's watch parties"))?;
    let hosts: Vec<(Uuid, Option<Uuid>)> = sqlx::query_as(
        "SELECT room.id, (SELECT user_id FROM watch_party_members
             WHERE room_id = room.id AND left_at IS NULL ORDER BY joined_at, user_id LIMIT 1)
         FROM watch_party_rooms room JOIN watch_party_members host
           ON host.room_id = room.id AND host.user_id = room.host_user_id
         WHERE room.id = ANY($1) AND host.profile_id = $2 ORDER BY room.id FOR UPDATE OF room",
    )
    .bind(&rooms)
    .bind(profile_id)
    .fetch_all(&mut *connection)
    .await
    .map_err(db_err("find watch party successors"))?;
    for (room_id, successor) in hosts {
        match successor {
            Some(user_id) => transfer_host(connection, room_id, user_id).await?,
            None => close_room(&mut *connection, room_id).await?,
        }
    }
    Ok(rooms)
}

pub async fn touch_member(pool: &PgPool, room_id: Uuid, scope: ProfileScope) -> Result<()> {
    sqlx::query(
        "UPDATE watch_party_members SET last_seen_at = NOW() WHERE room_id = $1 AND user_id = $2
         AND profile_id IS NOT DISTINCT FROM $3 AND left_at IS NULL",
    )
    .bind(room_id)
    .bind(scope.user_id)
    .bind(scope.profile_id)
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
         ORDER BY joined_at, user_id"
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
    transfer_host(&mut tx, room_id, new_host_user_id).await?;
    tx.commit().await.map_err(db_err("set_host"))
}

async fn transfer_host(
    connection: &mut PgConnection,
    room_id: Uuid,
    new_host_user_id: Uuid,
) -> Result<()> {
    let updated = sqlx::query(
        "UPDATE watch_party_rooms room SET host_user_id = member.user_id,
         host_profile_id = member.profile_id, updated_at = NOW() FROM watch_party_members member
         WHERE room.id = $1 AND member.room_id = room.id AND member.user_id = $2
           AND member.left_at IS NULL AND room.closed_at IS NULL",
    )
    .bind(room_id)
    .bind(new_host_user_id)
    .execute(&mut *connection)
    .await
    .map_err(db_err("set_host"))?;
    if updated.rows_affected() == 0 {
        return Err(PrismError::NotFound(format!("watch party {room_id}")));
    }
    sqlx::query("UPDATE watch_party_members SET role = CASE WHEN user_id = $2 THEN 'host' ELSE 'member' END WHERE room_id = $1")
        .bind(room_id)
        .bind(new_host_user_id)
        .execute(connection)
        .await
        .map_err(db_err("set_host"))?;
    Ok(())
}

pub async fn set_control_mode(pool: &PgPool, room_id: Uuid, control_mode: &str) -> Result<()> {
    let updated = sqlx::query("UPDATE watch_party_rooms SET control_mode = $2, updated_at = NOW() WHERE id = $1 AND closed_at IS NULL")
        .bind(room_id)
        .bind(control_mode)
        .execute(pool)
        .await
        .map_err(db_err("set_control_mode"))?;
    if updated.rows_affected() == 0 {
        return Err(PrismError::NotFound(format!("watch party {room_id}")));
    }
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

pub async fn close_room(connection: impl sqlx::PgExecutor<'_>, room_id: Uuid) -> Result<()> {
    let updated = sqlx::query(
        "UPDATE watch_party_rooms SET status = 'closed', closed_at = COALESCE(closed_at, NOW()), updated_at = NOW() WHERE id = $1",
    )
    .bind(room_id)
    .execute(connection)
    .await
    .map_err(db_err("close_room"))?;
    if updated.rows_affected() == 0 {
        return Err(PrismError::NotFound(format!("watch party {room_id}")));
    }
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
