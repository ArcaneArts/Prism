use prism_core::Result;
use sqlx::{FromRow, PgPool};
use uuid::Uuid;

use crate::repos::db_err;

/// What a scan needs of a file the catalog knows, to notice that it was renamed or is gone.
#[derive(Debug, Clone, FromRow)]
pub struct KnownObject {
    pub id: Uuid,
    pub storage_key: String,
    pub size_bytes: i64,
    pub etag_or_mtime: Option<String>,
    pub detected_kind: String,
    pub is_missing: bool,
}

pub async fn known_objects(pool: &PgPool, source_id: Uuid) -> Result<Vec<KnownObject>> {
    sqlx::query_as(
        "SELECT id, storage_key, size_bytes, etag_or_mtime, detected_kind, is_missing
         FROM source_objects WHERE source_id = $1",
    )
    .bind(source_id)
    .fetch_all(pool)
    .await
    .map_err(db_err("list known files"))
}

/// Gives a renamed file its new name, so its title keeps its progress and playlists. False when
/// another file already has that name.
pub async fn rename_object(pool: &PgPool, id: Uuid, path: &str, filename: &str) -> Result<bool> {
    sqlx::query(
        "UPDATE source_objects SET relative_path = $2, storage_key = $2, filename = $3,
                                   is_missing = FALSE, updated_at = NOW()
         WHERE id = $1 AND NOT EXISTS (
             SELECT 1 FROM source_objects other
             WHERE other.source_id = source_objects.source_id AND other.relative_path = $2)",
    )
    .bind(id)
    .bind(path)
    .bind(filename)
    .execute(pool)
    .await
    .map(|result| result.rows_affected() > 0)
    .map_err(db_err("rename file"))
}

/// Marks files a complete listing no longer had, and leaves titles without any other file out of
/// lists, with the seasons, shows and albums that have nothing else. Returns how many files.
pub async fn mark_missing(pool: &PgPool, ids: &[Uuid]) -> Result<u64> {
    let mut tx = pool.begin().await.map_err(db_err("begin missing files"))?;
    let marked: Vec<Uuid> = sqlx::query_scalar(
        "UPDATE source_objects SET is_missing = TRUE, updated_at = NOW()
         WHERE id = ANY($1) AND NOT is_missing RETURNING id",
    )
    .bind(ids)
    .fetch_all(&mut *tx)
    .await
    .map_err(db_err("mark missing files"))?;
    if marked.is_empty() {
        return Ok(0);
    }
    let mut hidden: Vec<Uuid> = sqlx::query_scalar(
        "INSERT INTO missing_items (item_id)
         SELECT mf.item_id FROM media_files mf JOIN source_objects so ON so.id = mf.source_object_id
         WHERE mf.role <> 'subtitle' AND mf.item_id IN (
             SELECT item_id FROM media_files WHERE source_object_id = ANY($1) AND role <> 'subtitle')
         GROUP BY mf.item_id HAVING bool_and(so.is_missing)
         ON CONFLICT DO NOTHING RETURNING item_id",
    )
    .bind(&marked)
    .fetch_all(&mut *tx)
    .await
    .map_err(db_err("hide titles without files"))?;
    while !hidden.is_empty() {
        hidden = sqlx::query_scalar(
            "INSERT INTO missing_items (item_id)
             SELECT DISTINCT parent.id FROM media_items child JOIN media_items parent ON parent.id = child.parent_id
             WHERE child.id = ANY($1)
               AND NOT EXISTS (
                   SELECT 1 FROM media_items other WHERE other.parent_id = parent.id
                     AND other.item_kind <> 'extra'
                     AND NOT EXISTS (SELECT 1 FROM missing_items gone WHERE gone.item_id = other.id))
               AND NOT EXISTS (
                   SELECT 1 FROM media_files own JOIN source_objects so ON so.id = own.source_object_id
                   WHERE own.item_id = parent.id AND NOT so.is_missing)
             ON CONFLICT DO NOTHING RETURNING item_id",
        )
        .bind(&hidden)
        .fetch_all(&mut *tx)
        .await
        .map_err(db_err("hide empty shows and albums"))?;
    }
    tx.commit().await.map_err(db_err("commit missing files"))?;
    Ok(marked.len() as u64)
}
