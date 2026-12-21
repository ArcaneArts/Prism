use chrono::{DateTime, Duration, Utc};
use prism_core::{Platform, PrismError, Result};
use prism_crypto::{
    generate_opaque_token, generate_relay_linkage_key, hash_token, RelayLinkageMaterial,
};
use sqlx::{FromRow, PgConnection, PgPool, Postgres, Transaction};
use uuid::Uuid;

use super::db_err;
use super::profiles::ProfileScope;

#[derive(Debug, Clone, FromRow)]
pub struct SessionRow {
    pub id: Uuid,
    pub family_id: Uuid,
    pub user_id: Uuid,
    pub device_id: String,
    pub device_name: String,
    pub platform: String,
    pub relay_linkage_key_id: Option<Uuid>,
    pub expires_at: DateTime<Utc>,
    pub rotated_at: Option<DateTime<Utc>>,
    pub revoked_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, FromRow)]
pub struct RelayLinkageKeyRow {
    pub id: Uuid,
    pub user_id: Uuid,
    pub device_id: String,
    pub key_id: String,
    pub key_hash: Vec<u8>,
    pub revoked_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

pub struct CreatedSession {
    pub session: SessionRow,
    pub refresh_token: String,
    pub relay_linkage: RelayLinkageMaterial,
}

pub async fn create_session(
    pool: &PgPool,
    scope: ProfileScope,
    device_id: &str,
    device_name: &str,
    platform: Platform,
    ip_addr: Option<&str>,
    ttl_days: i64,
) -> Result<CreatedSession> {
    let user_id = scope.user_id;
    let session_id = prism_core::new_id();
    let family_id = prism_core::new_id();
    let refresh_token = generate_opaque_token();
    let refresh_hash = hash_token(&refresh_token);
    let expires_at = Utc::now() + Duration::days(ttl_days);

    let relay_linkage = generate_relay_linkage_key();
    let rlk_id = prism_core::new_id();

    let mut tx = pool
        .begin()
        .await
        .map_err(|e| PrismError::Database(format!("begin tx failed: {e}")))?;

    if let Some(profile_id) = scope.profile_id {
        sqlx::query("SELECT id FROM user_profiles WHERE id = $1 AND user_id = $2 FOR KEY SHARE")
            .bind(profile_id)
            .bind(user_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_err("bind sign-in profile"))?
            .ok_or_else(|| {
                PrismError::Unauthorized("sign-in profile no longer available".into())
            })?;
    }

    sqlx::query(
        r#"
        INSERT INTO relay_linkage_keys (id, user_id, device_id, key_id, key_hash)
        VALUES ($1, $2, $3, $4, $5)
        "#,
    )
    .bind(rlk_id)
    .bind(user_id)
    .bind(device_id)
    .bind(&relay_linkage.key_id)
    .bind(&relay_linkage.key_hash)
    .execute(&mut *tx)
    .await
    .map_err(|e| PrismError::Database(format!("insert relay_linkage_key failed: {e}")))?;

    let session = sqlx::query_as::<_, SessionRow>(
        r#"
        INSERT INTO sessions (id, family_id, user_id, refresh_token_hash, device_id, device_name, platform, relay_linkage_key_id, ip_addr, expires_at, active_profile_id)
        VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)
        RETURNING id, family_id, user_id, device_id, device_name, platform, relay_linkage_key_id, expires_at, rotated_at, revoked_at
        "#,
    )
    .bind(session_id)
    .bind(family_id)
    .bind(user_id)
    .bind(&refresh_hash)
    .bind(device_id)
    .bind(device_name)
    .bind(platform.as_str())
    .bind(rlk_id)
    .bind(ip_addr)
    .bind(expires_at)
    .bind(scope.profile_id)
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| PrismError::Database(format!("insert session failed: {e}")))?;

    tx.commit()
        .await
        .map_err(|e| PrismError::Database(format!("commit session failed: {e}")))?;

    Ok(CreatedSession {
        session,
        refresh_token,
        relay_linkage,
    })
}

pub(super) async fn begin_family_change(
    pool: &PgPool,
    family_id: Uuid,
) -> Result<Transaction<'static, Postgres>> {
    let mut transaction = pool.begin().await.map_err(db_err("begin session change"))?;
    sqlx::query(
        "SELECT id FROM sessions WHERE family_id = $1
         ORDER BY created_at, id LIMIT 1 FOR NO KEY UPDATE",
    )
    .bind(family_id)
    .execute(&mut *transaction)
    .await
    .map_err(db_err("lock original session"))?;
    Ok(transaction)
}

/// Rotates a refresh token. If an already-rotated token is presented (replay attack),
/// the entire session family is immediately revoked!
pub async fn rotate_refresh_token(
    pool: &PgPool,
    presented_refresh_token: &str,
    ttl_days: i64,
) -> Result<(SessionRow, String)> {
    let presented_hash = hash_token(presented_refresh_token);
    let family_id =
        sqlx::query_scalar("SELECT family_id FROM sessions WHERE refresh_token_hash = $1")
            .bind(&presented_hash)
            .fetch_optional(pool)
            .await
            .map_err(db_err("find refresh family"))?
            .ok_or_else(|| PrismError::Unauthorized("invalid refresh token".into()))?;
    let mut tx = begin_family_change(pool, family_id).await?;

    let existing = sqlx::query_as::<_, SessionRow>(
        r#"
        SELECT id, family_id, user_id, device_id, device_name, platform, relay_linkage_key_id, expires_at, rotated_at, revoked_at
        FROM sessions
        WHERE refresh_token_hash = $1 FOR UPDATE
        "#,
    )
    .bind(&presented_hash)
    .fetch_optional(&mut *tx)
    .await
    .map_err(|e| PrismError::Database(format!("lookup refresh token failed: {e}")))?
    .ok_or_else(|| PrismError::Unauthorized("invalid refresh token".into()))?;

    if existing.rotated_at.is_some() {
        // Replay detected: revoke the entire session family and its relay linkage key!
        revoke_locked_family(&mut tx, family_id).await?;
        tx.commit()
            .await
            .map_err(db_err("commit replay revocation"))?;
        return Err(PrismError::Unauthorized(
            "refresh token reuse detected; session family revoked".into(),
        ));
    }

    if existing.revoked_at.is_some() || existing.expires_at <= Utc::now() {
        return Err(PrismError::Unauthorized(
            "session expired or revoked".into(),
        ));
    }

    let new_session_id = prism_core::new_id();
    let new_refresh_token = generate_opaque_token();
    let new_hash = hash_token(&new_refresh_token);
    let new_expires = Utc::now() + Duration::days(ttl_days);

    sqlx::query("UPDATE sessions SET rotated_at = NOW(), last_seen_at = NOW() WHERE id = $1")
        .bind(existing.id)
        .execute(&mut *tx)
        .await
        .map_err(|e| PrismError::Database(format!("mark rotated failed: {e}")))?;

    let new_row = sqlx::query_as::<_, SessionRow>(
        r#"
        INSERT INTO sessions (id, family_id, user_id, refresh_token_hash, device_id, device_name, platform, relay_linkage_key_id, expires_at, active_profile_id)
        VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, (SELECT active_profile_id FROM sessions WHERE id = $10))
        RETURNING id, family_id, user_id, device_id, device_name, platform, relay_linkage_key_id, expires_at, rotated_at, revoked_at
        "#,
    )
    .bind(new_session_id)
    .bind(existing.family_id)
    .bind(existing.user_id)
    .bind(&new_hash)
    .bind(&existing.device_id)
    .bind(&existing.device_name)
    .bind(&existing.platform)
    .bind(existing.relay_linkage_key_id)
    .bind(new_expires)
    .bind(existing.id)
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| PrismError::Database(format!("insert rotated session failed: {e}")))?;

    tx.commit()
        .await
        .map_err(|e| PrismError::Database(format!("commit rotate tx failed: {e}")))?;

    Ok((new_row, new_refresh_token))
}

pub async fn revoke_session_family(pool: &PgPool, family_id: Uuid) -> Result<()> {
    let mut transaction = begin_family_change(pool, family_id).await?;
    revoke_locked_family(&mut transaction, family_id).await?;
    transaction
        .commit()
        .await
        .map_err(db_err("commit session revocation"))
}

async fn revoke_locked_family(connection: &mut PgConnection, family_id: Uuid) -> Result<()> {
    sqlx::query(
        "WITH revoked AS (
             UPDATE sessions SET revoked_at = COALESCE(revoked_at, NOW()) WHERE family_id = $1
             RETURNING relay_linkage_key_id
         )
         UPDATE relay_linkage_keys SET revoked_at = NOW()
         WHERE revoked_at IS NULL AND id IN (SELECT relay_linkage_key_id FROM revoked)",
    )
    .bind(family_id)
    .execute(connection)
    .await
    .map_err(db_err("revoke session family and relay key"))?;
    Ok(())
}

pub async fn revoke_session_by_id(pool: &PgPool, session_id: Uuid) -> Result<()> {
    let family_id: Option<Uuid> =
        sqlx::query_scalar("SELECT family_id FROM sessions WHERE id = $1")
            .bind(session_id)
            .fetch_optional(pool)
            .await
            .map_err(|e| PrismError::Database(format!("lookup session family failed: {e}")))?;
    if let Some(fid) = family_id {
        revoke_session_family(pool, fid).await?;
    }
    Ok(())
}

pub async fn is_session_active(pool: &PgPool, session_id: Uuid) -> Result<bool> {
    let active: Option<bool> = sqlx::query_scalar(
        "SELECT (revoked_at IS NULL AND expires_at > NOW()) FROM sessions WHERE id = $1",
    )
    .bind(session_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| PrismError::Database(format!("is_session_active failed: {e}")))?;
    Ok(active.unwrap_or(false))
}

pub async fn lock_active_profile(
    pool: &PgPool,
    session_id: Uuid,
    scope: ProfileScope,
) -> Result<Transaction<'static, Postgres>> {
    let mut transaction = pool.begin().await.map_err(db_err("begin profile check"))?;
    let active: Option<Uuid> = sqlx::query_scalar(
        "SELECT active_profile_id FROM (
             SELECT s.active_profile_id, s.expires_at FROM sessions s JOIN users u ON u.id = s.user_id
             WHERE s.id = $1 AND s.user_id = $2 AND s.revoked_at IS NULL AND NOT u.is_disabled
             FOR SHARE OF u, s
         ) locked WHERE expires_at > clock_timestamp()",
    )
    .bind(session_id)
    .bind(scope.user_id)
    .fetch_optional(&mut *transaction)
    .await
    .map_err(db_err("lock active profile"))?
    .ok_or_else(|| PrismError::Unauthorized("session has expired or been revoked".into()))?;
    if active != scope.profile_id {
        return Err(PrismError::Forbidden("playback profile changed".into()));
    }
    Ok(transaction)
}

pub async fn list_active_relay_keys(pool: &PgPool) -> Result<Vec<RelayLinkageKeyRow>> {
    sqlx::query_as::<_, RelayLinkageKeyRow>(
        r#"
        SELECT id, user_id, device_id, key_id, key_hash, revoked_at, created_at
        FROM relay_linkage_keys
        WHERE revoked_at IS NULL
        ORDER BY created_at DESC
        "#,
    )
    .fetch_all(pool)
    .await
    .map_err(|e| PrismError::Database(format!("list_active_relay_keys failed: {e}")))
}

/// Whether a session can still be used, marking its device as seen (at most once a minute, so
/// the write stays off the hot path).
pub async fn check_and_touch_session(pool: &PgPool, session_id: Uuid) -> Result<bool> {
    let active: Option<bool> = sqlx::query_scalar(
        "WITH touched AS (
             UPDATE sessions SET last_seen_at = NOW()
             WHERE id = $1 AND revoked_at IS NULL AND expires_at > NOW()
               AND last_seen_at < NOW() - INTERVAL '1 minute')
         SELECT (revoked_at IS NULL AND expires_at > NOW()) FROM sessions WHERE id = $1",
    )
    .bind(session_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| PrismError::Database(format!("check session failed: {e}")))?;
    Ok(active.unwrap_or(false))
}

/// The session family a session belongs to.
pub async fn family_of(pool: &PgPool, session_id: Uuid) -> Result<Option<Uuid>> {
    sqlx::query_scalar("SELECT family_id FROM sessions WHERE id = $1")
        .bind(session_id)
        .fetch_optional(pool)
        .await
        .map_err(|e| PrismError::Database(format!("session family failed: {e}")))
}

/// One signed-in device: the newest live row of a session family.
#[derive(Debug, Clone, FromRow)]
pub struct DeviceSessionRow {
    pub family_id: Uuid,
    pub device_id: String,
    pub device_name: String,
    pub platform: String,
    pub ip_addr: Option<String>,
    pub signed_in_at: DateTime<Utc>,
    pub last_seen_at: DateTime<Utc>,
    pub profile_name: Option<String>,
}

/// A user's signed-in devices, most recently seen first.
pub async fn list_devices(pool: &PgPool, user_id: Uuid) -> Result<Vec<DeviceSessionRow>> {
    sqlx::query_as::<_, DeviceSessionRow>(
        "SELECT s.family_id, s.device_id, s.device_name, s.platform,
                (SELECT f.ip_addr FROM sessions f WHERE f.family_id = s.family_id AND f.ip_addr IS NOT NULL
                 ORDER BY f.created_at DESC LIMIT 1) AS ip_addr,
                (SELECT MIN(f.created_at) FROM sessions f WHERE f.family_id = s.family_id) AS signed_in_at,
                s.last_seen_at, p.name AS profile_name
         FROM sessions s LEFT JOIN user_profiles p ON p.id = s.active_profile_id
         WHERE s.user_id = $1 AND s.revoked_at IS NULL AND s.rotated_at IS NULL AND s.expires_at > NOW()
         ORDER BY s.last_seen_at DESC",
    )
    .bind(user_id)
    .fetch_all(pool)
    .await
    .map_err(|e| PrismError::Database(format!("list devices failed: {e}")))
}

/// Signs `user_id` out of one device. Returns false when the family isn't theirs.
pub async fn revoke_user_family(pool: &PgPool, user_id: Uuid, family_id: Uuid) -> Result<bool> {
    let theirs: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM sessions WHERE family_id = $1 AND user_id = $2)",
    )
    .bind(family_id)
    .bind(user_id)
    .fetch_one(pool)
    .await
    .map_err(|e| PrismError::Database(format!("session owner failed: {e}")))?;
    if theirs {
        revoke_session_family(pool, family_id).await?;
    }
    Ok(theirs)
}

/// Signs `user_id` out everywhere, except the `keep` family when given.
pub async fn revoke_user_sessions(pool: &PgPool, user_id: Uuid, keep: Option<Uuid>) -> Result<()> {
    let families: Vec<Uuid> = sqlx::query_scalar(
        "SELECT DISTINCT family_id FROM sessions
         WHERE user_id = $1 AND revoked_at IS NULL AND ($2::uuid IS NULL OR family_id <> $2)",
    )
    .bind(user_id)
    .bind(keep)
    .fetch_all(pool)
    .await
    .map_err(|e| PrismError::Database(format!("list user sessions failed: {e}")))?;
    for f in families {
        revoke_session_family(pool, f).await?;
    }
    Ok(())
}

/// When each user's devices last talked to the server.
pub async fn last_seen_by_user(pool: &PgPool) -> Result<Vec<(Uuid, DateTime<Utc>)>> {
    sqlx::query_as("SELECT user_id, MAX(last_seen_at) FROM sessions GROUP BY user_id")
        .fetch_all(pool)
        .await
        .map_err(|e| PrismError::Database(format!("last seen failed: {e}")))
}
