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

/// What a private file link opens, and the sign-in and profile it was issued to.
#[derive(FromRow)]
pub struct FileLink {
    pub auth_session_id: Uuid,
    pub user_id: Uuid,
    pub profile_id: Option<Uuid>,
    pub library_id: Uuid,
    pub item_id: Uuid,
    pub media_file_id: Uuid,
}

pub async fn find_file_link(
    pool: &PgPool,
    session_id: Uuid,
    token_hash: &[u8],
) -> Result<Option<FileLink>> {
    sqlx::query_as(
        "SELECT auth_session_id, user_id, profile_id, library_id, item_id, media_file_id
         FROM file_links WHERE session_id = $1 AND token_hash = $2 AND expires_at > NOW()",
    )
    .bind(session_id)
    .bind(token_hash)
    .fetch_optional(pool)
    .await
    .map_err(db_err("find file link"))
}

pub struct PlayerSource {
    pub player_id: Uuid,
    pub opening_session_id: Uuid,
    pub library_id: Uuid,
    pub item_id: Uuid,
    pub file_id: Uuid,
}

#[derive(FromRow)]
pub struct VisiblePlayer {
    pub player_id: Uuid,
    pub current: bool,
    pub listen: bool,
    pub device_name: String,
    pub platform: String,
    pub title: String,
    pub duration_ms: Option<i64>,
}

pub async fn visible_players(
    pool: &PgPool,
    viewer_id: Uuid,
    scope: ProfileScope,
    limits: &ContentRestrictions,
    players: &[PlayerSource],
) -> Result<Vec<VisiblePlayer>> {
    if players.is_empty() {
        return Ok(Vec::new());
    }
    let rating = profiles::rating_predicate("item.id", 9);
    sqlx::query_as(&format!(
        "SELECT source.player_id, live.family_id = viewer.family_id AS current,
                live.device_name, live.platform, item.title, item.duration_ms, item.client_tab = 'listen' AS listen
         FROM unnest($1::uuid[], $2::uuid[], $3::uuid[], $4::uuid[], $5::uuid[])
              AS source(player_id, session_id, library_id, item_id, file_id)
         JOIN sessions opened ON opened.id = source.session_id AND opened.user_id = $6
         JOIN sessions live ON live.family_id = opened.family_id AND live.user_id = $6
         JOIN sessions viewer ON viewer.id = $7 AND viewer.user_id = $6
         JOIN users account ON account.id = viewer.user_id AND NOT account.is_disabled
         JOIN media_items item ON item.id = source.item_id AND item.library_id = source.library_id
         JOIN attached_media_files file ON file.id = source.file_id AND file.item_id = item.id
              AND file.library_id = item.library_id
         WHERE viewer.revoked_at IS NULL AND viewer.expires_at > NOW()
           AND live.revoked_at IS NULL AND live.rotated_at IS NULL AND live.expires_at > NOW()
           AND live.active_profile_id IS NOT DISTINCT FROM $8
           AND viewer.active_profile_id IS NOT DISTINCT FROM $8
           AND item.client_tab IN ('watch', 'listen')
           AND (account.is_admin OR account.is_owner OR EXISTS (
               SELECT 1 FROM user_library_permissions permission
               WHERE permission.user_id = account.id AND permission.library_id = item.library_id))
           AND {rating}
         ORDER BY current DESC, live.device_name, source.player_id"
    ))
    .bind(players.iter().map(|row| row.player_id).collect::<Vec<_>>())
    .bind(
        players
            .iter()
            .map(|row| row.opening_session_id)
            .collect::<Vec<_>>(),
    )
    .bind(players.iter().map(|row| row.library_id).collect::<Vec<_>>())
    .bind(players.iter().map(|row| row.item_id).collect::<Vec<_>>())
    .bind(players.iter().map(|row| row.file_id).collect::<Vec<_>>())
    .bind(scope.user_id)
    .bind(viewer_id)
    .bind(scope.profile_id)
    .bind(limits.max_rank())
    .bind(limits.allow_unrated)
    .fetch_all(pool)
    .await
    .map_err(db_err("list active players"))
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

impl PlaybackGrant {
    /// Adds a private link to the granted file and drops the ones that have run out. The link
    /// exists once the grant commits. Until then the grant blocks a profile switch, which
    /// deletes the links of the profile it leaves.
    pub async fn save_file_link(
        &mut self,
        playback_id: Uuid,
        library_id: Uuid,
        token_hash: &[u8],
        lifetime: chrono::Duration,
    ) -> Result<()> {
        sqlx::query(
            "WITH expired AS (DELETE FROM file_links WHERE expires_at <= NOW())
             INSERT INTO file_links (session_id, token_hash, auth_session_id, user_id, profile_id,
                                     library_id, item_id, media_file_id, expires_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
        )
        .bind(playback_id)
        .bind(token_hash)
        .bind(self.session_id)
        .bind(self.scope.user_id)
        .bind(self.scope.profile_id)
        .bind(library_id)
        .bind(self.item_id)
        .bind(self.media_file_id)
        .bind(Utc::now() + lifetime)
        .execute(&mut *self.transaction)
        .await
        .map_err(db_err("save file link"))?;
        Ok(())
    }

    pub async fn commit(self) -> Result<()> {
        self.transaction
            .commit()
            .await
            .map_err(db_err("commit playback grant"))
    }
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
