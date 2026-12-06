//! Device-code sign-in (`device_codes` table): keyboard-less TVs start a short-lived code, poll
//! by secret `device_code` (stored hashed), and a signed-in user approves or denies by `user_code`.

use chrono::{DateTime, Utc};
use prism_core::Result;
use sqlx::{FromRow, PgPool};
use uuid::Uuid;

use super::db_err;

#[derive(Debug, Clone, FromRow)]
pub struct DeviceCodeRow {
    pub id: Uuid,
    pub user_code: String,
    pub device_id: String,
    pub device_name: String,
    pub platform: String,
    pub client_ip: Option<String>,
    pub created_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
    pub approved_by: Option<Uuid>,
    pub approved_profile_id: Option<Uuid>,
    pub approved_at: Option<DateTime<Utc>>,
    pub denied_at: Option<DateTime<Utc>>,
    pub consumed_at: Option<DateTime<Utc>>,
    pub last_polled_at: Option<DateTime<Utc>>,
}

const COLS: &str = "id, user_code, device_id, device_name, platform, client_ip, created_at, expires_at, \
                    approved_by, approved_profile_id, approved_at, denied_at, consumed_at, last_polled_at";

pub async fn count_recent_starts_by_ip(
    pool: &PgPool,
    client_ip: &str,
    window_secs: i32,
) -> Result<i64> {
    sqlx::query_scalar::<_, i64>(
        "SELECT COUNT(*) FROM device_codes
         WHERE client_ip = $1 AND created_at > NOW() - make_interval(secs => $2)",
    )
    .bind(client_ip)
    .bind(window_secs)
    .fetch_one(pool)
    .await
    .map_err(db_err("count_recent_device_code_starts"))
}

#[allow(clippy::too_many_arguments)]
pub async fn insert_device_code(
    pool: &PgPool,
    id: Uuid,
    device_code_hash: &[u8],
    user_code: &str,
    device_id: &str,
    device_name: &str,
    platform: &str,
    client_ip: Option<&str>,
    expires_at: DateTime<Utc>,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO device_codes (id, device_code_hash, user_code, device_id, device_name, platform, client_ip, expires_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
    )
    .bind(id)
    .bind(device_code_hash)
    .bind(user_code)
    .bind(device_id)
    .bind(device_name)
    .bind(platform)
    .bind(client_ip)
    .bind(expires_at)
    .execute(pool)
    .await
    .map_err(db_err("insert_device_code"))?;
    Ok(())
}

pub async fn get_by_device_code_hash(
    pool: &PgPool,
    device_code_hash: &[u8],
) -> Result<Option<DeviceCodeRow>> {
    sqlx::query_as::<_, DeviceCodeRow>(&format!(
        "SELECT {COLS} FROM device_codes WHERE device_code_hash = $1"
    ))
    .bind(device_code_hash)
    .fetch_optional(pool)
    .await
    .map_err(db_err("get_device_code_by_hash"))
}

pub async fn touch_polled_at(pool: &PgPool, id: Uuid) -> Result<()> {
    sqlx::query("UPDATE device_codes SET last_polled_at = NOW() WHERE id = $1")
        .bind(id)
        .execute(pool)
        .await
        .map_err(db_err("touch_device_code_poll"))?;
    Ok(())
}

pub async fn mark_consumed(pool: &PgPool, id: Uuid) -> Result<bool> {
    let done = sqlx::query(
        "UPDATE device_codes SET consumed_at = NOW(), last_polled_at = NOW()
         WHERE id = $1 AND consumed_at IS NULL AND expires_at > NOW()",
    )
    .bind(id)
    .execute(pool)
    .await
    .map_err(db_err("mark_device_code_consumed"))?;
    Ok(done.rows_affected() > 0)
}

pub async fn lookup_pending_by_user_code(
    pool: &PgPool,
    user_code: &str,
) -> Result<Option<DeviceCodeRow>> {
    sqlx::query_as::<_, DeviceCodeRow>(&format!(
        "SELECT {COLS} FROM device_codes
         WHERE user_code = $1
           AND expires_at > NOW()
           AND approved_at IS NULL
           AND denied_at IS NULL
           AND consumed_at IS NULL"
    ))
    .bind(user_code)
    .fetch_optional(pool)
    .await
    .map_err(db_err("lookup_pending_device_code"))
}

pub async fn approve_by_user_code(
    pool: &PgPool,
    user_code: &str,
    approved_by: Uuid,
    profile_id: Option<Uuid>,
) -> Result<bool> {
    let done = sqlx::query(
        "UPDATE device_codes
         SET approved_by = $2, approved_profile_id = $3, approved_at = NOW()
         WHERE user_code = $1
           AND expires_at > NOW()
           AND approved_at IS NULL
           AND denied_at IS NULL
           AND consumed_at IS NULL",
    )
    .bind(user_code)
    .bind(approved_by)
    .bind(profile_id)
    .execute(pool)
    .await
    .map_err(db_err("approve_device_code"))?;
    Ok(done.rows_affected() > 0)
}

pub async fn deny_by_user_code(pool: &PgPool, user_code: &str) -> Result<bool> {
    let done = sqlx::query(
        "UPDATE device_codes
         SET denied_at = NOW()
         WHERE user_code = $1
           AND expires_at > NOW()
           AND approved_at IS NULL
           AND denied_at IS NULL
           AND consumed_at IS NULL",
    )
    .bind(user_code)
    .execute(pool)
    .await
    .map_err(db_err("deny_device_code"))?;
    Ok(done.rows_affected() > 0)
}
