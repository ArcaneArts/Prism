//! Collections / Box Sets (manual and TMDB auto-grouped).

use chrono::{DateTime, Utc};
use prism_core::{PrismError, Result};
use sqlx::{FromRow, PgPool};
use uuid::Uuid;

use super::db_err;

#[derive(Debug, Clone, FromRow)]
pub struct CollectionRow {
    pub id: Uuid,
    pub owner_user_id: Option<Uuid>,
    pub name: String,
    pub overview: Option<String>,
    pub kind: String,
    pub tmdb_collection_id: Option<String>,
    pub poster_artifact_id: Option<Uuid>,
    pub backdrop_artifact_id: Option<Uuid>,
    /// A picture that replaces the 2x2 cover.
    pub image_artifact_id: Option<Uuid>,
    pub color: Option<String>,
    pub auto_key: Option<String>,
    pub owner_name: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub item_count: i64,
}

const COLLECTION_SELECT: &str = "SELECT c.id, c.owner_user_id, c.name, c.overview, c.kind, c.tmdb_collection_id,
    c.poster_artifact_id, c.backdrop_artifact_id, c.image_artifact_id, c.color, c.auto_key,
    (SELECT u.display_name FROM users u WHERE u.id = c.owner_user_id) AS owner_name,
    c.created_at, c.updated_at,
    (SELECT COUNT(*) FROM collection_items ci WHERE ci.collection_id = c.id) AS item_count FROM collections c";

pub async fn create_collection(
    pool: &PgPool,
    owner_user_id: Option<Uuid>,
    name: &str,
    overview: Option<&str>,
) -> Result<CollectionRow> {
    let id = prism_core::new_id();
    sqlx::query("INSERT INTO collections (id, owner_user_id, name, overview, kind) VALUES ($1, $2, $3, $4, 'manual')")
        .bind(id)
        .bind(owner_user_id)
        .bind(name.trim())
        .bind(overview)
        .execute(pool)
        .await
        .map_err(db_err("create_collection"))?;
    get_collection(pool, id)
        .await?
        .ok_or_else(|| PrismError::Database("collection vanished".into()))
}

/// Whether someone deleted the collection Prism made under `key` (`tmdb:<id>`, `auto:<key>`).
pub async fn is_dismissed(pool: &PgPool, key: &str) -> Result<bool> {
    sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM dismissed_collections WHERE key = $1)")
        .bind(key)
        .fetch_one(pool)
        .await
        .map_err(db_err("is_dismissed"))
}

/// Remembers that a collection Prism made was deleted, so scans don't make it again.
pub async fn dismiss(pool: &PgPool, key: &str, name: &str, by: Option<Uuid>) -> Result<()> {
    sqlx::query(
        "INSERT INTO dismissed_collections (key, name, dismissed_by) VALUES ($1, $2, $3)
         ON CONFLICT (key) DO NOTHING",
    )
    .bind(key)
    .bind(name)
    .bind(by)
    .execute(pool)
    .await
    .map_err(db_err("dismiss_collection"))?;
    Ok(())
}

/// The key a collection Prism made is dismissed under, if Prism made it.
pub fn dismiss_key(row: &CollectionRow) -> Option<String> {
    match row.kind.as_str() {
        "tmdb" => row
            .tmdb_collection_id
            .as_ref()
            .map(|id| format!("tmdb:{id}")),
        "auto" => row.auto_key.as_ref().map(|k| format!("auto:{k}")),
        _ => None,
    }
}

/// Finds or creates the auto-grouped collection for a TMDB collection id; `None` when someone
/// deleted it.
pub async fn upsert_tmdb_collection(
    pool: &PgPool,
    tmdb_collection_id: &str,
    name: &str,
    overview: Option<&str>,
) -> Result<Option<CollectionRow>> {
    if is_dismissed(pool, &format!("tmdb:{tmdb_collection_id}")).await? {
        return Ok(None);
    }
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO collections (id, name, overview, kind, tmdb_collection_id) VALUES ($1, $2, $3, 'tmdb', $4)
         ON CONFLICT (tmdb_collection_id) WHERE tmdb_collection_id IS NOT NULL
         DO UPDATE SET name = EXCLUDED.name, overview = COALESCE(EXCLUDED.overview, collections.overview), updated_at = NOW()
         RETURNING id",
    )
    .bind(prism_core::new_id())
    .bind(name.trim())
    .bind(overview)
    .bind(tmdb_collection_id)
    .fetch_one(pool)
    .await
    .map_err(db_err("upsert_tmdb_collection"))?;
    get_collection(pool, id).await
}

/// Finds or creates the collection Prism found for a movie series (`auto_key`); `None` when
/// someone deleted it.
pub async fn upsert_auto_collection(
    pool: &PgPool,
    auto_key: &str,
    name: &str,
) -> Result<Option<CollectionRow>> {
    if is_dismissed(pool, &format!("auto:{auto_key}")).await? {
        return Ok(None);
    }
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO collections (id, name, kind, auto_key) VALUES ($1, $2, 'auto', $3)
         ON CONFLICT (auto_key) WHERE auto_key IS NOT NULL DO UPDATE SET updated_at = NOW()
         RETURNING id",
    )
    .bind(prism_core::new_id())
    .bind(name.trim())
    .bind(auto_key)
    .fetch_one(pool)
    .await
    .map_err(db_err("upsert_auto_collection"))?;
    get_collection(pool, id).await
}

/// Changes what's given: `None` leaves a field, `Some(None)` clears it.
pub async fn update_collection_fields(
    pool: &PgPool,
    id: Uuid,
    name: Option<&str>,
    overview: Option<Option<&str>>,
    image_artifact_id: Option<Option<Uuid>>,
    color: Option<Option<&str>>,
) -> Result<()> {
    let res = sqlx::query(
        "UPDATE collections SET
            name = COALESCE($2, name),
            overview = CASE WHEN $3 THEN $4 ELSE overview END,
            image_artifact_id = CASE WHEN $5 THEN $6 ELSE image_artifact_id END,
            color = CASE WHEN $7 THEN $8 ELSE color END,
            updated_at = NOW()
         WHERE id = $1",
    )
    .bind(id)
    .bind(name.map(str::trim))
    .bind(overview.is_some())
    .bind(overview.flatten())
    .bind(image_artifact_id.is_some())
    .bind(image_artifact_id.flatten())
    .bind(color.is_some())
    .bind(color.flatten())
    .execute(pool)
    .await
    .map_err(db_err("update_collection_fields"))?;
    if res.rows_affected() == 0 {
        return Err(PrismError::NotFound(format!("collection {id}")));
    }
    Ok(())
}

/// Puts the listed items first, in this order; the rest keep their order after them.
pub async fn reorder_collection(pool: &PgPool, id: Uuid, item_ids: &[Uuid]) -> Result<()> {
    let mut tx = pool.begin().await.map_err(db_err("reorder begin"))?;
    let current: Vec<Uuid> = sqlx::query_scalar(
        "SELECT ci.item_id FROM collection_items ci JOIN media_items i ON i.id = ci.item_id
         WHERE ci.collection_id = $1 ORDER BY ci.position, i.year NULLS LAST, i.sort_title",
    )
    .bind(id)
    .fetch_all(&mut *tx)
    .await
    .map_err(db_err("reorder current"))?;
    let mut order: Vec<Uuid> = item_ids
        .iter()
        .copied()
        .filter(|i| current.contains(i))
        .collect();
    order.dedup();
    order.extend(
        current
            .iter()
            .filter(|i| !order.contains(i))
            .copied()
            .collect::<Vec<_>>(),
    );
    for (pos, item) in order.iter().enumerate() {
        sqlx::query(
            "UPDATE collection_items SET position = $3 WHERE collection_id = $1 AND item_id = $2",
        )
        .bind(id)
        .bind(item)
        .bind(pos as i32)
        .execute(&mut *tx)
        .await
        .map_err(db_err("reorder item"))?;
    }
    sqlx::query("UPDATE collections SET updated_at = NOW() WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(db_err("reorder touch"))?;
    tx.commit().await.map_err(db_err("reorder commit"))
}

/// Orders a series' movies by release (date, else year), then title.
pub async fn order_by_release(pool: &PgPool, id: Uuid) -> Result<()> {
    sqlx::query(
        "WITH o AS (
            SELECT ci.item_id,
                   ROW_NUMBER() OVER (ORDER BY i.release_date NULLS LAST, i.year NULLS LAST, i.sort_title) - 1 AS pos
            FROM collection_items ci JOIN media_items i ON i.id = ci.item_id
            WHERE ci.collection_id = $1
         )
         UPDATE collection_items ci SET position = o.pos::int FROM o
         WHERE ci.collection_id = $1 AND ci.item_id = o.item_id",
    )
    .bind(id)
    .execute(pool)
    .await
    .map_err(db_err("order_by_release"))?;
    Ok(())
}

/// Every collection, by name.
pub async fn list_all_collections(pool: &PgPool) -> Result<Vec<CollectionRow>> {
    sqlx::query_as::<_, CollectionRow>(&format!("{COLLECTION_SELECT} ORDER BY lower(c.name)"))
        .fetch_all(pool)
        .await
        .map_err(db_err("list_all_collections"))
}

pub async fn update_collection(
    pool: &PgPool,
    id: Uuid,
    name: &str,
    overview: Option<&str>,
) -> Result<()> {
    let res = sqlx::query(
        "UPDATE collections SET name = $2, overview = $3, updated_at = NOW() WHERE id = $1",
    )
    .bind(id)
    .bind(name.trim())
    .bind(overview)
    .execute(pool)
    .await
    .map_err(db_err("update_collection"))?;
    if res.rows_affected() == 0 {
        return Err(PrismError::NotFound(format!("collection {id}")));
    }
    Ok(())
}

pub async fn set_collection_artwork(
    pool: &PgPool,
    id: Uuid,
    poster: Option<Uuid>,
    backdrop: Option<Uuid>,
) -> Result<()> {
    sqlx::query(
        "UPDATE collections SET poster_artifact_id = COALESCE($2, poster_artifact_id),
             backdrop_artifact_id = COALESCE($3, backdrop_artifact_id), updated_at = NOW() WHERE id = $1",
    )
    .bind(id)
    .bind(poster)
    .bind(backdrop)
    .execute(pool)
    .await
    .map_err(db_err("set_collection_artwork"))?;
    Ok(())
}

pub async fn get_collection(pool: &PgPool, id: Uuid) -> Result<Option<CollectionRow>> {
    sqlx::query_as::<_, CollectionRow>(&format!("{COLLECTION_SELECT} WHERE c.id = $1"))
        .bind(id)
        .fetch_optional(pool)
        .await
        .map_err(db_err("get_collection"))
}

/// Collections containing at least one item from the given libraries (the caller's readable set).
pub async fn list_collections(pool: &PgPool, library_ids: &[Uuid]) -> Result<Vec<CollectionRow>> {
    sqlx::query_as::<_, CollectionRow>(&format!(
        "{COLLECTION_SELECT} WHERE EXISTS (
            SELECT 1 FROM collection_items ci JOIN media_items i ON i.id = ci.item_id
            WHERE ci.collection_id = c.id AND i.library_id = ANY($1))
         ORDER BY c.name"
    ))
    .bind(library_ids)
    .fetch_all(pool)
    .await
    .map_err(db_err("list_collections"))
}

pub async fn delete_collection(pool: &PgPool, id: Uuid) -> Result<()> {
    sqlx::query("DELETE FROM collections WHERE id = $1")
        .bind(id)
        .execute(pool)
        .await
        .map_err(db_err("delete_collection"))?;
    Ok(())
}

pub async fn add_collection_item(
    pool: &PgPool,
    collection_id: Uuid,
    item_id: Uuid,
    position: Option<i32>,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO collection_items (collection_id, item_id, position)
         VALUES ($1, $2, COALESCE($3, (SELECT COALESCE(MAX(position) + 1, 0) FROM collection_items WHERE collection_id = $1)))
         ON CONFLICT (collection_id, item_id) DO UPDATE SET position = COALESCE($3, collection_items.position)",
    )
    .bind(collection_id)
    .bind(item_id)
    .bind(position)
    .execute(pool)
    .await
    .map_err(db_err("add_collection_item"))?;
    Ok(())
}

pub async fn remove_collection_item(
    pool: &PgPool,
    collection_id: Uuid,
    item_id: Uuid,
) -> Result<()> {
    sqlx::query("DELETE FROM collection_items WHERE collection_id = $1 AND item_id = $2")
        .bind(collection_id)
        .bind(item_id)
        .execute(pool)
        .await
        .map_err(db_err("remove_collection_item"))?;
    Ok(())
}

/// Item ids of a collection ordered by position, then release year.
pub async fn list_collection_item_ids(pool: &PgPool, collection_id: Uuid) -> Result<Vec<Uuid>> {
    sqlx::query_scalar(
        "SELECT ci.item_id FROM collection_items ci JOIN media_items i ON i.id = ci.item_id
         WHERE ci.collection_id = $1 ORDER BY ci.position, i.year NULLS LAST, i.sort_title",
    )
    .bind(collection_id)
    .fetch_all(pool)
    .await
    .map_err(db_err("list_collection_item_ids"))
}

pub async fn collections_for_item(pool: &PgPool, item_id: Uuid) -> Result<Vec<CollectionRow>> {
    sqlx::query_as::<_, CollectionRow>(&format!(
        "{COLLECTION_SELECT} WHERE c.id IN (SELECT collection_id FROM collection_items WHERE item_id = $1) ORDER BY c.name"
    ))
    .bind(item_id)
    .fetch_all(pool)
    .await
    .map_err(db_err("collections_for_item"))
}
