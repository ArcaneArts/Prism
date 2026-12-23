use super::catalog::{check_removal_uploads, UploadParent};
use chrono::{DateTime, Utc};
use prism_core::{LibraryAccessLevel, PrismError, Result};
use sqlx::{FromRow, PgPool};
use uuid::Uuid;

#[derive(Debug, Clone, FromRow)]
pub struct UserRow {
    pub id: Uuid,
    pub username: String,
    pub display_name: String,
    pub password_hash: String,
    pub is_admin: bool,
    pub is_owner: bool,
    pub is_disabled: bool,
    pub max_bitrate_bps: Option<i64>,
    pub content_rating_limit: Option<String>,
    pub avatar_artifact_id: Option<Uuid>,
    pub color: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, FromRow)]
pub struct UserLibraryPermissionRow {
    pub user_id: Uuid,
    pub library_id: Uuid,
    pub access_level: String,
    pub can_delete: bool,
    pub can_download: bool,
}

impl UserLibraryPermissionRow {
    pub fn parsed_access_level(&self) -> LibraryAccessLevel {
        match self.access_level.as_str() {
            "read_write" => LibraryAccessLevel::ReadWrite,
            _ => LibraryAccessLevel::Read,
        }
    }
}

pub async fn count_users(pool: &PgPool) -> Result<i64> {
    sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM users")
        .fetch_one(pool)
        .await
        .map_err(|e| PrismError::Database(format!("count_users failed: {e}")))
}

#[allow(clippy::too_many_arguments)]
pub async fn create_user(
    pool: &PgPool,
    username: &str,
    display_name: &str,
    password_hash: &str,
    is_admin: bool,
    is_owner: bool,
    max_bitrate_bps: Option<i64>,
    content_rating_limit: Option<&str>,
) -> Result<UserRow> {
    let id = prism_core::new_id();
    sqlx::query_as::<_, UserRow>(
        r#"
        INSERT INTO users (id, username, display_name, password_hash, is_admin, is_owner, max_bitrate_bps, content_rating_limit)
        VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
        RETURNING id, username, display_name, password_hash, is_admin, is_owner, is_disabled,
                  max_bitrate_bps, content_rating_limit, avatar_artifact_id, color, created_at, updated_at
        "#,
    )
    .bind(id)
    .bind(username.trim())
    .bind(display_name.trim())
    .bind(password_hash)
    .bind(is_admin)
    .bind(is_owner)
    .bind(max_bitrate_bps)
    .bind(content_rating_limit)
    .fetch_one(pool)
    .await
    .map_err(|e| {
        if let sqlx::Error::Database(ref db_err) = e {
            if db_err.code().as_deref() == Some("23505") {
                return PrismError::Conflict(format!("username '{username}' already exists"));
            }
        }
        PrismError::Database(format!("create_user failed: {e}"))
    })
}

pub async fn get_user_by_username(pool: &PgPool, username: &str) -> Result<Option<UserRow>> {
    sqlx::query_as::<_, UserRow>(
        r#"
        SELECT id, username, display_name, password_hash, is_admin, is_owner, is_disabled,
               max_bitrate_bps, content_rating_limit, avatar_artifact_id, color, created_at, updated_at
        FROM users
        WHERE LOWER(username) = LOWER($1)
        "#,
    )
    .bind(username.trim())
    .fetch_optional(pool)
    .await
    .map_err(|e| PrismError::Database(format!("get_user_by_username failed: {e}")))
}

pub async fn get_user_by_id(pool: &PgPool, id: Uuid) -> Result<Option<UserRow>> {
    sqlx::query_as::<_, UserRow>(
        r#"
        SELECT id, username, display_name, password_hash, is_admin, is_owner, is_disabled,
               max_bitrate_bps, content_rating_limit, avatar_artifact_id, color, created_at, updated_at
        FROM users
        WHERE id = $1
        "#,
    )
    .bind(id)
    .fetch_optional(pool)
    .await
    .map_err(|e| PrismError::Database(format!("get_user_by_id failed: {e}")))
}

pub async fn list_users(pool: &PgPool) -> Result<Vec<UserRow>> {
    sqlx::query_as::<_, UserRow>(
        r#"
        SELECT id, username, display_name, password_hash, is_admin, is_owner, is_disabled,
               max_bitrate_bps, content_rating_limit, avatar_artifact_id, color, created_at, updated_at
        FROM users
        ORDER BY created_at ASC
        "#,
    )
    .fetch_all(pool)
    .await
    .map_err(|e| PrismError::Database(format!("list_users failed: {e}")))
}

/// Updates a user. `None` leaves a field as is; for the bitrate cap and rating limit,
/// `Some(None)` removes it.
#[allow(clippy::too_many_arguments)]
pub async fn update_user(
    pool: &PgPool,
    id: Uuid,
    display_name: Option<&str>,
    password_hash: Option<&str>,
    is_admin: Option<bool>,
    is_disabled: Option<bool>,
    max_bitrate_bps: Option<Option<i64>>,
    content_rating_limit: Option<Option<&str>>,
) -> Result<UserRow> {
    sqlx::query_as::<_, UserRow>(
        r#"
        UPDATE users
        SET display_name = COALESCE($2, display_name),
            password_hash = COALESCE($3, password_hash),
            is_admin = COALESCE($4, is_admin),
            is_disabled = COALESCE($5, is_disabled),
            max_bitrate_bps = CASE WHEN $6 THEN $7 ELSE max_bitrate_bps END,
            content_rating_limit = CASE WHEN $8 THEN $9 ELSE content_rating_limit END,
            updated_at = NOW()
        WHERE id = $1
        RETURNING id, username, display_name, password_hash, is_admin, is_owner, is_disabled,
                  max_bitrate_bps, content_rating_limit, avatar_artifact_id, color, created_at, updated_at
        "#,
    )
    .bind(id)
    .bind(display_name)
    .bind(password_hash)
    .bind(is_admin)
    .bind(is_disabled)
    .bind(max_bitrate_bps.is_some())
    .bind(max_bitrate_bps.flatten())
    .bind(content_rating_limit.is_some())
    .bind(content_rating_limit.flatten())
    .fetch_optional(pool)
    .await
    .map_err(|e| PrismError::Database(format!("update_user failed: {e}")))?
    .ok_or_else(|| PrismError::NotFound(format!("user {id} not found")))
}

/// Sets a user's name, profile picture or color. `None` leaves a field as is; `Some(None)` clears
/// the picture or color.
pub async fn update_user_appearance(
    pool: &PgPool,
    id: Uuid,
    display_name: Option<&str>,
    avatar_artifact_id: Option<Option<Uuid>>,
    color: Option<Option<&str>>,
) -> Result<UserRow> {
    sqlx::query_as::<_, UserRow>(
        r#"
        UPDATE users
        SET display_name = COALESCE($2, display_name),
            avatar_artifact_id = CASE WHEN $3 THEN $4 ELSE avatar_artifact_id END,
            color = CASE WHEN $5 THEN $6 ELSE color END,
            updated_at = NOW()
        WHERE id = $1
        RETURNING id, username, display_name, password_hash, is_admin, is_owner, is_disabled,
                  max_bitrate_bps, content_rating_limit, avatar_artifact_id, color, created_at, updated_at
        "#,
    )
    .bind(id)
    .bind(display_name)
    .bind(avatar_artifact_id.is_some())
    .bind(avatar_artifact_id.flatten())
    .bind(color.is_some())
    .bind(color.flatten())
    .fetch_optional(pool)
    .await
    .map_err(|e| PrismError::Database(format!("update_user_appearance failed: {e}")))?
    .ok_or_else(|| PrismError::NotFound(format!("user {id} not found")))
}

pub async fn delete_user(pool: &PgPool, id: Uuid) -> Result<()> {
    let mut tx = pool
        .begin()
        .await
        .map_err(|err| PrismError::Database(format!("begin account deletion: {err}")))?;
    let owner: bool = sqlx::query_scalar("SELECT is_owner FROM users WHERE id = $1 FOR UPDATE")
        .bind(id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|err| PrismError::Database(format!("lock account: {err}")))?
        .ok_or_else(|| PrismError::NotFound(format!("user {id} not found")))?;
    if owner {
        return Err(PrismError::Forbidden("cannot delete owner account".into()));
    }
    check_removal_uploads(&mut tx, UploadParent::Account(id)).await?;
    sqlx::query("DELETE FROM users WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(|e| PrismError::Database(format!("delete_user failed: {e}")))?;
    tx.commit()
        .await
        .map_err(|err| PrismError::Database(format!("commit account deletion: {err}")))
}

pub async fn set_user_library_permissions(
    pool: &PgPool,
    user_id: Uuid,
    permissions: &[(Uuid, LibraryAccessLevel, bool, bool)],
) -> Result<()> {
    let mut tx = pool
        .begin()
        .await
        .map_err(|e| PrismError::Database(format!("begin tx failed: {e}")))?;

    sqlx::query("DELETE FROM user_library_permissions WHERE user_id = $1")
        .bind(user_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| PrismError::Database(format!("clear permissions failed: {e}")))?;

    for (library_id, level, can_delete, can_download) in permissions {
        sqlx::query(
            r#"
            INSERT INTO user_library_permissions (user_id, library_id, access_level, can_delete, can_download)
            VALUES ($1, $2, $3, $4, $5)
            "#,
        )
        .bind(user_id)
        .bind(library_id)
        .bind(level.as_str())
        .bind(can_delete)
        .bind(can_download)
        .execute(&mut *tx)
        .await
        .map_err(|e| PrismError::Database(format!("insert permission failed: {e}")))?;
    }

    tx.commit()
        .await
        .map_err(|e| PrismError::Database(format!("commit permissions failed: {e}")))?;
    Ok(())
}

pub async fn list_user_library_permissions(
    pool: &PgPool,
    user_id: Uuid,
) -> Result<Vec<UserLibraryPermissionRow>> {
    sqlx::query_as::<_, UserLibraryPermissionRow>(
        r#"
        SELECT user_id, library_id, access_level, can_delete, can_download
        FROM user_library_permissions
        WHERE user_id = $1
        "#,
    )
    .bind(user_id)
    .fetch_all(pool)
    .await
    .map_err(|e| PrismError::Database(format!("list_user_library_permissions failed: {e}")))
}

/// Checks whether a user has the required access level on a given library.
/// Admins always have full ReadWrite access; Members require an explicit permission row.
pub async fn check_library_access(
    pool: &PgPool,
    user: &UserRow,
    library_id: Uuid,
    require_write: bool,
) -> Result<bool> {
    if user.is_disabled {
        return Ok(false);
    }
    if user.is_admin || user.is_owner {
        return Ok(true);
    }
    let row = sqlx::query_as::<_, UserLibraryPermissionRow>(
        r#"
        SELECT user_id, library_id, access_level, can_delete, can_download
        FROM user_library_permissions
        WHERE user_id = $1 AND library_id = $2
        "#,
    )
    .bind(user.id)
    .bind(library_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| PrismError::Database(format!("check_library_access failed: {e}")))?;

    Ok(match row {
        None => false,
        Some(perm) => {
            if require_write {
                perm.parsed_access_level().can_write()
            } else {
                true
            }
        }
    })
}

/// Reads the user's free-form preferences document.
pub async fn get_user_preferences(pool: &PgPool, user_id: Uuid) -> Result<serde_json::Value> {
    sqlx::query_scalar::<_, serde_json::Value>("SELECT preferences FROM users WHERE id = $1")
        .bind(user_id)
        .fetch_optional(pool)
        .await
        .map_err(|e| PrismError::Database(format!("get_user_preferences failed: {e}")))?
        .ok_or_else(|| PrismError::NotFound("user not found".into()))
}

/// Shallow-merges `patch` into the user's preferences document.
pub async fn merge_user_preferences(
    pool: &PgPool,
    user_id: Uuid,
    patch: &serde_json::Value,
) -> Result<serde_json::Value> {
    sqlx::query_scalar::<_, serde_json::Value>(
        "UPDATE users SET preferences = preferences || $2, updated_at = NOW() WHERE id = $1 RETURNING preferences",
    )
    .bind(user_id)
    .bind(patch)
    .fetch_optional(pool)
    .await
    .map_err(|e| PrismError::Database(format!("merge_user_preferences failed: {e}")))?
    .ok_or_else(|| PrismError::NotFound("user not found".into()))
}

#[derive(FromRow)]
pub struct SeriesLanguages {
    pub series_id: Uuid,
    pub audio_language: Option<String>,
    pub subtitle_language: Option<String>,
}

pub async fn series_languages(
    pool: &PgPool,
    scope: crate::repos::profiles::ProfileScope,
    episode: Uuid,
) -> Result<Option<SeriesLanguages>> {
    sqlx::query_as(
        r#"
        SELECT series.id AS series_id, prefs.audio_language, prefs.subtitle_language
        FROM media_items episode
        JOIN media_items season ON season.id = episode.parent_id AND season.item_kind = 'season'
            AND season.library_id = episode.library_id
        JOIN media_items series ON series.id = season.parent_id AND series.item_kind = 'series'
            AND series.library_id = episode.library_id
        LEFT JOIN user_item_prefs prefs ON prefs.item_id = series.id AND prefs.profile_key = $2
        WHERE episode.id = $1 AND episode.item_kind = 'episode'
        "#,
    )
    .bind(episode)
    .bind(scope.key())
    .fetch_optional(pool)
    .await
    .map_err(super::db_err("series_languages"))
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct UserItemPrefsRow {
    pub playback_rate: Option<f64>,
    pub skip_silence: bool,
    pub audio_language: Option<String>,
    pub subtitle_language: Option<String>,
}

/// Reads a profile's per-item playback overrides, falling back to `audiobook_details.default_playback_rate`.
pub async fn get_user_item_prefs(
    pool: &PgPool,
    scope: crate::repos::profiles::ProfileScope,
    item_id: Uuid,
) -> Result<UserItemPrefsRow> {
    let row = sqlx::query_as::<_, UserItemPrefsRow>(
        r#"
        SELECT COALESCE(p.playback_rate, a.default_playback_rate::double precision) AS playback_rate,
               COALESCE(p.skip_silence, FALSE) AS skip_silence, p.audio_language, p.subtitle_language
        FROM media_items m
        LEFT JOIN user_item_prefs p ON p.item_id = m.id AND p.profile_key = $1
        LEFT JOIN audiobook_details a ON a.item_id = m.id
        WHERE m.id = $2
        "#,
    )
    .bind(scope.key())
    .bind(item_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| PrismError::Database(format!("get_user_item_prefs failed: {e}")))?;
    Ok(row.unwrap_or(UserItemPrefsRow {
        playback_rate: None,
        skip_silence: false,
        audio_language: None,
        subtitle_language: None,
    }))
}

/// Upserts a profile's per-item playback overrides. `None` fields preserve their existing value.
pub async fn upsert_user_item_prefs(
    pool: &PgPool,
    scope: crate::repos::profiles::ProfileScope,
    item_id: Uuid,
    playback_rate: Option<f64>,
    skip_silence: Option<bool>,
    audio_language: Option<&str>,
    subtitle_language: Option<&str>,
) -> Result<UserItemPrefsRow> {
    sqlx::query_as::<_, UserItemPrefsRow>(
        r#"
        INSERT INTO user_item_prefs (user_id, profile_id, item_id, playback_rate, skip_silence,
                                     audio_language, subtitle_language, updated_at)
        VALUES ($1, $5, $2, $3, COALESCE($4, FALSE), $6, $7, NOW())
        ON CONFLICT (profile_key, item_id) DO UPDATE
        SET playback_rate = COALESCE(EXCLUDED.playback_rate, user_item_prefs.playback_rate),
            skip_silence  = COALESCE($4, user_item_prefs.skip_silence),
            audio_language = COALESCE(EXCLUDED.audio_language, user_item_prefs.audio_language),
            subtitle_language = COALESCE(EXCLUDED.subtitle_language, user_item_prefs.subtitle_language),
            updated_at    = NOW()
        RETURNING playback_rate, skip_silence, audio_language, subtitle_language
        "#,
    )
    .bind(scope.user_id)
    .bind(item_id)
    .bind(playback_rate)
    .bind(skip_silence)
    .bind(scope.profile_id)
    .bind(audio_language)
    .bind(subtitle_language)
    .fetch_one(pool)
    .await
    .map_err(|e| PrismError::Database(format!("upsert_user_item_prefs failed: {e}")))
}
