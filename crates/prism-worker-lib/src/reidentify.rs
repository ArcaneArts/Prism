//! Rescanning a library from scratch (Admin → Libraries → Rescan everything): its sources are
//! scanned for new, changed and missing files, then every file whose items were identified
//! automatically, failed, or were never identified goes through identification again with today's
//! tag, file-name and provider logic. Their online lookups and fingerprinting are queued again, so
//! work that failed earlier (a service down, a wrong API key) is retried. Items someone identified
//! by hand (manual or locked) are never touched.
//!
//! Nothing is downloaded: local files are re-read in place, cloud-only files are identified from
//! their names. Online lookups queue on their own paced lane as after any ingest.

use prism_core::{PrismError, Result};
use prism_db::repos::jobs as jobs_repo;
use tracing::info;
use uuid::Uuid;

use crate::state::WorkerState;

/// Background job: re-identifies the library's eligible files, reporting progress as it goes.
pub async fn run_job(state: &WorkerState, job_id: Uuid, library_id: Uuid) -> Result<()> {
    let pool = state.db.pool();
    let mut seen = Vec::new();
    let scan = crate::scanner::scan_library(state, library_id, Some(&mut seen)).await?;
    let objects: Vec<Uuid> = sqlx::query_scalar(
        "SELECT DISTINCT mf.source_object_id FROM media_files mf
         JOIN media_items i ON i.id = mf.item_id
         JOIN source_objects so ON so.id = mf.source_object_id
         JOIN library_sources ls ON ls.library_id = i.library_id AND ls.source_id = so.source_id
         WHERE i.library_id = $1 AND i.metadata_locked = FALSE
           AND mf.source_object_id = ANY($2)
           AND i.identification_state IN ('matched', 'uncategorized', 'pending')
         ORDER BY mf.source_object_id",
    )
    .bind(library_id)
    .bind(seen)
    .fetch_all(pool)
    .await
    .map_err(|e| PrismError::Database(format!("list files to re-identify: {e}")))?;

    let total = objects.len().max(1) as f32;
    let mut failed = 0usize;
    for (done, source_object_id) in objects.iter().enumerate() {
        match crate::identifier::reidentify_object(state, *source_object_id).await {
            Ok(()) => {}
            Err(PrismError::Storage(_)) => failed += 1,
            Err(err) => return Err(err),
        }
        jobs_repo::set_job_progress(pool, job_id, 100.0 * (done + 1) as f32 / total).await?;
        crate::activity::touch();
    }
    if failed > 0 {
        let mut message = format!(
            "Couldn't read {failed} of {} files. Check file access, encryption keys and free space, then rescan.",
            objects.len()
        );
        if let Err(PrismError::Storage(listing)) = scan.ensure_complete() {
            message = format!("{listing} {message}");
        }
        return Err(PrismError::Storage(message));
    }
    scan.ensure_complete()?;
    let removed = remove_empty_albums(state, library_id).await?;
    info!(%library_id, files = objects.len(), empty_albums_removed = removed, "library re-identified");
    Ok(())
}

/// Albums that lost every track to a better identification. Albums someone curated stay.
async fn remove_empty_albums(state: &WorkerState, library_id: Uuid) -> Result<u64> {
    let done = sqlx::query(
        "DELETE FROM media_items a
         WHERE a.library_id = $1 AND a.item_kind = 'album' AND a.metadata_locked = FALSE
           AND a.identification_state <> 'manual'
           AND NOT EXISTS (SELECT 1 FROM media_items c WHERE c.parent_id = a.id)
           AND NOT EXISTS (SELECT 1 FROM media_files mf WHERE mf.item_id = a.id)",
    )
    .bind(library_id)
    .execute(state.db.pool())
    .await
    .map_err(|e| PrismError::Database(format!("remove empty albums: {e}")))?;
    Ok(done.rows_affected())
}
