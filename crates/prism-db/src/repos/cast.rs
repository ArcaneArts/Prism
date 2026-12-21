//! Cast links: short-lived, single-file signed URLs for Chromecast and AirPlay receivers, which
//! can't send a bearer header. A link made for Prism's own Cast receiver (`direct`) may also hand
//! that receiver the file's S3 URL and key, so it decrypts on the device.

use chrono::{DateTime, Utc};
use prism_core::{PrismError, Result};
use sqlx::{FromRow, PgPool};
use uuid::Uuid;

use super::db_err;
use super::playback::PlaybackGrant;

#[derive(Debug, Clone, FromRow)]
pub struct CastLinkRow {
    pub id: Uuid,
    pub user_id: Uuid,
    pub session_id: Uuid,
    pub profile_id: Option<Uuid>,
    pub item_id: Uuid,
    pub media_file_id: Uuid,
    pub receiver: String,
    pub direct: bool,
    pub expires_at: DateTime<Utc>,
    pub revoked_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

pub async fn insert_cast_link(
    mut grant: PlaybackGrant,
    id: Uuid,
    token_hash: &[u8],
    receiver: &str,
    direct: bool,
    expires_at: DateTime<Utc>,
) -> Result<DateTime<Utc>> {
    let expiry = sqlx::query_scalar(
        "INSERT INTO cast_links (id, token_hash, user_id, session_id, profile_id, item_id, media_file_id, receiver, direct, expires_at)
         SELECT $1, $2, $3, $4, $5, $6, $7, $8, $9, $10 WHERE $10 > clock_timestamp() RETURNING expires_at",
    )
    .bind(id)
    .bind(token_hash)
    .bind(grant.scope.user_id)
    .bind(grant.session_id)
    .bind(grant.scope.profile_id)
    .bind(grant.item_id)
    .bind(grant.media_file_id)
    .bind(receiver)
    .bind(direct)
    .bind(expires_at.min(grant.expires_at))
    .fetch_optional(&mut *grant.transaction)
    .await
    .map_err(db_err("insert_cast_link"))?
    .ok_or_else(|| PrismError::Unauthorized("cast session expired".into()))?;
    grant
        .transaction
        .commit()
        .await
        .map_err(db_err("commit cast link"))?;
    Ok(expiry)
}

pub async fn lock_direct_cast(
    grant: &mut PlaybackGrant,
    id: Uuid,
    signed_expiry: DateTime<Utc>,
) -> Result<()> {
    let expiry: DateTime<Utc> = sqlx::query_scalar(
        "SELECT expires_at FROM cast_links WHERE id = $1 AND session_id = $2 AND user_id = $3
           AND profile_id IS NOT DISTINCT FROM $4 AND item_id = $5 AND media_file_id = $6
           AND direct AND revoked_at IS NULL FOR SHARE",
    )
    .bind(id)
    .bind(grant.session_id)
    .bind(grant.scope.user_id)
    .bind(grant.scope.profile_id)
    .bind(grant.item_id)
    .bind(grant.media_file_id)
    .fetch_optional(&mut *grant.transaction)
    .await
    .map_err(db_err("lock direct cast"))?
    .ok_or_else(|| PrismError::Unauthorized("cast link is no longer active".into()))?;
    if signed_expiry > expiry.min(grant.expires_at) || signed_expiry <= Utc::now() {
        return Err(PrismError::Unauthorized(
            "cast link expired or changed".into(),
        ));
    }
    Ok(())
}

pub async fn revoke_cast_link(pool: &PgPool, session_id: Uuid, id: Uuid) -> Result<bool> {
    let done = sqlx::query(
        "UPDATE cast_links cl SET revoked_at = COALESCE(cl.revoked_at, NOW())
         FROM sessions s WHERE cl.id = $1 AND s.id = $2 AND cl.user_id = s.user_id
           AND cl.profile_id IS NOT DISTINCT FROM s.active_profile_id
           AND s.revoked_at IS NULL AND s.expires_at > NOW()",
    )
    .bind(id)
    .bind(session_id)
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
                cl.receiver, cl.direct, LEAST(cl.expires_at, s.expires_at) AS expires_at,
                cl.revoked_at, cl.created_at
         FROM cast_links cl
         JOIN attached_media_files mf ON mf.id = cl.media_file_id AND mf.item_id = cl.item_id
         JOIN users u ON u.id = cl.user_id
         JOIN sessions s ON s.id = cl.session_id AND s.user_id = cl.user_id
         WHERE cl.token_hash = $1
           AND cl.revoked_at IS NULL
           AND cl.expires_at > NOW()
           AND NOT u.is_disabled
           AND s.revoked_at IS NULL AND s.expires_at > NOW()
           AND s.active_profile_id IS NOT DISTINCT FROM cl.profile_id",
    )
    .bind(token_hash)
    .fetch_optional(pool)
    .await
    .map_err(db_err("lookup_active_cast_link"))
}
