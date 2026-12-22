//! Removing a library or a source (Admin). Only Prism's catalog changes: files on disk and in
//! buckets are never moved or deleted.
//!
//! - A library goes with everything filed in it (items, progress, playlists entries, ...). Its
//!   sources stay, as other libraries may use them.
//! - A source goes with its indexed files. Items that played only those files are removed, and so
//!   are the albums, seasons and shows left empty by that. Queued work for both is dropped.
//!
//! An encrypted S3 source holds the only copy of each file's key: removing it makes those objects
//! unreadable, so the caller must say it accepts that.

use prism_core::{PrismError, Result};
use tracing::info;
use uuid::Uuid;

use crate::state::WorkerState;

/// What a removal took with it.
#[derive(Debug, Default, Clone, Copy, serde::Serialize)]
pub struct Removed {
    pub items: u64,
    pub files: u64,
}

/// Removes a library and everything filed in it. `None` when there is no such library.
pub async fn remove_library(state: &WorkerState, library_id: Uuid) -> Result<Option<Removed>> {
    let pool = state.db.pool();
    let items: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM media_items WHERE library_id = $1")
        .bind(library_id)
        .fetch_one(pool)
        .await
        .map_err(db("count library items"))?;
    let mut tx = pool.begin().await.map_err(db("begin"))?;
    sqlx::query(
        "DELETE FROM jobs WHERE state = 'queued'
           AND (payload->>'library_id' = $1
                OR payload->>'item_id' IN (SELECT id::text FROM media_items WHERE library_id = $2))",
    )
    .bind(library_id.to_string())
    .bind(library_id)
    .execute(&mut *tx)
    .await
    .map_err(db("drop the library's queued jobs"))?;
    let gone = sqlx::query("DELETE FROM libraries WHERE id = $1")
        .bind(library_id)
        .execute(&mut *tx)
        .await
        .map_err(db("delete library"))?;
    tx.commit().await.map_err(db("commit"))?;
    if gone.rows_affected() == 0 {
        return Ok(None);
    }
    info!(%library_id, items, "library removed");
    Ok(Some(Removed {
        items: items as u64,
        files: 0,
    }))
}

/// Removes a source and what was filed from it. `None` when there is no such source. Refuses an
/// encrypted source unless `forget_encryption_keys`, since its files' keys go with it.
pub async fn remove_source(
    state: &WorkerState,
    source_id: Uuid,
    forget_encryption_keys: bool,
) -> Result<Option<Removed>> {
    let pool = state.db.pool();
    let mut tx = pool.begin().await.map_err(db("begin"))?;
    let Some(encrypted) =
        sqlx::query_scalar::<_, bool>("SELECT encrypt_s3 FROM sources WHERE id = $1 FOR UPDATE")
            .bind(source_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db("look up source"))?
    else {
        return Ok(None);
    };
    if encrypted && !forget_encryption_keys {
        return Err(PrismError::Conflict(
            "this source encrypts its files and Prism holds the only keys; removing it makes \
             them unreadable. Confirm that to remove it."
                .into(),
        ));
    }

    if let Some(upload) = sqlx::query_scalar::<_, Uuid>(
        "SELECT id FROM upload_sessions WHERE target_source_id = $1
         AND state IN ('pending', 'uploading', 'finalizing') LIMIT 1",
    )
    .bind(source_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db("check source uploads"))?
    {
        return Err(PrismError::Conflict(format!(
            "Finish or cancel upload {upload} before removing this source. If it expired, wait for cleanup."
        )));
    }

    // The items that play a file from this source, and the albums, seasons and shows above them.
    let items: Vec<Uuid> = sqlx::query_scalar(
        "SELECT DISTINCT mf.item_id FROM media_files mf
         JOIN source_objects so ON so.id = mf.source_object_id
         WHERE so.source_id = $1",
    )
    .bind(source_id)
    .fetch_all(&mut *tx)
    .await
    .map_err(db("list the source's items"))?;
    let ancestors: Vec<Uuid> = sqlx::query_scalar(
        "WITH RECURSIVE up(id) AS (
             SELECT parent_id FROM media_items WHERE id = ANY($1) AND parent_id IS NOT NULL
             UNION
             SELECT i.parent_id FROM media_items i JOIN up ON i.id = up.id
             WHERE i.parent_id IS NOT NULL
         )
         SELECT id FROM up",
    )
    .bind(&items)
    .fetch_all(&mut *tx)
    .await
    .map_err(db("list the source's albums and shows"))?;

    sqlx::query(
        "DELETE FROM jobs WHERE state = 'queued'
           AND (payload->>'source_id' = $1
                OR payload->>'source_object_id' IN
                   (SELECT id::text FROM source_objects WHERE source_id = $2)
                OR payload->>'item_id' = ANY($3::uuid[]::text[]))",
    )
    .bind(source_id.to_string())
    .bind(source_id)
    .bind(&items)
    .execute(&mut *tx)
    .await
    .map_err(db("drop the source's queued jobs"))?;

    // Files, their keys and library links go with the source.
    let files: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM source_objects WHERE source_id = $1")
        .bind(source_id)
        .fetch_one(&mut *tx)
        .await
        .map_err(db("count source files"))?;
    sqlx::query("DELETE FROM sources WHERE id = $1")
        .bind(source_id)
        .execute(&mut *tx)
        .await
        .map_err(db("delete source"))?;

    let mut removed = sqlx::query(
        "DELETE FROM media_items i WHERE i.id = ANY($1)
           AND NOT EXISTS (SELECT 1 FROM media_files mf WHERE mf.item_id = i.id)",
    )
    .bind(&items)
    .execute(&mut *tx)
    .await
    .map_err(db("remove items without files"))?
    .rows_affected();
    removed += remove_empty_containers(&mut tx, &ancestors).await?;
    tx.commit().await.map_err(db("commit"))?;

    info!(%source_id, files, items = removed, "source removed");
    Ok(Some(Removed {
        items: removed,
        files: files as u64,
    }))
}

/// Deletes the given albums, seasons and shows that no longer hold anything, innermost first.
async fn remove_empty_containers(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    candidates: &[Uuid],
) -> Result<u64> {
    let mut total = 0;
    loop {
        let n = sqlx::query(
            "DELETE FROM media_items i WHERE i.id = ANY($1)
               AND NOT EXISTS (SELECT 1 FROM media_items c WHERE c.parent_id = i.id)
               AND NOT EXISTS (SELECT 1 FROM media_files mf WHERE mf.item_id = i.id)",
        )
        .bind(candidates)
        .execute(&mut **tx)
        .await
        .map_err(db("remove empty albums and shows"))?
        .rows_affected();
        if n == 0 {
            return Ok(total);
        }
        total += n;
    }
}

fn db(what: &'static str) -> impl Fn(sqlx::Error) -> PrismError {
    move |e| PrismError::Database(format!("{what}: {e}"))
}
