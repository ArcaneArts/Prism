//! Offline auto-sync: devices, their rules, what they report holding, and the SQL that picks
//! the items each rule wants. The plan itself (order, budget, restrictions) is assembled in the
//! worker's `offline` module.

use chrono::{DateTime, Utc};
use prism_core::{PrismError, Result};
use sqlx::{FromRow, PgPool};
use uuid::Uuid;

use super::catalog::{episode_of, PLAYABLE};
use super::db_err;
use super::profiles::{visibility_predicate, ContentRestrictions, ProfileScope};

#[derive(Debug, Clone, FromRow)]
pub struct OfflineDeviceRow {
    pub user_id: Uuid,
    pub device_id: String,
    pub profile_id: Option<Uuid>,
    pub device_name: String,
    pub platform: String,
    pub budget_bytes: Option<i64>,
    pub reported_at: Option<DateTime<Utc>>,
    pub held_files: i64,
    pub held_bytes: i64,
}

const DEVICE_COLS: &str = "d.user_id, d.device_id, d.profile_id, d.device_name, d.platform, d.budget_bytes, \
    d.reported_at, \
    (SELECT COUNT(*) FROM offline_device_files f WHERE f.user_id = d.user_id AND f.device_id = d.device_id) AS held_files, \
    (SELECT COALESCE(SUM(f.bytes), 0)::BIGINT FROM offline_device_files f WHERE f.user_id = d.user_id AND f.device_id = d.device_id) AS held_bytes";

#[derive(Debug, Clone, FromRow)]
pub struct OfflineRuleRow {
    pub id: Uuid,
    pub user_id: Uuid,
    pub device_id: String,
    pub kind: String,
    pub target_id: Option<Uuid>,
    pub item_count: i32,
    pub enabled: bool,
    pub position: i32,
}

const RULE_COLS: &str = "id, user_id, device_id, kind, target_id, item_count, enabled, position";

pub async fn list_devices(pool: &PgPool, user_id: Uuid) -> Result<Vec<OfflineDeviceRow>> {
    sqlx::query_as::<_, OfflineDeviceRow>(&format!(
        "SELECT {DEVICE_COLS} FROM offline_devices d WHERE d.user_id = $1 ORDER BY d.created_at"
    ))
    .bind(user_id)
    .fetch_all(pool)
    .await
    .map_err(db_err("list_offline_devices"))
}

pub async fn get_device(
    pool: &PgPool,
    user_id: Uuid,
    device_id: &str,
) -> Result<Option<OfflineDeviceRow>> {
    sqlx::query_as::<_, OfflineDeviceRow>(&format!(
        "SELECT {DEVICE_COLS} FROM offline_devices d WHERE d.user_id = $1 AND d.device_id = $2"
    ))
    .bind(user_id)
    .bind(device_id)
    .fetch_optional(pool)
    .await
    .map_err(db_err("get_offline_device"))
}

/// Creates or updates a device. The profile is set when the device is first registered and kept
/// after, so a kid's tablet stays limited even when a parent edits its rules.
pub async fn upsert_device(
    pool: &PgPool,
    user_id: Uuid,
    device_id: &str,
    profile_id: Option<Uuid>,
    device_name: &str,
    platform: &str,
    budget_bytes: Option<i64>,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO offline_devices (user_id, device_id, profile_id, device_name, platform, budget_bytes)
         VALUES ($1, $2, $3, $4, $5, $6)
         ON CONFLICT (user_id, device_id) DO UPDATE
         SET device_name = EXCLUDED.device_name, platform = EXCLUDED.platform, budget_bytes = EXCLUDED.budget_bytes",
    )
    .bind(user_id)
    .bind(device_id)
    .bind(profile_id)
    .bind(device_name)
    .bind(platform)
    .bind(budget_bytes)
    .execute(pool)
    .await
    .map_err(db_err("upsert_offline_device"))?;
    Ok(())
}

pub async fn delete_device(pool: &PgPool, user_id: Uuid, device_id: &str) -> Result<bool> {
    let done = sqlx::query("DELETE FROM offline_devices WHERE user_id = $1 AND device_id = $2")
        .bind(user_id)
        .bind(device_id)
        .execute(pool)
        .await
        .map_err(db_err("delete_offline_device"))?;
    Ok(done.rows_affected() > 0)
}

pub async fn list_rules(
    pool: &PgPool,
    user_id: Uuid,
    device_id: &str,
) -> Result<Vec<OfflineRuleRow>> {
    sqlx::query_as::<_, OfflineRuleRow>(&format!(
        "SELECT {RULE_COLS} FROM offline_rules WHERE user_id = $1 AND device_id = $2 ORDER BY position, created_at"
    ))
    .bind(user_id)
    .bind(device_id)
    .fetch_all(pool)
    .await
    .map_err(db_err("list_offline_rules"))
}

pub async fn get_rule(
    pool: &PgPool,
    user_id: Uuid,
    rule_id: Uuid,
) -> Result<Option<OfflineRuleRow>> {
    sqlx::query_as::<_, OfflineRuleRow>(&format!(
        "SELECT {RULE_COLS} FROM offline_rules WHERE user_id = $1 AND id = $2"
    ))
    .bind(user_id)
    .bind(rule_id)
    .fetch_optional(pool)
    .await
    .map_err(db_err("get_offline_rule"))
}

/// Adds a rule at the end of the device's list.
pub async fn create_rule(
    pool: &PgPool,
    user_id: Uuid,
    device_id: &str,
    kind: &str,
    target_id: Option<Uuid>,
    item_count: i32,
    enabled: bool,
) -> Result<Uuid> {
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO offline_rules (id, user_id, device_id, kind, target_id, item_count, enabled, position)
         VALUES ($1, $2, $3, $4, $5, $6, $7,
                 (SELECT COALESCE(MAX(position) + 1, 0) FROM offline_rules WHERE user_id = $2 AND device_id = $3))",
    )
    .bind(id)
    .bind(user_id)
    .bind(device_id)
    .bind(kind)
    .bind(target_id)
    .bind(item_count)
    .bind(enabled)
    .execute(pool)
    .await
    .map_err(db_err("create_offline_rule"))?;
    Ok(id)
}

pub async fn update_rule(
    pool: &PgPool,
    user_id: Uuid,
    rule_id: Uuid,
    kind: &str,
    target_id: Option<Uuid>,
    item_count: i32,
    enabled: bool,
) -> Result<()> {
    sqlx::query(
        "UPDATE offline_rules SET kind = $3, target_id = $4, item_count = $5, enabled = $6
         WHERE user_id = $1 AND id = $2",
    )
    .bind(user_id)
    .bind(rule_id)
    .bind(kind)
    .bind(target_id)
    .bind(item_count)
    .bind(enabled)
    .execute(pool)
    .await
    .map_err(db_err("update_offline_rule"))?;
    Ok(())
}

pub async fn delete_rule(pool: &PgPool, user_id: Uuid, rule_id: Uuid) -> Result<bool> {
    let done = sqlx::query("DELETE FROM offline_rules WHERE user_id = $1 AND id = $2")
        .bind(user_id)
        .bind(rule_id)
        .execute(pool)
        .await
        .map_err(db_err("delete_offline_rule"))?;
    Ok(done.rows_affected() > 0)
}

/// Replaces what the device holds with `files` (`(media_file_id, bytes)`); unknown ids are
/// dropped rather than failing the report.
pub async fn replace_held_files(
    pool: &PgPool,
    device: &OfflineDeviceRow,
    files: &[(Uuid, i64)],
    library_ids: &[Uuid],
    limits: &ContentRestrictions,
) -> Result<()> {
    let mut tx = pool.begin().await.map_err(db_err("offline_report_begin"))?;
    let updated = sqlx::query(
        "UPDATE offline_devices SET reported_at = NOW() WHERE user_id = $1 AND device_id = $2
         AND profile_id IS NOT DISTINCT FROM $3",
    )
    .bind(device.user_id)
    .bind(&device.device_id)
    .bind(device.profile_id)
    .execute(&mut *tx)
    .await
    .map_err(db_err("offline_report_touch"))?;
    if updated.rows_affected() == 0 {
        return Err(PrismError::NotFound("no such offline device".into()));
    }
    sqlx::query("DELETE FROM offline_device_files WHERE user_id = $1 AND device_id = $2")
        .bind(device.user_id)
        .bind(&device.device_id)
        .execute(&mut *tx)
        .await
        .map_err(db_err("offline_report_clear"))?;
    let ids: Vec<Uuid> = files.iter().map(|f| f.0).collect();
    let bytes: Vec<i64> = files.iter().map(|f| f.1.max(0)).collect();
    let (rank, unrated) = limits.sql_binds();
    sqlx::query(&format!(
        "INSERT INTO offline_device_files (user_id, device_id, media_file_id, bytes)
         SELECT $1, $2, f.id, f.bytes FROM UNNEST($3::uuid[], $4::bigint[]) AS f(id, bytes)
         JOIN attached_media_files mf ON mf.id = f.id
         WHERE mf.library_id = ANY($5) AND mf.role IN ('primary', 'version', 'audiobook_part') AND {}
         ON CONFLICT DO NOTHING",
        visibility_predicate("mf.item_id", 6)
    ))
    .bind(device.user_id)
    .bind(&device.device_id)
    .bind(&ids)
    .bind(&bytes)
    .bind(library_ids)
    .bind(rank)
    .bind(unrated)
    .execute(&mut *tx)
    .await
    .map_err(db_err("offline_report_insert"))?;
    tx.commit().await.map_err(db_err("offline_report_commit"))?;
    Ok(())
}

/// An item a rule wants, before restrictions and the budget are applied.
#[derive(Debug, Clone, FromRow)]
pub struct CandidateRow {
    pub item_id: Uuid,
    pub title: String,
    pub subtitle: Option<String>,
    pub item_kind: String,
    /// The item passes both profile limits in a library the user can download from.
    pub allowed: bool,
}

/// `SELECT` columns plus the `allowed` flag for `mi`; restrictions bind at `$2..$5`, the user's
/// libraries at `$1`.
fn candidate_cols(subtitle: &str) -> String {
    format!(
        "mi.id AS item_id, mi.title, {subtitle} AS subtitle, mi.item_kind, \
         ({} AND {}) AS allowed",
        visibility_predicate("mi.id", 2),
        visibility_predicate("mi.id", 4)
    )
}

/// What each rule kind selects. `$6` is the user, `$7` the target (or NULL), `$8` the count, `$9`
/// the profile key whose progress counts.
fn rule_sql(kind: &str) -> Option<String> {
    let sql = match kind {
        // The next unfinished episodes of each show in progress (most recently watched first), or of
        // the target show. They start where Up Next does: at the episode watched last if it isn't
        // finished, else after it. Never a special, or an episode whose file is gone.
        "next_episodes" => format!(
            "WITH shows AS (
                 SELECT show.id, MAX(pp.last_played_at) AS last_played
                 FROM media_items show
                 JOIN media_items e ON e.item_kind = 'episode' AND {of_show}
                 LEFT JOIN playback_progress pp ON pp.item_id = e.id AND pp.profile_key = $9
                 WHERE show.item_kind = 'series' AND show.library_id = ANY($1) AND e.library_id = show.library_id
                   AND (show.id = $7 OR ($7::uuid IS NULL AND pp.item_id IS NOT NULL))
                 GROUP BY show.id
             ),
             eps AS (
                 SELECT e.id, e.sort_title, show.id AS show_id, show.last_played,
                        ed.season_number AS season, ed.episode_number AS number,
                        COALESCE(pp.completed, FALSE) AS done, COALESCE(pp.position_ms, 0) > 0 AS started,
                        pp.last_played_at
                 FROM shows show
                 JOIN media_items e ON e.item_kind = 'episode' AND {of_show}
                 JOIN episode_details ed ON ed.item_id = e.id
                 LEFT JOIN playback_progress pp ON pp.item_id = e.id AND pp.profile_key = $9
                 WHERE e.library_id = ANY($1) AND ed.season_number > 0
             ),
             place AS (
                 SELECT DISTINCT ON (show_id) show_id, season, number FROM eps WHERE done OR started
                 ORDER BY show_id, last_played_at DESC, season DESC, number DESC
             ),
             next AS (
                 SELECT e.id, e.show_id, e.last_played,
                        ROW_NUMBER() OVER (PARTITION BY e.show_id ORDER BY e.season, e.number, e.sort_title) AS n
                 FROM eps e LEFT JOIN place ON place.show_id = e.show_id
                 WHERE NOT e.done AND {PLAYABLE}
                   AND (place.show_id IS NULL OR (e.season, e.number) >= (place.season, place.number))
             )
             SELECT {} FROM next JOIN media_items mi ON mi.id = next.id
             JOIN media_items show ON show.id = next.show_id
             LEFT JOIN episode_details ed ON ed.item_id = mi.id
             WHERE next.n <= $8
             ORDER BY next.last_played DESC NULLS LAST, next.show_id, next.n",
            candidate_cols("show.title || COALESCE(' · S' || ed.season_number || 'E' || ed.episode_number, '')"),
            of_show = episode_of("show.id"),
        ),
        // Audiobooks in progress, most recent first (or the target book).
        "audiobook_in_progress" => format!(
            "SELECT {} FROM media_items mi
             LEFT JOIN playback_progress pp ON pp.item_id = mi.id AND pp.profile_key = $9
             WHERE mi.item_kind = 'audiobook' AND mi.library_id = ANY($1)
               AND (mi.id = $7 OR ($7::uuid IS NULL AND pp.item_id IS NOT NULL AND NOT pp.completed
                    AND (pp.position_ms > 0 OR pp.percent_complete > 0)))
             ORDER BY pp.last_played_at DESC NULLS LAST, mi.sort_title
             LIMIT $8",
            candidate_cols("NULL::text")
        ),
        // A manual playlist's entries in order (smart playlists are evaluated in the worker).
        "playlist" => format!(
            "SELECT {} FROM playlist_items pi JOIN media_items mi ON mi.id = pi.item_id
             JOIN playlists p ON p.id = pi.playlist_id
             WHERE pi.playlist_id = $7 AND mi.library_id = ANY($1) AND {}
             ORDER BY pi.position, pi.added_at
             LIMIT $8",
            candidate_cols("NULL::text"),
            super::playlists::visible_playlist_predicate(6)
        ),
        // The newest episodes of each podcast the user has played (or of the target show).
        "podcast_latest" => format!(
            "WITH shows AS (
                 SELECT DISTINCT s.id FROM media_items s
                 JOIN media_items e ON e.parent_id = s.id AND e.item_kind = 'podcast_episode'
                 LEFT JOIN playback_progress pp ON pp.item_id = e.id AND pp.profile_key = $9
                 WHERE s.item_kind = 'podcast_show' AND s.library_id = ANY($1) AND e.library_id = s.library_id
                   AND (s.id = $7 OR ($7::uuid IS NULL AND pp.item_id IS NOT NULL))
             ),
             eps AS (
                 SELECT e.id, s.id AS show_id,
                        ROW_NUMBER() OVER (PARTITION BY s.id ORDER BY pd.published_at DESC NULLS LAST, e.added_at DESC) AS n
                 FROM shows s JOIN media_items e ON e.parent_id = s.id AND e.item_kind = 'podcast_episode'
                 LEFT JOIN podcast_episode_details pd ON pd.item_id = e.id
                 WHERE e.library_id = ANY($1)
             )
             SELECT {} FROM eps JOIN media_items mi ON mi.id = eps.id
             JOIN media_items show ON show.id = eps.show_id
             WHERE eps.n <= $8
             ORDER BY show.sort_title, eps.n",
            candidate_cols("show.title")
        ),
        // A bookshelf's books in shelf order.
        "bookshelf" => format!(
            "SELECT {} FROM bookshelf_items bi
             JOIN bookshelves b ON b.id = bi.bookshelf_id AND b.user_id = $6 AND b.profile_key = $9
             JOIN media_items mi ON mi.id = bi.item_id
             LEFT JOIN ebook_details eb ON eb.item_id = mi.id
             WHERE bi.bookshelf_id = $7 AND mi.library_id = ANY($1)
             ORDER BY bi.position, bi.added_at
             LIMIT $8",
            candidate_cols("eb.author")
        ),
        _ => return None,
    };
    Some(sql)
}

/// The items one rule wants, in its order, each flagged with whether this device may hold it.
#[allow(clippy::too_many_arguments)]
pub async fn rule_candidates(
    pool: &PgPool,
    kind: &str,
    scope: ProfileScope,
    target_id: Option<Uuid>,
    item_count: i32,
    library_ids: &[Uuid],
    device: &ContentRestrictions,
    requester: &ContentRestrictions,
) -> Result<Vec<CandidateRow>> {
    let Some(sql) = rule_sql(kind) else {
        return Ok(Vec::new());
    };
    let (dr, du) = device.sql_binds();
    let (rr, ru) = requester.sql_binds();
    sqlx::query_as::<_, CandidateRow>(&sql)
        .bind(library_ids)
        .bind(dr)
        .bind(du)
        .bind(rr)
        .bind(ru)
        .bind(scope.user_id)
        .bind(target_id)
        .bind(i64::from(item_count.max(1)))
        .bind(scope.key())
        .fetch_all(pool)
        .await
        .map_err(db_err("offline_rule_candidates"))
}

/// The same flagging for a known list of items (smart playlists), keeping `ids` order.
pub async fn candidates_for_items(
    pool: &PgPool,
    ids: &[Uuid],
    library_ids: &[Uuid],
    device: &ContentRestrictions,
    requester: &ContentRestrictions,
) -> Result<Vec<CandidateRow>> {
    let (dr, du) = device.sql_binds();
    let (rr, ru) = requester.sql_binds();
    sqlx::query_as::<_, CandidateRow>(&format!(
        "SELECT {} FROM UNNEST($6::uuid[]) WITH ORDINALITY AS w(id, ord)
         JOIN media_items mi ON mi.id = w.id WHERE mi.library_id = ANY($1) ORDER BY w.ord",
        candidate_cols("NULL::text")
    ))
    .bind(library_ids)
    .bind(dr)
    .bind(du)
    .bind(rr)
    .bind(ru)
    .bind(ids)
    .fetch_all(pool)
    .await
    .map_err(db_err("offline_item_candidates"))
}

/// A file to download for an item.
#[derive(Debug, Clone, FromRow)]
pub struct PlanFileRow {
    pub item_id: Uuid,
    pub media_file_id: Uuid,
    pub size_bytes: i64,
    pub container: Option<String>,
    pub is_encrypted_s3: bool,
    /// Only solid comic archives need their page sizes to budget the offline ZIP.
    pub comic_pages: Option<serde_json::Value>,
}

/// The files that make up each item: every part of an audiobook, otherwise the first
/// primary version (unlabeled first). Missing files are left out.
pub async fn plan_files(pool: &PgPool, item_ids: &[Uuid]) -> Result<Vec<PlanFileRow>> {
    sqlx::query_as::<_, PlanFileRow>(
        "WITH f AS (
             SELECT item_id, id AS media_file_id, size_bytes, container, is_encrypted_s3, role, part_index,
                    ROW_NUMBER() OVER (PARTITION BY item_id ORDER BY version_label NULLS FIRST, id) AS v
             FROM attached_media_files
             WHERE item_id = ANY($1) AND NOT is_missing AND role IN ('primary', 'version', 'audiobook_part')
         )
         SELECT f.item_id, media_file_id, size_bytes, container, is_encrypted_s3, e.comic_pages FROM f
         LEFT JOIN ebook_details e ON e.item_id = f.item_id AND f.container IN ('cbr', 'cb7')
         WHERE role = 'audiobook_part'
            OR (v = 1 AND NOT EXISTS (SELECT 1 FROM f p WHERE p.item_id = f.item_id AND p.role = 'audiobook_part'))
         ORDER BY f.item_id, part_index NULLS FIRST, media_file_id",
    )
    .bind(item_ids)
    .fetch_all(pool)
    .await
    .map_err(db_err("offline_plan_files"))
}
