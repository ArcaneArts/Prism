//! Parental / kids profiles and the effective content restrictions applied server-side.

use chrono::{DateTime, Utc};
use prism_core::{PrismError, Result};
use sqlx::{FromRow, PgExecutor, PgPool};
use uuid::Uuid;

use super::db_err;

/// Whose per-person state (progress, ratings, per-item preferences) a query reads or writes: one
/// profile of one user, where `profile_id: None` is the account's main profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ProfileScope {
    pub user_id: Uuid,
    pub profile_id: Option<Uuid>,
}

impl ProfileScope {
    pub fn new(user_id: Uuid, profile_id: Option<Uuid>) -> Self {
        Self {
            user_id,
            profile_id,
        }
    }

    /// The account's main profile.
    pub fn main(user_id: Uuid) -> Self {
        Self::new(user_id, None)
    }

    /// The `profile_key` column of the per-profile tables (migration 0013): the profile's id, or
    /// the user's id for the main profile.
    pub fn key(&self) -> Uuid {
        self.profile_id.unwrap_or(self.user_id)
    }
}

#[derive(Debug, Clone, FromRow)]
pub struct UserProfileRow {
    pub id: Uuid,
    pub user_id: Uuid,
    pub name: String,
    pub avatar: Option<String>,
    pub is_kids: bool,
    pub max_content_rating: Option<String>,
    pub allow_unrated: bool,
    pub max_bitrate_bps: Option<i64>,
    pub pin_hash: Option<String>,
    pub preferences: serde_json::Value,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

const PROFILE_COLS: &str =
    "id, user_id, name, avatar, is_kids, max_content_rating, allow_unrated, \
    max_bitrate_bps, pin_hash, preferences, created_at, updated_at";

#[derive(Debug, Clone, Default)]
pub struct ProfileInput<'a> {
    pub name: &'a str,
    pub avatar: Option<&'a str>,
    pub is_kids: bool,
    pub max_content_rating: Option<&'a str>,
    pub allow_unrated: bool,
    pub max_bitrate_bps: Option<i64>,
}

/// Effective restrictions for a request: the stricter of the user-level limits (`users`) and the
/// active profile's limits. `None` everywhere means unrestricted.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ContentRestrictions {
    pub max_content_rating: Option<String>,
    pub allow_unrated: bool,
    pub max_bitrate_bps: Option<i64>,
    pub profile_id: Option<Uuid>,
}

impl ContentRestrictions {
    pub(super) fn account(rating: Option<String>, bitrate: Option<i64>) -> Self {
        let rating = rating.filter(|value| !value.trim().is_empty());
        Self {
            allow_unrated: rating.is_none(),
            max_content_rating: rating,
            max_bitrate_bps: bitrate,
            profile_id: None,
        }
    }

    pub(super) fn apply_profile(
        &mut self,
        id: Uuid,
        rating: Option<String>,
        allow_unrated: bool,
        bitrate: Option<i64>,
    ) {
        let rating = rating.filter(|value| !value.trim().is_empty());
        if rating.is_some() {
            self.allow_unrated &= allow_unrated;
        }
        self.max_content_rating = stricter_rating(self.max_content_rating.take(), rating);
        self.max_bitrate_bps = lower_bitrate(self.max_bitrate_bps, bitrate);
        self.profile_id = Some(id);
    }

    pub fn unrestricted() -> Self {
        Self {
            allow_unrated: true,
            ..Default::default()
        }
    }

    pub fn is_restricted(&self) -> bool {
        self.max_content_rating.is_some()
    }

    /// SQL rank ceiling for `prism_rating_rank(...)` comparisons (`None` = no ceiling).
    pub fn max_rank(&self) -> Option<i32> {
        self.max_content_rating
            .as_deref()
            .map(|r| prism_core::rating::rating_rank(Some(r)))
    }

    pub fn allows(&self, effective_rating: Option<&str>) -> bool {
        prism_core::rating::rating_allowed(
            effective_rating,
            self.max_content_rating.as_deref(),
            self.allow_unrated,
        )
    }
}

pub async fn create_profile(
    pool: &PgPool,
    user_id: Uuid,
    input: &ProfileInput<'_>,
    pin_hash: Option<&str>,
) -> Result<UserProfileRow> {
    let sql = format!(
        "INSERT INTO user_profiles (id, user_id, name, avatar, is_kids, max_content_rating, allow_unrated, max_bitrate_bps, pin_hash)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9) RETURNING {PROFILE_COLS}"
    );
    sqlx::query_as::<_, UserProfileRow>(&sql)
        .bind(prism_core::new_id())
        .bind(user_id)
        .bind(input.name.trim())
        .bind(input.avatar)
        .bind(input.is_kids)
        .bind(input.max_content_rating)
        .bind(input.allow_unrated)
        .bind(input.max_bitrate_bps)
        .bind(pin_hash)
        .fetch_one(pool)
        .await
        .map_err(db_err("create_profile"))
}

pub async fn update_profile(
    pool: &PgPool,
    profile_id: Uuid,
    input: &ProfileInput<'_>,
) -> Result<UserProfileRow> {
    let sql = format!(
        "UPDATE user_profiles SET name = $2, avatar = $3, is_kids = $4, max_content_rating = $5,
             allow_unrated = $6, max_bitrate_bps = $7, updated_at = NOW()
         WHERE id = $1 RETURNING {PROFILE_COLS}"
    );
    sqlx::query_as::<_, UserProfileRow>(&sql)
        .bind(profile_id)
        .bind(input.name.trim())
        .bind(input.avatar)
        .bind(input.is_kids)
        .bind(input.max_content_rating)
        .bind(input.allow_unrated)
        .bind(input.max_bitrate_bps)
        .fetch_optional(pool)
        .await
        .map_err(db_err("update_profile"))?
        .ok_or_else(|| PrismError::NotFound(format!("profile {profile_id}")))
}

pub async fn set_profile_pin(
    pool: &PgPool,
    profile_id: Uuid,
    pin_hash: Option<&str>,
) -> Result<()> {
    sqlx::query("UPDATE user_profiles SET pin_hash = $2, updated_at = NOW() WHERE id = $1")
        .bind(profile_id)
        .bind(pin_hash)
        .execute(pool)
        .await
        .map_err(db_err("set_profile_pin"))?;
    Ok(())
}

pub async fn set_profile_preferences(
    pool: &PgPool,
    profile_id: Uuid,
    preferences: &serde_json::Value,
) -> Result<()> {
    sqlx::query("UPDATE user_profiles SET preferences = $2, updated_at = NOW() WHERE id = $1")
        .bind(profile_id)
        .bind(preferences)
        .execute(pool)
        .await
        .map_err(db_err("set_profile_preferences"))?;
    Ok(())
}

pub async fn get_profile(pool: &PgPool, profile_id: Uuid) -> Result<Option<UserProfileRow>> {
    sqlx::query_as::<_, UserProfileRow>(&format!(
        "SELECT {PROFILE_COLS} FROM user_profiles WHERE id = $1"
    ))
    .bind(profile_id)
    .fetch_optional(pool)
    .await
    .map_err(db_err("get_profile"))
}

pub async fn list_profiles(pool: &PgPool, user_id: Uuid) -> Result<Vec<UserProfileRow>> {
    sqlx::query_as::<_, UserProfileRow>(&format!(
        "SELECT {PROFILE_COLS} FROM user_profiles WHERE user_id = $1 ORDER BY created_at"
    ))
    .bind(user_id)
    .fetch_all(pool)
    .await
    .map_err(db_err("list_profiles"))
}

pub struct DeletedProfile {
    pub casts: Vec<Uuid>,
    pub rooms: Vec<Uuid>,
}

pub async fn delete_profile(
    pool: &PgPool,
    user_id: Uuid,
    profile_id: Uuid,
) -> Result<DeletedProfile> {
    let mut transaction = pool
        .begin()
        .await
        .map_err(db_err("begin profile deletion"))?;
    sqlx::query(
        "SELECT id FROM sessions WHERE user_id = $1 AND active_profile_id = $2
         ORDER BY family_id, created_at, id FOR UPDATE",
    )
    .bind(user_id)
    .bind(profile_id)
    .execute(&mut *transaction)
    .await
    .map_err(db_err("lock profile sessions"))?;
    sqlx::query("SELECT id FROM user_profiles WHERE id = $1 AND user_id = $2 FOR UPDATE")
        .bind(profile_id)
        .bind(user_id)
        .fetch_optional(&mut *transaction)
        .await
        .map_err(db_err("lock profile"))?
        .ok_or_else(|| PrismError::NotFound("profile not found".into()))?;
    sqlx::query(
        "WITH revoked AS (
             UPDATE sessions SET revoked_at = COALESCE(revoked_at, NOW()), active_profile_id = NULL
             WHERE active_profile_id = $1 RETURNING relay_linkage_key_id
         )
         UPDATE relay_linkage_keys SET revoked_at = NOW()
         WHERE revoked_at IS NULL AND id IN (SELECT relay_linkage_key_id FROM revoked)",
    )
    .bind(profile_id)
    .execute(&mut *transaction)
    .await
    .map_err(db_err("sign out profile devices"))?;
    let casts = sqlx::query_scalar(
        "SELECT id FROM cast_links WHERE profile_id = $1 AND revoked_at IS NULL",
    )
    .bind(profile_id)
    .fetch_all(&mut *transaction)
    .await
    .map_err(db_err("find profile casts"))?;
    let rooms = super::watch_party::leave_profile_rooms(&mut transaction, profile_id).await?;
    sqlx::query("DELETE FROM user_profiles WHERE id = $1")
        .bind(profile_id)
        .execute(&mut *transaction)
        .await
        .map_err(db_err("delete_profile"))?;
    transaction
        .commit()
        .await
        .map_err(db_err("commit profile deletion"))?;
    Ok(DeletedProfile { casts, rooms })
}

pub struct ProfileSwitch {
    pub sessions: Vec<Uuid>,
    pub revoked_casts: Vec<Uuid>,
}

/// Binds a refresh-token family (all rotated sessions) to a profile.
pub async fn set_session_family_profile(
    pool: &PgPool,
    session_id: Uuid,
    expected_profile_id: Option<Uuid>,
    profile_id: Option<Uuid>,
) -> Result<ProfileSwitch> {
    let family_id = super::sessions::family_of(pool, session_id)
        .await?
        .ok_or_else(|| PrismError::Unauthorized("session not found".into()))?;
    let mut transaction = super::sessions::begin_family_change(pool, family_id).await?;
    let sessions = sqlx::query_scalar(
        "UPDATE sessions SET active_profile_id = $2 WHERE family_id = $1 AND EXISTS (
             SELECT 1 FROM sessions WHERE id = $3 AND family_id = $1
             AND revoked_at IS NULL AND expires_at > clock_timestamp()
             AND active_profile_id IS NOT DISTINCT FROM $4
         ) RETURNING id",
    )
    .bind(family_id)
    .bind(profile_id)
    .bind(session_id)
    .bind(expected_profile_id)
    .fetch_all(&mut *transaction)
    .await
    .map_err(db_err("set_session_family_profile"))?;
    if sessions.is_empty() {
        return Err(PrismError::Conflict(
            "The active profile or session changed. Reload profiles.".into(),
        ));
    }
    let revoked = sqlx::query_scalar(
        "UPDATE cast_links cl SET revoked_at = NOW() FROM sessions s
         WHERE s.family_id = $1 AND cl.user_id = s.user_id AND cl.session_id = s.id AND cl.revoked_at IS NULL
           AND cl.profile_id IS DISTINCT FROM s.active_profile_id
         RETURNING cl.id",
    )
    .bind(family_id)
    .fetch_all(&mut *transaction)
    .await
    .map_err(db_err("end previous profile casts"))?;
    sqlx::query(
        "DELETE FROM file_links fl USING sessions s
         WHERE s.family_id = $1 AND fl.auth_session_id = s.id
           AND fl.profile_id IS DISTINCT FROM s.active_profile_id",
    )
    .bind(family_id)
    .execute(&mut *transaction)
    .await
    .map_err(db_err("end previous profile file links"))?;
    transaction
        .commit()
        .await
        .map_err(db_err("commit profile switch"))?;
    Ok(ProfileSwitch {
        sessions,
        revoked_casts: revoked,
    })
}

pub async fn get_session_profile(pool: &PgPool, session_id: Uuid) -> Result<Option<Uuid>> {
    sqlx::query_scalar::<_, Option<Uuid>>(
        "SELECT active_profile_id FROM sessions WHERE id = $1 AND revoked_at IS NULL AND expires_at > NOW()",
    )
        .bind(session_id)
        .fetch_optional(pool)
        .await
        .map_err(db_err("get_session_profile"))?
        .ok_or_else(|| PrismError::Unauthorized("session has expired or been revoked".into()))
}

fn stricter_rating(a: Option<String>, b: Option<String>) -> Option<String> {
    match (a, b) {
        (Some(a), Some(b)) => {
            if prism_core::rating::rating_rank(Some(&a))
                <= prism_core::rating::rating_rank(Some(&b))
            {
                Some(a)
            } else {
                Some(b)
            }
        }
        (a, b) => a.or(b),
    }
}

fn lower_bitrate(a: Option<i64>, b: Option<i64>) -> Option<i64> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

/// Resolves the effective restrictions for `user_id` acting as `profile_id` (if any). The
/// profile must belong to the user; otherwise `Forbidden`.
pub async fn resolve_restrictions(
    pool: &PgPool,
    user_id: Uuid,
    profile_id: Option<Uuid>,
) -> Result<ContentRestrictions> {
    let user: Option<(Option<String>, Option<i64>)> =
        sqlx::query_as("SELECT content_rating_limit, max_bitrate_bps FROM users WHERE id = $1")
            .bind(user_id)
            .fetch_optional(pool)
            .await
            .map_err(db_err("resolve_restrictions"))?;
    let (user_rating, user_bitrate) =
        user.ok_or_else(|| PrismError::NotFound(format!("user {user_id}")))?;
    let mut out = ContentRestrictions::account(user_rating, user_bitrate);
    if let Some(pid) = profile_id {
        let profile = get_profile(pool, pid)
            .await?
            .ok_or_else(|| PrismError::NotFound(format!("profile {pid}")))?;
        if profile.user_id != user_id {
            return Err(PrismError::Forbidden(
                "profile belongs to another user".into(),
            ));
        }
        out.apply_profile(
            pid,
            profile.max_content_rating,
            profile.allow_unrated,
            profile.max_bitrate_bps,
        );
    }
    Ok(out)
}

/// Server-side check of one item against restrictions using the SQL rating function and the
/// inherited (show → season → episode) effective rating.
pub async fn item_allowed(
    pool: impl PgExecutor<'_>,
    item_id: Uuid,
    restrictions: &ContentRestrictions,
) -> Result<bool> {
    let Some(max_rank) = restrictions.max_rank() else {
        return Ok(true);
    };
    sqlx::query_scalar::<_, bool>(
        "SELECT CASE WHEN prism_rating_rank(r.effective_rating) >= 1000 THEN $3
                     ELSE prism_rating_rank(r.effective_rating) <= $2 END
         FROM media_item_effective_ratings r WHERE r.item_id = $1",
    )
    .bind(item_id)
    .bind(max_rank)
    .bind(restrictions.allow_unrated)
    .fetch_optional(pool)
    .await
    .map_err(db_err("item_allowed"))
    .map(|v| v.unwrap_or(false))
}

/// The ids among `item_ids` that pass [`item_allowed`], in one query.
pub async fn allowed_item_ids(
    pool: &PgPool,
    item_ids: &[Uuid],
    restrictions: &ContentRestrictions,
) -> Result<std::collections::HashSet<Uuid>> {
    let Some(max_rank) = restrictions.max_rank() else {
        return Ok(item_ids.iter().copied().collect());
    };
    if item_ids.is_empty() {
        return Ok(Default::default());
    }
    let ids: Vec<Uuid> = sqlx::query_scalar(
        "SELECT r.item_id FROM media_item_effective_ratings r
         WHERE r.item_id = ANY($1)
           AND CASE WHEN prism_rating_rank(r.effective_rating) >= 1000 THEN $3
                    ELSE prism_rating_rank(r.effective_rating) <= $2 END",
    )
    .bind(item_ids)
    .bind(max_rank)
    .bind(restrictions.allow_unrated)
    .fetch_all(pool)
    .await
    .map_err(db_err("allowed_item_ids"))?;
    Ok(ids.into_iter().collect())
}

/// SQL predicate that passes when the item in column `item_col` satisfies the restrictions bound
/// as `$rank_param` (INT rank ceiling, NULL = unrestricted) and `$rank_param + 1` (BOOL
/// allow-unrated), and for songs is the preferred visible copy. Bind the
/// restrictions with [`ContentRestrictions::sql_binds`].
pub fn visibility_predicate(item_col: &str, rank_param: usize) -> String {
    format!(
        "{} AND {}",
        rating_predicate(item_col, rank_param),
        not_duplicate_track(item_col, rank_param)
    )
}

/// For queries with an exact item_kind filter. Only songs can have a preferred
/// copy, so other shelves can skip the joins over files and source attachments.
pub fn visibility_for_kind(item_col: &str, rank_param: usize, kind: Option<&str>) -> String {
    match kind {
        None | Some("track") => visibility_predicate(item_col, rank_param),
        Some(_) => rating_predicate(item_col, rank_param),
    }
}

/// Passes when the item's files aren't all gone and its rating fits the restrictions.
pub fn rating_predicate(item_col: &str, rank_param: usize) -> String {
    let unrated_param = rank_param + 1;
    format!(
        "NOT EXISTS (SELECT 1 FROM missing_items gone WHERE gone.item_id = {item_col}) \
         AND (${rank_param}::int IS NULL OR EXISTS (SELECT 1 FROM media_item_effective_ratings er WHERE er.item_id = {item_col} \
         AND CASE WHEN prism_rating_rank(er.effective_rating) >= 1000 THEN ${unrated_param}::bool \
         ELSE prism_rating_rank(er.effective_rating) <= ${rank_param}::int END))"
    )
}

/// Among identical songs the profile can see, prefer an attached source, then a present file,
/// then the lowest item ID. Keep every copy in the catalog even if all sources are unavailable.
fn not_duplicate_track(item_col: &str, rank_param: usize) -> String {
    format!(
        "NOT EXISTS (SELECT 1 FROM media_items dup_self \
         JOIN media_files dup_f ON dup_f.item_id = dup_self.id \
         JOIN source_objects dup_o ON dup_o.id = dup_f.source_object_id \
         JOIN source_objects dup_o2 ON dup_o2.content_fingerprint = dup_o.content_fingerprint AND dup_o2.id <> dup_o.id \
         JOIN media_files dup_f2 ON dup_f2.source_object_id = dup_o2.id \
         JOIN media_items dup_other ON dup_other.id = dup_f2.item_id \
         LEFT JOIN library_sources own_source ON own_source.library_id = dup_self.library_id AND own_source.source_id = dup_o.source_id \
         LEFT JOIN library_sources other_source ON other_source.library_id = dup_other.library_id AND other_source.source_id = dup_o2.source_id \
         WHERE dup_self.id = {item_col} AND dup_self.item_kind = 'track' \
         AND dup_o.content_fingerprint <> '' AND dup_other.id <> dup_self.id \
         AND dup_f.role IN ('primary', 'version') AND dup_f2.role IN ('primary', 'version') \
         AND dup_other.item_kind = 'track' AND dup_other.library_id = dup_self.library_id \
         AND (other_source.source_id IS NULL, dup_o2.is_missing, dup_other.id) \
           < (own_source.source_id IS NULL, dup_o.is_missing, dup_self.id) \
         AND dup_other.duration_ms IS NOT DISTINCT FROM dup_self.duration_ms \
         AND lower(btrim(dup_other.title)) = lower(btrim(dup_self.title)) AND {})",
        rating_predicate("dup_other.id", rank_param)
    )
}

impl ContentRestrictions {
    /// `(rank ceiling, allow_unrated)` for [`visibility_predicate`].
    pub fn sql_binds(&self) -> (Option<i32>, bool) {
        (self.max_rank(), self.allow_unrated)
    }
}

pub async fn sql_rating_rank(pool: &PgPool, rating: Option<&str>) -> Result<i32> {
    sqlx::query_scalar::<_, i32>("SELECT prism_rating_rank($1)")
        .bind(rating)
        .fetch_one(pool)
        .await
        .map_err(db_err("sql_rating_rank"))
}
