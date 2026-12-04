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
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub item_count: i64,
}

const COLLECTION_SELECT: &str = "SELECT c.id, c.owner_user_id, c.name, c.overview, c.kind, c.tmdb_collection_id,
    c.poster_artifact_id, c.backdrop_artifact_id, c.created_at, c.updated_at,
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

/// Finds or creates the auto-grouped collection for a TMDB collection id.
pub async fn upsert_tmdb_collection(
    pool: &PgPool,
    tmdb_collection_id: &str,
    name: &str,
    overview: Option<&str>,
) -> Result<CollectionRow> {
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
    get_collection(pool, id)
        .await?
        .ok_or_else(|| PrismError::Database("collection vanished".into()))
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
