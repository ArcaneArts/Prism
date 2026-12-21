use chrono::{DateTime, Utc};
use prism_core::{PrismError, Result};
use sqlx::{FromRow, PgPool, Postgres, Transaction};
use uuid::Uuid;

use super::catalog::MediaFileJoinedRow;
use super::db_err;
use super::profiles::{self, ContentRestrictions, ProfileScope};

pub enum PlaybackPurpose<'a> {
    Stream,
    Offline { device_id: &'a str },
}

#[must_use = "keep the grant until playback is published"]
pub struct PlaybackGrant {
    pub(super) transaction: Transaction<'static, Postgres>,
    pub(super) scope: ProfileScope,
    pub(super) session_id: Uuid,
    pub(super) expires_at: DateTime<Utc>,
    pub(super) item_id: Uuid,
    pub(super) media_file_id: Uuid,
    pub max_bitrate_bps: Option<i64>,
    pub file_bitrate_bps: Option<i64>,
}

#[derive(FromRow)]
struct Viewer {
    active_profile_id: Option<Uuid>,
    expires_at: DateTime<Utc>,
    all_libraries: bool,
    content_rating_limit: Option<String>,
    max_bitrate_bps: Option<i64>,
}

pub async fn lock_playback(
    pool: &PgPool,
    session_id: Uuid,
    scope: ProfileScope,
    library_id: Uuid,
    file: &MediaFileJoinedRow,
    purpose: PlaybackPurpose<'_>,
) -> Result<PlaybackGrant> {
    let mut transaction = pool.begin().await.map_err(db_err("begin playback check"))?;
    let viewer = sqlx::query_as::<_, Viewer>(
        "SELECT s.active_profile_id, s.expires_at, u.is_admin OR u.is_owner AS all_libraries,
                u.content_rating_limit, u.max_bitrate_bps
         FROM sessions s JOIN users u ON u.id = s.user_id
         WHERE s.id = $1 AND s.user_id = $2 AND s.revoked_at IS NULL AND NOT u.is_disabled
         FOR SHARE OF u, s",
    )
    .bind(session_id)
    .bind(scope.user_id)
    .fetch_optional(&mut *transaction)
    .await
    .map_err(db_err("lock playback viewer"))?
    .ok_or_else(|| PrismError::Unauthorized("session has expired or been revoked".into()))?;
    if viewer.active_profile_id != scope.profile_id {
        return Err(PrismError::Forbidden("playback profile changed".into()));
    }
    let mut limits =
        ContentRestrictions::account(viewer.content_rating_limit, viewer.max_bitrate_bps);
    if let Some(profile_id) = scope.profile_id {
        let (rating, unrated, bitrate) = sqlx::query_as(
            "SELECT max_content_rating, allow_unrated, max_bitrate_bps FROM user_profiles
             WHERE id = $1 AND user_id = $2 FOR SHARE",
        )
        .bind(profile_id)
        .bind(scope.user_id)
        .fetch_optional(&mut *transaction)
        .await
        .map_err(db_err("lock playback profile"))?
        .ok_or_else(|| PrismError::Unauthorized("playback profile unavailable".into()))?;
        limits.apply_profile(profile_id, rating, unrated, bitrate);
    }
    if !viewer.all_libraries {
        let can_download: bool = sqlx::query_scalar("SELECT can_download FROM user_library_permissions WHERE user_id = $1 AND library_id = $2 FOR SHARE")
            .bind(scope.user_id)
            .bind(library_id)
            .fetch_optional(&mut *transaction)
            .await
            .map_err(db_err("lock library access"))?
            .ok_or_else(|| PrismError::Forbidden("no access to library".into()))?;
        if !can_download && matches!(purpose, PlaybackPurpose::Offline { .. }) {
            return Err(PrismError::Forbidden(
                "no download access to library".into(),
            ));
        }
    }
    if let PlaybackPurpose::Offline { device_id } = purpose {
        sqlx::query(
            "SELECT 1 FROM offline_devices WHERE user_id = $1 AND device_id = $2
             AND profile_id IS NOT DISTINCT FROM $3 FOR SHARE",
        )
        .bind(scope.user_id)
        .bind(device_id)
        .bind(scope.profile_id)
        .fetch_optional(&mut *transaction)
        .await
        .map_err(db_err("lock offline device"))?
        .ok_or_else(|| PrismError::NotFound("no such offline device".into()))?;
    }
    let file_bitrate_bps = sqlx::query_scalar(
        "SELECT bitrate_bps FROM attached_media_files
         WHERE id = $1 AND item_id = $2 AND library_id = $3 AND source_object_id = $4
           AND source_id = $5 AND storage_key = $6 AND role = $7 AND is_encrypted_s3 = $8 FOR SHARE",
    )
    .bind(file.id)
    .bind(file.item_id)
    .bind(library_id)
    .bind(file.source_object_id)
    .bind(file.source_id)
    .bind(&file.storage_key)
    .bind(&file.role)
    .bind(file.is_encrypted_s3)
    .fetch_optional(&mut *transaction)
    .await
    .map_err(db_err("lock playback file"))?
    .ok_or_else(|| PrismError::NotFound("playback file unavailable".into()))?;
    if !profiles::item_allowed(&mut *transaction, file.item_id, &limits).await? {
        return Err(PrismError::NotFound("media item not found".into()));
    }
    if viewer.expires_at <= Utc::now() {
        return Err(PrismError::Unauthorized("session has expired".into()));
    }
    Ok(PlaybackGrant {
        transaction,
        scope,
        session_id,
        expires_at: viewer.expires_at,
        item_id: file.item_id,
        media_file_id: file.id,
        max_bitrate_bps: limits.max_bitrate_bps,
        file_bitrate_bps,
    })
}
