//! Highlights / bookmarks / notes, bookshelves, reading goals and series progress.

use chrono::{DateTime, Utc};
use prism_core::{PrismError, Result};
use sqlx::{FromRow, PgPool};
use uuid::Uuid;

use super::db_err;
use super::playlists::{history_sql, HistoryAccess};
use super::profiles::{rating_predicate, ContentRestrictions, ProfileScope};

#[derive(Debug, Clone, FromRow)]
pub struct AnnotationRow {
    pub id: Uuid,
    pub user_id: Uuid,
    pub profile_id: Option<Uuid>,
    pub item_id: Uuid,
    pub kind: String,
    pub locator_type: String,
    pub cfi_range: Option<String>,
    pub page_number: Option<i32>,
    pub rects: serde_json::Value,
    pub position_ms: Option<i64>,
    pub end_position_ms: Option<i64>,
    pub chapter_title: Option<String>,
    pub selected_text: Option<String>,
    pub note_markdown: Option<String>,
    pub color: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub deleted_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Default)]
pub struct AnnotationInput<'a> {
    pub client_id: Option<Uuid>,
    pub kind: &'a str,
    pub locator_type: &'a str,
    pub cfi_range: Option<&'a str>,
    pub page_number: Option<i32>,
    pub rects: Option<&'a serde_json::Value>,
    pub position_ms: Option<i64>,
    pub end_position_ms: Option<i64>,
    pub chapter_title: Option<&'a str>,
    pub selected_text: Option<&'a str>,
    pub note_markdown: Option<&'a str>,
    pub color: Option<&'a str>,
}

#[derive(Debug, Clone, FromRow)]
pub struct BookshelfRow {
    pub id: Uuid,
    pub user_id: Uuid,
    pub name: String,
    pub description: Option<String>,
    pub sort_order: i32,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub item_count: i64,
}

#[derive(Debug, Clone, FromRow)]
pub struct ReadingGoalRow {
    pub id: Uuid,
    pub user_id: Uuid,
    pub metric: String,
    pub period: String,
    pub target: i32,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, FromRow)]
pub struct SeriesProgressRow {
    pub series_name: String,
    pub kind: String,
    pub total_items: i64,
    pub completed_items: i64,
    pub in_progress_items: i64,
    pub next_item_id: Option<Uuid>,
    pub next_item_title: Option<String>,
    pub next_series_index: Option<f32>,
}

const ANNOTATION_COLS: &str = "id, user_id, profile_id, item_id, kind, locator_type, cfi_range, page_number, rects, \
    position_ms, end_position_ms, chapter_title, selected_text, note_markdown, color, created_at, updated_at, deleted_at";

/// Returns the current row and whether this call created it. Replays after an
/// edit or deletion observe that change without touching the row or its timestamp.
pub async fn create_annotation(
    pool: &PgPool,
    scope: ProfileScope,
    item_id: Uuid,
    input: &AnnotationInput<'_>,
) -> Result<(AnnotationRow, bool)> {
    let empty = serde_json::json!([]);
    let id = input.client_id.unwrap_or_else(prism_core::new_id);
    let inserted = sqlx::query_as::<_, AnnotationRow>(&format!(
        "INSERT INTO annotations (id, user_id, profile_id, item_id, kind, locator_type, cfi_range, page_number, rects,
                                  position_ms, end_position_ms, chapter_title, selected_text, note_markdown, color)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15)
         ON CONFLICT (id) DO NOTHING
         RETURNING {ANNOTATION_COLS}"
    ))
    .bind(id)
    .bind(scope.user_id)
    .bind(scope.profile_id)
    .bind(item_id)
    .bind(input.kind)
    .bind(input.locator_type)
    .bind(input.cfi_range)
    .bind(input.page_number)
    .bind(input.rects.unwrap_or(&empty))
    .bind(input.position_ms)
    .bind(input.end_position_ms)
    .bind(input.chapter_title)
    .bind(input.selected_text)
    .bind(input.note_markdown)
    .bind(input.color)
    .fetch_optional(pool)
    .await
    .map_err(db_err("create_annotation"))?;
    if let Some(row) = inserted {
        return Ok((row, true));
    }
    // A separate statement sees a concurrently committed insert that won the conflict.
    let current = sqlx::query_as::<_, AnnotationRow>(&format!(
        "SELECT {ANNOTATION_COLS} FROM annotations
         WHERE id = $1 AND user_id = $2 AND profile_id IS NOT DISTINCT FROM $3 AND item_id = $4"
    ))
    .bind(id)
    .bind(scope.user_id)
    .bind(scope.profile_id)
    .bind(item_id)
    .fetch_optional(pool)
    .await
    .map_err(db_err("replay_annotation"))?
    .ok_or_else(|| PrismError::Conflict("annotation ID already in use".into()))?;
    Ok((current, false))
}

/// Resolve the owning item so the worker can recheck library and rating access.
pub async fn annotation_item(
    pool: &PgPool,
    scope: ProfileScope,
    annotation_id: Uuid,
) -> Result<Uuid> {
    sqlx::query_scalar(
        "SELECT item_id FROM annotations WHERE id = $1 AND user_id = $2
         AND profile_id IS NOT DISTINCT FROM $3 AND deleted_at IS NULL",
    )
    .bind(annotation_id)
    .bind(scope.user_id)
    .bind(scope.profile_id)
    .fetch_optional(pool)
    .await
    .map_err(db_err("annotation_item"))?
    .ok_or_else(|| PrismError::NotFound(format!("annotation {annotation_id}")))
}

/// Updates the editable fields (note, colour, kind) of the caller's own annotation.
pub async fn update_annotation(
    pool: &PgPool,
    scope: ProfileScope,
    annotation_id: Uuid,
    kind: Option<&str>,
    note_markdown: Option<&str>,
    color: Option<&str>,
    expected_updated_at: Option<DateTime<Utc>>,
) -> Result<AnnotationRow> {
    sqlx::query_as::<_, AnnotationRow>(&format!(
        "UPDATE annotations SET kind = COALESCE($3, kind), note_markdown = COALESCE($4, note_markdown),
             color = COALESCE($5, color), updated_at = NOW()
         WHERE id = $1 AND user_id = $2 AND profile_id IS NOT DISTINCT FROM $6 AND deleted_at IS NULL
           AND ($7::timestamptz IS NULL OR updated_at = $7) RETURNING {ANNOTATION_COLS}"
    ))
    .bind(annotation_id)
    .bind(scope.user_id)
    .bind(kind)
    .bind(note_markdown)
    .bind(color)
    .bind(scope.profile_id)
    .bind(expected_updated_at)
    .fetch_optional(pool)
    .await
    .map_err(db_err("update_annotation"))?
    .ok_or_else(|| annotation_write_miss(annotation_id, expected_updated_at))
}

fn annotation_write_miss(id: Uuid, expected_updated_at: Option<DateTime<Utc>>) -> PrismError {
    if expected_updated_at.is_some() {
        PrismError::Conflict("This annotation changed on another device.".into())
    } else {
        PrismError::NotFound(format!("annotation {id}"))
    }
}

/// Soft-deletes (tombstones) so other devices syncing with `since` learn about the deletion.
pub async fn delete_annotation(
    pool: &PgPool,
    scope: ProfileScope,
    annotation_id: Uuid,
    expected_updated_at: Option<DateTime<Utc>>,
) -> Result<()> {
    let res = sqlx::query(
        "UPDATE annotations SET deleted_at = NOW(), updated_at = NOW() WHERE id = $1 AND user_id = $2
         AND profile_id IS NOT DISTINCT FROM $3 AND deleted_at IS NULL
           AND ($4::timestamptz IS NULL OR updated_at = $4)",
    )
    .bind(annotation_id)
    .bind(scope.user_id)
    .bind(scope.profile_id)
    .bind(expected_updated_at)
    .execute(pool)
    .await
    .map_err(db_err("delete_annotation"))?;
    if res.rows_affected() == 0 {
        return Err(annotation_write_miss(annotation_id, expected_updated_at));
    }
    Ok(())
}

/// Annotations for an item. With `since`, returns everything changed after it (including
/// tombstones) for incremental cross-device sync; without, only live annotations.
pub async fn list_annotations(
    pool: &PgPool,
    scope: ProfileScope,
    item_id: Uuid,
    since: Option<DateTime<Utc>>,
) -> Result<Vec<AnnotationRow>> {
    sqlx::query_as::<_, AnnotationRow>(&format!(
        "SELECT {ANNOTATION_COLS} FROM annotations
         WHERE user_id = $1 AND item_id = $2 AND profile_id IS NOT DISTINCT FROM $4
           AND (($3::timestamptz IS NULL AND deleted_at IS NULL) OR ($3::timestamptz IS NOT NULL AND updated_at > $3))
         ORDER BY COALESCE(page_number, 0), COALESCE(position_ms, 0), cfi_range, created_at"
    ))
    .bind(scope.user_id)
    .bind(item_id)
    .bind(since)
    .bind(scope.profile_id)
    .fetch_all(pool)
    .await
    .map_err(db_err("list_annotations"))
}

/// Every live annotation on this profile, grouped by item (most recently annotated item first).
pub async fn list_all_annotations(
    pool: &PgPool,
    scope: ProfileScope,
) -> Result<Vec<AnnotationRow>> {
    sqlx::query_as::<_, AnnotationRow>(&format!(
        "SELECT {ANNOTATION_COLS} FROM annotations
         WHERE user_id = $1 AND profile_id IS NOT DISTINCT FROM $2 AND deleted_at IS NULL
         ORDER BY MAX(updated_at) OVER (PARTITION BY item_id) DESC, item_id, created_at"
    ))
    .bind(scope.user_id)
    .bind(scope.profile_id)
    .fetch_all(pool)
    .await
    .map_err(db_err("list_all_annotations"))
}

// ---- Bookshelves -------------------------------------------------------------------------------

// Let the unique index arbitrate concurrent requests as well as ordinary duplicates.
fn shelf_error(op: &'static str, name: &str, error: sqlx::Error) -> PrismError {
    match db_err(op)(error) {
        PrismError::Conflict(_) => PrismError::Conflict(format!(
            "a bookshelf named '{}' already exists",
            name.trim()
        )),
        other => other,
    }
}

pub async fn create_bookshelf(
    pool: &PgPool,
    scope: ProfileScope,
    name: &str,
    description: Option<&str>,
) -> Result<BookshelfRow> {
    sqlx::query_as::<_, BookshelfRow>(
        "INSERT INTO bookshelves (id, user_id, profile_id, name, description, sort_order)
         VALUES ($1, $2, $3, $4, $5, (SELECT COALESCE(MAX(sort_order) + 1, 0) FROM bookshelves
                 WHERE user_id = $2 AND profile_key = $6))
         RETURNING id, user_id, name, description, sort_order, created_at, updated_at, 0::bigint AS item_count",
    )
    .bind(prism_core::new_id())
    .bind(scope.user_id)
    .bind(scope.profile_id)
    .bind(name.trim())
    .bind(description)
    .bind(scope.key())
    .fetch_one(pool)
    .await
    .map_err(|err| shelf_error("create_bookshelf", name, err))
}

/// Fetch one or all shelves. Count only books the reader can still open.
pub async fn list_bookshelves(
    pool: &PgPool,
    scope: ProfileScope,
    libraries: &[Uuid],
    restrictions: &ContentRestrictions,
    shelf_id: Option<Uuid>,
) -> Result<Vec<BookshelfRow>> {
    let (rank, allow_unrated) = restrictions.sql_binds();
    sqlx::query_as::<_, BookshelfRow>(&format!(
        "SELECT b.id, b.user_id, b.name, b.description, b.sort_order, b.created_at, b.updated_at,
            (SELECT COUNT(*) FROM bookshelf_items bi JOIN media_items i ON i.id = bi.item_id
             WHERE bi.bookshelf_id = b.id AND i.library_id = ANY($3) AND {allowed}) AS item_count
         FROM bookshelves b WHERE b.user_id = $1 AND b.profile_key = $2
           AND ($6::uuid IS NULL OR b.id = $6)
         ORDER BY b.sort_order, b.name",
        allowed = rating_predicate("i.id", 4)
    ))
    .bind(scope.user_id)
    .bind(scope.key())
    .bind(libraries)
    .bind(rank)
    .bind(allow_unrated)
    .bind(shelf_id)
    .fetch_all(pool)
    .await
    .map_err(db_err("list_bookshelves"))
}

/// Resolve a rule target without loading a shelf's contents.
pub async fn bookshelf_name(
    pool: &PgPool,
    scope: ProfileScope,
    id: Uuid,
) -> Result<Option<String>> {
    sqlx::query_scalar(
        "SELECT name FROM bookshelves WHERE user_id = $1 AND profile_key = $2 AND id = $3",
    )
    .bind(scope.user_id)
    .bind(scope.key())
    .bind(id)
    .fetch_optional(pool)
    .await
    .map_err(db_err("bookshelf_name"))
}

pub async fn rename_bookshelf(
    pool: &PgPool,
    scope: ProfileScope,
    shelf_id: Uuid,
    name: &str,
    description: Option<&str>,
) -> Result<()> {
    sqlx::query(
        "UPDATE bookshelves SET name = $4, description = $5, updated_at = NOW()
         WHERE user_id = $1 AND profile_key = $2 AND id = $3",
    )
    .bind(scope.user_id)
    .bind(scope.key())
    .bind(shelf_id)
    .bind(name.trim())
    .bind(description)
    .execute(pool)
    .await
    .map_err(|err| shelf_error("rename_bookshelf", name, err))?;
    Ok(())
}

pub async fn delete_bookshelf(pool: &PgPool, scope: ProfileScope, shelf_id: Uuid) -> Result<()> {
    let result =
        sqlx::query("DELETE FROM bookshelves WHERE user_id = $1 AND profile_key = $2 AND id = $3")
            .bind(scope.user_id)
            .bind(scope.key())
            .bind(shelf_id)
            .execute(pool)
            .await
            .map_err(db_err("delete_bookshelf"))?;
    if result.rows_affected() == 0 {
        return Err(PrismError::NotFound("bookshelf not found".into()));
    }
    Ok(())
}

pub async fn add_to_bookshelf(
    pool: &PgPool,
    scope: ProfileScope,
    shelf_id: Uuid,
    item_id: Uuid,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO bookshelf_items (bookshelf_id, item_id, position)
         SELECT id, $4, (SELECT COALESCE(MAX(position) + 1, 0) FROM bookshelf_items WHERE bookshelf_id = $3)
         FROM bookshelves WHERE user_id = $1 AND profile_key = $2 AND id = $3
         ON CONFLICT DO NOTHING",
    )
    .bind(scope.user_id)
    .bind(scope.key())
    .bind(shelf_id)
    .bind(item_id)
    .execute(pool)
    .await
    .map_err(db_err("add_to_bookshelf"))?;
    Ok(())
}

pub async fn remove_from_bookshelf(
    pool: &PgPool,
    scope: ProfileScope,
    shelf_id: Uuid,
    item_id: Uuid,
) -> Result<()> {
    sqlx::query(
        "DELETE FROM bookshelf_items bi USING bookshelves b
        WHERE b.user_id = $1 AND b.profile_key = $2 AND b.id = $3
          AND bi.bookshelf_id = b.id AND bi.item_id = $4",
    )
    .bind(scope.user_id)
    .bind(scope.key())
    .bind(shelf_id)
    .bind(item_id)
    .execute(pool)
    .await
    .map_err(db_err("remove_from_bookshelf"))?;
    Ok(())
}

pub async fn list_bookshelf_item_ids(
    pool: &PgPool,
    scope: ProfileScope,
    shelf_id: Uuid,
) -> Result<Vec<Uuid>> {
    sqlx::query_scalar(
        "SELECT bi.item_id FROM bookshelf_items bi JOIN bookshelves b ON bi.bookshelf_id = b.id
         WHERE b.user_id = $1 AND b.profile_key = $2 AND b.id = $3 ORDER BY bi.position, bi.added_at",
    )
    .bind(scope.user_id)
    .bind(scope.key())
    .bind(shelf_id)
    .fetch_all(pool)
    .await
    .map_err(db_err("list_bookshelf_item_ids"))
}

// ---- Reading goals -----------------------------------------------------------------------------

pub async fn upsert_goal(
    pool: &PgPool,
    user_id: Uuid,
    metric: &str,
    period: &str,
    target: i32,
) -> Result<ReadingGoalRow> {
    sqlx::query_as::<_, ReadingGoalRow>(
        "INSERT INTO reading_goals (id, user_id, metric, period, target) VALUES ($1, $2, $3, $4, $5)
         ON CONFLICT (user_id, metric, period) DO UPDATE SET target = EXCLUDED.target, updated_at = NOW()
         RETURNING id, user_id, metric, period, target, created_at, updated_at",
    )
    .bind(prism_core::new_id())
    .bind(user_id)
    .bind(metric)
    .bind(period)
    .bind(target)
    .fetch_one(pool)
    .await
    .map_err(db_err("upsert_goal"))
}

pub async fn list_goals(pool: &PgPool, user_id: Uuid) -> Result<Vec<ReadingGoalRow>> {
    sqlx::query_as::<_, ReadingGoalRow>(
        "SELECT id, user_id, metric, period, target, created_at, updated_at FROM reading_goals
         WHERE user_id = $1 ORDER BY metric, period",
    )
    .bind(user_id)
    .fetch_all(pool)
    .await
    .map_err(db_err("list_goals"))
}

pub async fn delete_goal(pool: &PgPool, user_id: Uuid, goal_id: Uuid) -> Result<()> {
    sqlx::query("DELETE FROM reading_goals WHERE id = $1 AND user_id = $2")
        .bind(goal_id)
        .bind(user_id)
        .execute(pool)
        .await
        .map_err(db_err("delete_goal"))?;
    Ok(())
}

/// Progress for a goal over its current period window, computed from play history (reading
/// sessions log pages & minutes; finishing a book logs a completion).
pub async fn goal_progress(
    pool: &PgPool,
    access: HistoryAccess<'_>,
    metric: &str,
    period: &str,
) -> Result<(i64, DateTime<Utc>)> {
    let aggregate = match metric {
        "books" => "COUNT(DISTINCT item_id) FILTER (WHERE completed AND item_kind IN ('ebook', 'audiobook'))",
        "pages" => "COALESCE(SUM(pages_read), 0)::BIGINT",
        "minutes" => "(COALESCE(SUM(played_ms) FILTER (WHERE item_kind IN ('ebook', 'audiobook')), 0) / 60000)::BIGINT",
        other => return Err(PrismError::BadRequest(format!("unknown goal metric '{other}'"))),
    };
    access
        .query(&history_sql(&format!(
            "SELECT {aggregate}, date_trunc($6, NOW()) FROM history WHERE ended_at >= date_trunc($6, NOW())"
        )))
        .bind(period)
        .fetch_one(pool)
        .await
        .map_err(db_err("goal_progress"))
}

// ---- Series progress ---------------------------------------------------------------------------

/// Per-series completion for ebooks and audiobooks the user can access, by one profile's progress,
/// plus the next unfinished entry (lowest series index not completed).
pub async fn series_progress(
    pool: &PgPool,
    scope: ProfileScope,
    library_ids: &[Uuid],
    restrictions: &ContentRestrictions,
) -> Result<Vec<SeriesProgressRow>> {
    let (rank, allow_unrated) = restrictions.sql_binds();
    sqlx::query_as::<_, SeriesProgressRow>(&format!(
        "WITH entries AS (
            SELECT e.series_name, 'ebook' AS kind, e.series_index, i.id, i.title, i.sort_title
            FROM ebook_details e JOIN media_items i ON i.id = e.item_id
            WHERE e.series_name IS NOT NULL AND e.series_name <> '' AND i.library_id = ANY($2)
            UNION ALL
            SELECT a.series_name, 'audiobook', a.series_index, i.id, i.title, i.sort_title
            FROM audiobook_details a JOIN media_items i ON i.id = a.item_id
            WHERE a.series_name IS NOT NULL AND a.series_name <> '' AND i.library_id = ANY($2)
        ), joined AS (
            SELECT en.*, COALESCE(p.completed, FALSE) AS done,
                   (p.item_id IS NOT NULL AND NOT p.completed AND p.percent_complete > 0) AS started
            FROM entries en LEFT JOIN playback_progress p ON p.item_id = en.id AND p.profile_key = $1
            WHERE {allowed}
        )
        SELECT j.series_name, j.kind,
               COUNT(*)::BIGINT AS total_items,
               COUNT(*) FILTER (WHERE j.done)::BIGINT AS completed_items,
               COUNT(*) FILTER (WHERE j.started)::BIGINT AS in_progress_items,
               nxt.id AS next_item_id, nxt.title AS next_item_title, nxt.series_index AS next_series_index
        FROM joined j
        LEFT JOIN LATERAL (
            SELECT j2.id, j2.title, j2.series_index FROM joined j2
            WHERE j2.series_name = j.series_name AND j2.kind = j.kind AND NOT j2.done
            ORDER BY j2.series_index NULLS LAST, j2.sort_title LIMIT 1
        ) nxt ON TRUE
        GROUP BY j.series_name, j.kind, nxt.id, nxt.title, nxt.series_index
        ORDER BY j.series_name, j.kind",
        allowed = rating_predicate("en.id", 3)
    ))
    .bind(scope.key())
    .bind(library_ids)
    .bind(rank)
    .bind(allow_unrated)
    .fetch_all(pool)
    .await
    .map_err(db_err("series_progress"))
}
