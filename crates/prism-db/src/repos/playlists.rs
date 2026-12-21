//! Manual / smart / collaborative playlists, per-user ratings & favourites, and play history + stats.

use chrono::{DateTime, Utc};
use prism_core::{PrismError, Result};
use sqlx::{FromRow, PgPool};
use uuid::Uuid;

use super::db_err;
use super::profiles::{rating_predicate, ContentRestrictions, ProfileScope};

#[derive(Debug, Clone, FromRow)]
pub struct PlaylistRow {
    pub id: Uuid,
    pub owner_user_id: Uuid,
    pub name: String,
    pub description: Option<String>,
    pub kind: String,
    pub visibility: String,
    pub smart_rules: Option<serde_json::Value>,
    pub smart_sort: Option<String>,
    pub smart_limit: Option<i32>,
    pub cover_artifact_id: Option<Uuid>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, FromRow)]
pub struct PlaylistEntryRow {
    pub id: Uuid,
    pub playlist_id: Uuid,
    pub item_id: Uuid,
    pub position: i32,
    pub added_by_user_id: Option<Uuid>,
    pub added_at: DateTime<Utc>,
}

#[derive(Debug, Clone, FromRow)]
pub struct PlaylistCollaboratorRow {
    pub playlist_id: Uuid,
    pub user_id: Uuid,
    pub can_edit: bool,
    pub added_at: DateTime<Utc>,
    pub username: String,
    pub display_name: String,
}

#[derive(Debug, Clone, FromRow)]
pub struct PlayHistoryRow {
    pub id: Uuid,
    pub user_id: Uuid,
    pub profile_id: Option<Uuid>,
    pub item_id: Uuid,
    pub item_kind: String,
    pub context: String,
    pub started_at: DateTime<Utc>,
    pub ended_at: DateTime<Utc>,
    pub played_ms: i64,
    pub pages_read: i32,
    pub completed: bool,
}

#[derive(Debug, Clone, FromRow)]
pub struct TopEntryRow {
    pub key: String,
    pub item_id: Option<Uuid>,
    pub play_count: i64,
    pub played_ms: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaylistAccess {
    None,
    View,
    Edit,
    Owner,
}

impl PlaylistAccess {
    pub fn can_view(self) -> bool {
        self != Self::None
    }
    pub fn can_edit(self) -> bool {
        matches!(self, Self::Edit | Self::Owner)
    }
}

const PLAYLIST_COLS: &str =
    "id, owner_user_id, name, description, kind, visibility, smart_rules, smart_sort, \
    smart_limit, cover_artifact_id, created_at, updated_at";

#[allow(clippy::too_many_arguments)]
pub async fn create_playlist(
    pool: &PgPool,
    owner_user_id: Uuid,
    name: &str,
    description: Option<&str>,
    kind: &str,
    visibility: &str,
    smart_rules: Option<&serde_json::Value>,
    smart_sort: Option<&str>,
    smart_limit: Option<i32>,
) -> Result<PlaylistRow> {
    sqlx::query_as::<_, PlaylistRow>(&format!(
        "INSERT INTO playlists (id, owner_user_id, name, description, kind, visibility, smart_rules, smart_sort, smart_limit)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9) RETURNING {PLAYLIST_COLS}"
    ))
    .bind(prism_core::new_id())
    .bind(owner_user_id)
    .bind(name.trim())
    .bind(description)
    .bind(kind)
    .bind(visibility)
    .bind(smart_rules)
    .bind(smart_sort)
    .bind(smart_limit)
    .fetch_one(pool)
    .await
    .map_err(db_err("create_playlist"))
}

#[allow(clippy::too_many_arguments)]
pub async fn update_playlist(
    pool: &PgPool,
    playlist_id: Uuid,
    name: &str,
    description: Option<&str>,
    visibility: &str,
    smart_rules: Option<&serde_json::Value>,
    smart_sort: Option<&str>,
    smart_limit: Option<i32>,
) -> Result<PlaylistRow> {
    sqlx::query_as::<_, PlaylistRow>(&format!(
        "UPDATE playlists SET name = $2, description = $3, visibility = $4,
             smart_rules = CASE WHEN kind = 'smart' THEN COALESCE($5, smart_rules) ELSE NULL END,
             smart_sort = $6, smart_limit = $7, updated_at = NOW()
         WHERE id = $1 RETURNING {PLAYLIST_COLS}"
    ))
    .bind(playlist_id)
    .bind(name.trim())
    .bind(description)
    .bind(visibility)
    .bind(smart_rules)
    .bind(smart_sort)
    .bind(smart_limit)
    .fetch_optional(pool)
    .await
    .map_err(db_err("update_playlist"))?
    .ok_or_else(|| PrismError::NotFound(format!("playlist {playlist_id}")))
}

pub async fn get_playlist(pool: &PgPool, playlist_id: Uuid) -> Result<Option<PlaylistRow>> {
    sqlx::query_as::<_, PlaylistRow>(&format!(
        "SELECT {PLAYLIST_COLS} FROM playlists WHERE id = $1"
    ))
    .bind(playlist_id)
    .fetch_optional(pool)
    .await
    .map_err(db_err("get_playlist"))
}

pub async fn delete_playlist(pool: &PgPool, playlist_id: Uuid) -> Result<()> {
    sqlx::query("DELETE FROM playlists WHERE id = $1")
        .bind(playlist_id)
        .execute(pool)
        .await
        .map_err(db_err("delete_playlist"))?;
    Ok(())
}

pub(super) fn visible_playlist_predicate(user_param: usize) -> String {
    format!(
        "(p.owner_user_id = ${user_param} OR p.visibility = 'public'
          OR EXISTS (SELECT 1 FROM playlist_collaborators c WHERE c.playlist_id = p.id AND c.user_id = ${user_param}))"
    )
}

pub async fn visible_playlist(
    pool: &PgPool,
    user_id: Uuid,
    playlist_id: Uuid,
) -> Result<Option<PlaylistRow>> {
    sqlx::query_as::<_, PlaylistRow>(&format!(
        "SELECT {PLAYLIST_COLS} FROM playlists p WHERE p.id = $2 AND {}",
        visible_playlist_predicate(1)
    ))
    .bind(user_id)
    .bind(playlist_id)
    .fetch_optional(pool)
    .await
    .map_err(db_err("visible_playlist"))
}

/// Playlists the user owns, collaborates on, or that are public on this worker.
pub async fn list_playlists_for_user(pool: &PgPool, user_id: Uuid) -> Result<Vec<PlaylistRow>> {
    sqlx::query_as::<_, PlaylistRow>(&format!(
        "SELECT {PLAYLIST_COLS} FROM playlists p WHERE {}
         ORDER BY (p.owner_user_id = $1) DESC, p.updated_at DESC",
        visible_playlist_predicate(1)
    ))
    .bind(user_id)
    .fetch_all(pool)
    .await
    .map_err(db_err("list_playlists_for_user"))
}

pub async fn playlist_access(
    pool: &PgPool,
    playlist_id: Uuid,
    user_id: Uuid,
) -> Result<PlaylistAccess> {
    let row: Option<(Uuid, String, Option<bool>)> = sqlx::query_as(
        "SELECT p.owner_user_id, p.visibility, c.can_edit
         FROM playlists p LEFT JOIN playlist_collaborators c ON c.playlist_id = p.id AND c.user_id = $2
         WHERE p.id = $1",
    )
    .bind(playlist_id)
    .bind(user_id)
    .fetch_optional(pool)
    .await
    .map_err(db_err("playlist_access"))?;
    Ok(match row {
        None => PlaylistAccess::None,
        Some((owner, _, _)) if owner == user_id => PlaylistAccess::Owner,
        Some((_, _, Some(true))) => PlaylistAccess::Edit,
        Some((_, _, Some(false))) => PlaylistAccess::View,
        Some((_, vis, None)) if vis == "public" => PlaylistAccess::View,
        Some(_) => PlaylistAccess::None,
    })
}

/// Appends items to the end of a manual playlist (in the given order).
pub async fn append_items(
    pool: &PgPool,
    playlist_id: Uuid,
    item_ids: &[Uuid],
    added_by: Uuid,
) -> Result<Vec<PlaylistEntryRow>> {
    let mut tx = pool.begin().await.map_err(db_err("append_items"))?;
    // Serialize concurrent appends from collaborators on the same playlist.
    let kind: Option<String> =
        sqlx::query_scalar("SELECT kind FROM playlists WHERE id = $1 FOR UPDATE")
            .bind(playlist_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_err("append_items"))?;
    match kind.as_deref() {
        None => return Err(PrismError::NotFound(format!("playlist {playlist_id}"))),
        Some("smart") => {
            return Err(PrismError::BadRequest(
                "smart playlists are rule-based; items cannot be added".into(),
            ))
        }
        _ => {}
    }
    let mut next: i32 = sqlx::query_scalar(
        "SELECT COALESCE(MAX(position) + 1, 0) FROM playlist_items WHERE playlist_id = $1",
    )
    .bind(playlist_id)
    .fetch_one(&mut *tx)
    .await
    .map_err(db_err("append_items"))?;
    let mut out = Vec::with_capacity(item_ids.len());
    for item_id in item_ids {
        let row = sqlx::query_as::<_, PlaylistEntryRow>(
            "INSERT INTO playlist_items (id, playlist_id, item_id, position, added_by_user_id)
             VALUES ($1, $2, $3, $4, $5)
             RETURNING id, playlist_id, item_id, position, added_by_user_id, added_at",
        )
        .bind(prism_core::new_id())
        .bind(playlist_id)
        .bind(item_id)
        .bind(next)
        .bind(added_by)
        .fetch_one(&mut *tx)
        .await
        .map_err(db_err("append_items"))?;
        next += 1;
        out.push(row);
    }
    sqlx::query("UPDATE playlists SET updated_at = NOW() WHERE id = $1")
        .bind(playlist_id)
        .execute(&mut *tx)
        .await
        .map_err(db_err("append_items"))?;
    tx.commit().await.map_err(db_err("append_items"))?;
    Ok(out)
}

pub async fn remove_entry(
    pool: &PgPool,
    playlist_id: Uuid,
    entry_id: Uuid,
    libraries: &[Uuid],
    restrictions: &ContentRestrictions,
) -> Result<()> {
    let (rank, unrated) = restrictions.sql_binds();
    let res = sqlx::query(&format!(
        "DELETE FROM playlist_items pi USING media_items item
         WHERE pi.playlist_id = $1 AND pi.id = $2 AND item.id = pi.item_id
           AND item.library_id = ANY($3) AND {}",
        rating_predicate("item.id", 4)
    ))
    .bind(playlist_id)
    .bind(entry_id)
    .bind(libraries)
    .bind(rank)
    .bind(unrated)
    .execute(pool)
    .await
    .map_err(db_err("remove_entry"))?;
    if res.rows_affected() == 0 {
        return Err(PrismError::NotFound(format!("playlist entry {entry_id}")));
    }
    Ok(())
}

/// Reorder the viewer's entries within their existing slots, leaving hidden entries in place.
pub async fn reorder_entries(
    pool: &PgPool,
    playlist_id: Uuid,
    entry_ids: &[Uuid],
    libraries: &[Uuid],
    restrictions: &ContentRestrictions,
) -> Result<()> {
    let mut tx = pool.begin().await.map_err(db_err("reorder_entries"))?;
    sqlx::query("SELECT id FROM playlists WHERE id = $1 FOR UPDATE")
        .bind(playlist_id)
        .execute(&mut *tx)
        .await
        .map_err(db_err("reorder_entries"))?;
    let (rank, unrated) = restrictions.sql_binds();
    let slots: Vec<(Uuid, i32)> = sqlx::query_as(&format!(
        "SELECT pi.id, pi.position FROM playlist_items pi JOIN media_items item ON item.id = pi.item_id
         WHERE pi.playlist_id = $1 AND item.library_id = ANY($2) AND {}
         ORDER BY pi.position, pi.added_at FOR UPDATE OF pi",
        rating_predicate("item.id", 3)
    ))
    .bind(playlist_id)
    .bind(libraries)
    .bind(rank)
    .bind(unrated)
    .fetch_all(&mut *tx)
    .await
    .map_err(db_err("reorder_entries"))?;
    let mut current: Vec<_> = slots.iter().map(|(id, _)| *id).collect();
    let mut wanted = entry_ids.to_vec();
    current.sort();
    wanted.sort();
    if current != wanted {
        return Err(PrismError::BadRequest(
            "reorder must list every visible playlist entry exactly once".into(),
        ));
    }
    let positions: Vec<_> = slots.into_iter().map(|(_, position)| position).collect();
    sqlx::query(
        "UPDATE playlist_items pi SET position = slot.position
         FROM UNNEST($2::uuid[], $3::int[]) AS slot(id, position)
         WHERE pi.playlist_id = $1 AND pi.id = slot.id AND pi.position <> slot.position",
    )
    .bind(playlist_id)
    .bind(entry_ids)
    .bind(positions)
    .execute(&mut *tx)
    .await
    .map_err(db_err("reorder_entries"))?;
    sqlx::query("UPDATE playlists SET updated_at = NOW() WHERE id = $1")
        .bind(playlist_id)
        .execute(&mut *tx)
        .await
        .map_err(db_err("reorder_entries"))?;
    tx.commit().await.map_err(db_err("reorder_entries"))
}

pub async fn list_entries(pool: &PgPool, playlist_id: Uuid) -> Result<Vec<PlaylistEntryRow>> {
    sqlx::query_as::<_, PlaylistEntryRow>(
        "SELECT id, playlist_id, item_id, position, added_by_user_id, added_at
         FROM playlist_items WHERE playlist_id = $1 ORDER BY position, added_at",
    )
    .bind(playlist_id)
    .fetch_all(pool)
    .await
    .map_err(db_err("list_entries"))
}

pub async fn set_collaborator(
    pool: &PgPool,
    playlist_id: Uuid,
    user_id: Uuid,
    can_edit: bool,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO playlist_collaborators (playlist_id, user_id, can_edit) VALUES ($1, $2, $3)
         ON CONFLICT (playlist_id, user_id) DO UPDATE SET can_edit = EXCLUDED.can_edit",
    )
    .bind(playlist_id)
    .bind(user_id)
    .bind(can_edit)
    .execute(pool)
    .await
    .map_err(db_err("set_collaborator"))?;
    Ok(())
}

pub async fn remove_collaborator(pool: &PgPool, playlist_id: Uuid, user_id: Uuid) -> Result<()> {
    sqlx::query("DELETE FROM playlist_collaborators WHERE playlist_id = $1 AND user_id = $2")
        .bind(playlist_id)
        .bind(user_id)
        .execute(pool)
        .await
        .map_err(db_err("remove_collaborator"))?;
    Ok(())
}

pub async fn list_collaborators(
    pool: &PgPool,
    playlist_id: Uuid,
) -> Result<Vec<PlaylistCollaboratorRow>> {
    sqlx::query_as::<_, PlaylistCollaboratorRow>(
        "SELECT c.playlist_id, c.user_id, c.can_edit, c.added_at, u.username, u.display_name
         FROM playlist_collaborators c JOIN users u ON u.id = c.user_id
         WHERE c.playlist_id = $1 ORDER BY c.added_at",
    )
    .bind(playlist_id)
    .fetch_all(pool)
    .await
    .map_err(db_err("list_collaborators"))
}

// ---- Ratings & favourites ----------------------------------------------------------------------

pub async fn set_item_rating(
    pool: &PgPool,
    scope: ProfileScope,
    item_id: Uuid,
    rating: Option<i16>,
    favorite: Option<bool>,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO user_item_ratings (user_id, profile_id, item_id, rating, favorite)
         VALUES ($1, $5, $2, $3, COALESCE($4, FALSE))
         ON CONFLICT (profile_key, item_id) DO UPDATE
            SET rating = COALESCE($3, user_item_ratings.rating),
                favorite = COALESCE($4, user_item_ratings.favorite),
                updated_at = NOW()",
    )
    .bind(scope.user_id)
    .bind(item_id)
    .bind(rating)
    .bind(favorite)
    .bind(scope.profile_id)
    .execute(pool)
    .await
    .map_err(db_err("set_item_rating"))?;
    Ok(())
}

pub async fn get_item_rating(
    pool: &PgPool,
    scope: ProfileScope,
    item_id: Uuid,
) -> Result<Option<(Option<i16>, bool)>> {
    sqlx::query_as(
        "SELECT rating, favorite FROM user_item_ratings WHERE profile_key = $1 AND item_id = $2",
    )
    .bind(scope.key())
    .bind(item_id)
    .fetch_optional(pool)
    .await
    .map_err(db_err("get_item_rating"))
}

// ---- Play history & stats ---------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
pub async fn record_play(
    pool: &PgPool,
    user_id: Uuid,
    profile_id: Option<Uuid>,
    item_id: Uuid,
    item_kind: &str,
    context: &str,
    started_at: DateTime<Utc>,
    played_ms: i64,
    pages_read: i32,
    completed: bool,
) -> Result<PlayHistoryRow> {
    sqlx::query_as::<_, PlayHistoryRow>(
        "INSERT INTO play_history (id, user_id, profile_id, item_id, item_kind, context, started_at, ended_at, played_ms, pages_read, completed)
         VALUES ($1, $2, $3, $4, $5, $6, $7, NOW(), $8, $9, $10)
         RETURNING id, user_id, profile_id, item_id, item_kind, context, started_at, ended_at, played_ms, pages_read, completed",
    )
    .bind(prism_core::new_id())
    .bind(user_id)
    .bind(profile_id)
    .bind(item_id)
    .bind(item_kind)
    .bind(context)
    .bind(started_at)
    .bind(played_ms.max(0))
    .bind(pages_read.max(0))
    .bind(completed)
    .fetch_one(pool)
    .await
    .map_err(db_err("record_play"))
}

/// Extends the user's most recent open history row for the item when it was updated within
/// `merge_window_secs` (so periodic progress pings accumulate into one listening session);
/// otherwise inserts a new row.
#[allow(clippy::too_many_arguments)]
pub async fn accumulate_play(
    pool: &PgPool,
    user_id: Uuid,
    profile_id: Option<Uuid>,
    item_id: Uuid,
    item_kind: &str,
    context: &str,
    delta_ms: i64,
    delta_pages: i32,
    completed: bool,
    merge_window_secs: i64,
) -> Result<PlayHistoryRow> {
    let updated = sqlx::query_as::<_, PlayHistoryRow>(
        "UPDATE play_history SET ended_at = NOW(), played_ms = played_ms + $4, pages_read = pages_read + $5,
             completed = completed OR $6
         WHERE id = (
             SELECT id FROM play_history
             WHERE user_id = $1 AND item_id = $2 AND profile_id IS NOT DISTINCT FROM $3
               AND ended_at > NOW() - make_interval(secs => $7)
             ORDER BY ended_at DESC LIMIT 1)
         RETURNING id, user_id, profile_id, item_id, item_kind, context, started_at, ended_at, played_ms, pages_read, completed",
    )
    .bind(user_id)
    .bind(item_id)
    .bind(profile_id)
    .bind(delta_ms.max(0))
    .bind(delta_pages.max(0))
    .bind(completed)
    .bind(merge_window_secs as f64)
    .fetch_optional(pool)
    .await
    .map_err(db_err("accumulate_play"))?;
    match updated {
        Some(row) => Ok(row),
        None => {
            record_play(
                pool,
                user_id,
                profile_id,
                item_id,
                item_kind,
                context,
                Utc::now(),
                delta_ms,
                delta_pages,
                completed,
            )
            .await
        }
    }
}

#[derive(Clone, Copy)]
pub enum HistoryAccess<'viewer> {
    Viewer {
        scope: ProfileScope,
        libraries: &'viewer [Uuid],
        restrictions: &'viewer ContentRestrictions,
    },
    AccountAudit(Uuid),
}

pub(super) fn history_sql(statement: &str) -> String {
    format!(
        "WITH history AS (
             SELECT h.*, i.title FROM play_history h JOIN media_items i ON i.id = h.item_id
             WHERE h.user_id = $1 AND ($2::uuid IS NULL OR h.profile_id = $2)
               AND ($3::uuid[] IS NULL OR i.library_id = ANY($3)) AND {}
         ) {statement}",
        rating_predicate("i.id", 4)
    )
}

impl<'viewer> HistoryAccess<'viewer> {
    pub(super) fn query<'sql, Row>(
        self,
        sql: &'sql str,
    ) -> sqlx::query::QueryAs<'sql, sqlx::Postgres, Row, sqlx::postgres::PgArguments>
    where
        'viewer: 'sql,
        Row: for<'row> FromRow<'row, sqlx::postgres::PgRow>,
    {
        let (scope, libraries, limits) = match self {
            Self::Viewer {
                scope,
                libraries,
                restrictions,
            } => (scope, Some(libraries), restrictions.sql_binds()),
            Self::AccountAudit(user_id) => (ProfileScope::main(user_id), None, (None, true)),
        };
        sqlx::query_as(sql)
            .bind(scope.user_id)
            .bind(scope.profile_id)
            .bind(libraries)
            .bind(limits.0)
            .bind(limits.1)
    }
}

pub async fn list_history(
    pool: &PgPool,
    access: HistoryAccess<'_>,
    kinds: &[String],
    limit: i64,
) -> Result<Vec<PlayHistoryRow>> {
    access
        .query(&history_sql(
            "SELECT * FROM history WHERE cardinality($6::text[]) = 0 OR item_kind = ANY($6)
         ORDER BY started_at DESC, id DESC LIMIT $7",
        ))
        .bind(kinds)
        .bind(limit)
        .fetch_all(pool)
        .await
        .map_err(db_err("list_history"))
}

/// Plays, video and audio time, pages, finished titles and the last play since `since`.
#[allow(clippy::type_complexity)]
pub async fn usage_since(
    pool: &PgPool,
    access: HistoryAccess<'_>,
    since: DateTime<Utc>,
) -> Result<(i64, i64, i64, i64, i64, Option<DateTime<Utc>>)> {
    access.query(&history_sql(
        "SELECT COUNT(*)::BIGINT,
                COALESCE(SUM(played_ms) FILTER (WHERE item_kind IN ('movie','episode','unclassified_video')), 0)::BIGINT,
                COALESCE(SUM(played_ms) FILTER (WHERE item_kind IN ('track','audiobook','podcast_episode','unclassified_audio')), 0)::BIGINT,
                COALESCE(SUM(pages_read), 0)::BIGINT,
                COUNT(DISTINCT item_id) FILTER (WHERE completed),
                MAX(ended_at)
         FROM history WHERE started_at >= $6",
    ))
    .bind(since)
    .fetch_one(pool)
    .await
    .map_err(db_err("usage_since"))
}

pub async fn listening_since(
    pool: &PgPool,
    access: HistoryAccess<'_>,
    since: DateTime<Utc>,
) -> Result<(i64, i64)> {
    access.query(&history_sql(
        "SELECT COALESCE(SUM(played_ms), 0)::BIGINT, COUNT(*) FILTER (WHERE item_kind = 'track')
         FROM history WHERE started_at >= $6 AND item_kind IN ('track','audiobook','podcast_episode')",
    ))
    .bind(since)
    .fetch_one(pool)
    .await
    .map_err(db_err("listening_since"))
}

/// Top tracks (by item) for a user since `since`.
pub async fn top_tracks(
    pool: &PgPool,
    access: HistoryAccess<'_>,
    since: DateTime<Utc>,
    limit: i64,
) -> Result<Vec<TopEntryRow>> {
    access.query(&history_sql(
        "SELECT title AS key, item_id, COUNT(*) AS play_count, SUM(played_ms)::BIGINT AS played_ms
         FROM history WHERE started_at >= $6 AND item_kind = 'track'
         GROUP BY item_id, title ORDER BY play_count DESC, played_ms DESC, title, item_id LIMIT $7",
    ))
    .bind(since)
    .bind(limit)
    .fetch_all(pool)
    .await
    .map_err(db_err("top_tracks"))
}

/// Top artists for a user since `since` (music tracks only).
pub async fn top_artists(
    pool: &PgPool,
    access: HistoryAccess<'_>,
    since: DateTime<Utc>,
    limit: i64,
) -> Result<Vec<TopEntryRow>> {
    access.query(&history_sql(
        "SELECT COALESCE(NULLIF(t.artist_name, ''), NULLIF(t.album_artist, ''), 'Unknown Artist') AS key,
                NULL::UUID AS item_id, COUNT(*)::BIGINT AS play_count, COALESCE(SUM(h.played_ms), 0)::BIGINT AS played_ms
         FROM history h JOIN music_track_details t ON t.item_id = h.item_id
         WHERE h.started_at >= $6 AND h.item_kind = 'track'
         GROUP BY 1 ORDER BY play_count DESC, played_ms DESC, key LIMIT $7",
    ))
    .bind(since)
    .bind(limit)
    .fetch_all(pool)
    .await
    .map_err(db_err("top_artists"))
}

pub enum PlaylistItems<'items> {
    Manual(Uuid),
    Smart(&'items [Uuid]),
}

pub async fn playlist_summary(
    pool: &PgPool,
    items: PlaylistItems<'_>,
    libraries: &[Uuid],
    restrictions: &ContentRestrictions,
) -> Result<(i64, i64, Vec<Uuid>)> {
    let (rank, unrated) = restrictions.sql_binds();
    let entries = match items {
        PlaylistItems::Manual(_) => {
            "SELECT item_id, position FROM playlist_items WHERE playlist_id = $1"
        }
        PlaylistItems::Smart(_) => "SELECT * FROM UNNEST($1::uuid[]) WITH ORDINALITY",
    };
    let sql = format!(
        "WITH visible AS (
             SELECT entry.position, item.duration_ms,
                    COALESCE(item.poster_artifact_id, parent.poster_artifact_id) AS cover
             FROM ({entries}) entry(item_id, position)
             JOIN media_items item ON item.id = entry.item_id
             LEFT JOIN media_items parent ON parent.id = item.parent_id
               AND parent.library_id = ANY($2) AND {parent_allowed}
             WHERE item.library_id = ANY($2) AND {item_allowed}
         )
         SELECT COUNT(*), COALESCE(SUM(duration_ms), 0)::bigint,
                ARRAY(SELECT cover FROM visible WHERE cover IS NOT NULL
                      GROUP BY cover ORDER BY MIN(position) LIMIT 4)
         FROM visible",
        parent_allowed = rating_predicate("parent.id", 3),
        item_allowed = rating_predicate("item.id", 3),
    );
    let query = sqlx::query_as(&sql);
    match items {
        PlaylistItems::Manual(playlist_id) => query.bind(playlist_id),
        PlaylistItems::Smart(ids) => query.bind(ids),
    }
    .bind(libraries)
    .bind(rank)
    .bind(unrated)
    .fetch_one(pool)
    .await
    .map_err(db_err("playlist_summary"))
}
