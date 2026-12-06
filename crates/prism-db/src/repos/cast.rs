//! Cast links: short-lived, single-file signed URLs for Chromecast and AirPlay receivers, which
//! can't send a bearer header. A link made for Prism's own Cast receiver (`direct`) may also hand
//! that receiver the file's S3 URL and key, so it decrypts on the device.

use chrono::{DateTime, Utc};
use prism_core::Result;
use sqlx::{FromRow, PgPool};
use uuid::Uuid;

use super::db_err;

#[derive(Debug, Clone, FromRow)]
pub struct CastLinkRow {
    pub id: Uuid,
    pub user_id: Uuid,
    pub session_id: Option<Uuid>,
    pub profile_id: Option<Uuid>,
    pub item_id: Uuid,
    pub media_file_id: Uuid,
    pub receiver: String,
    pub direct: bool,
    pub expires_at: DateTime<Utc>,
    pub revoked_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

#[allow(clippy::too_many_arguments)]
pub async fn insert_cast_link(
    pool: &PgPool,
    id: Uuid,
    token_hash: &[u8],
    user_id: Uuid,
    session_id: Option<Uuid>,
    profile_id: Option<Uuid>,
    item_id: Uuid,
    media_file_id: Uuid,
    receiver: &str,
    direct: bool,
    expires_at: DateTime<Utc>,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO cast_links (id, token_hash, user_id, session_id, profile_id, item_id, media_file_id, receiver, direct, expires_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
    )
    .bind(id)
    .bind(token_hash)
    .bind(user_id)
    .bind(session_id)
    .bind(profile_id)
    .bind(item_id)
    .bind(media_file_id)
    .bind(receiver)
    .bind(direct)
    .bind(expires_at)
    .execute(pool)
    .await
    .map_err(db_err("insert_cast_link"))?;
    Ok(())
}

/// Marks a cast link revoked. Returns `true` if the link belonged to `user_id`.
pub async fn revoke_cast_link(pool: &PgPool, user_id: Uuid, id: Uuid) -> Result<bool> {
    let done = sqlx::query(
        "UPDATE cast_links SET revoked_at = COALESCE(revoked_at, NOW())
         WHERE id = $1 AND user_id = $2",
    )
    .bind(id)
    .bind(user_id)
    .execute(pool)
    .await
    .map_err(db_err("revoke_cast_link"))?;
    Ok(done.rows_affected() > 0)
}

/// Resolves an unrevoked, unexpired cast link whose owning user is enabled and whose originating
/// auth session has not been signed out or expired.
pub async fn lookup_active_cast_link(
    pool: &PgPool,
    token_hash: &[u8],
) -> Result<Option<CastLinkRow>> {
    sqlx::query_as::<_, CastLinkRow>(
        "SELECT cl.id, cl.user_id, cl.session_id, cl.profile_id, cl.item_id, cl.media_file_id,
                cl.receiver, cl.direct, cl.expires_at, cl.revoked_at, cl.created_at
         FROM cast_links cl
         JOIN users u ON u.id = cl.user_id
         LEFT JOIN sessions s ON s.id = cl.session_id
         WHERE cl.token_hash = $1
           AND cl.revoked_at IS NULL
           AND cl.expires_at > NOW()
           AND NOT u.is_disabled
           AND (cl.session_id IS NULL OR (s.id IS NOT NULL AND s.revoked_at IS NULL AND s.expires_at > NOW()))",
    )
    .bind(token_hash)
    .fetch_optional(pool)
    .await
    .map_err(db_err("lookup_active_cast_link"))
}
