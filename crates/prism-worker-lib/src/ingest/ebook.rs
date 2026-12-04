use std::path::Path;

use prism_core::{ArtifactKind, PrismError, ProcessingState, Result};
use prism_db::repos::{catalog as catalog_repo, phase2 as phase2_repo};
use prism_media::scan_ebook_file;
use prism_protocol::ServerEvent;
use uuid::Uuid;

use super::artwork::cache_inline_artwork;
use crate::state::WorkerState;

/// Scans an EPUB 2/3 or PDF ebook in pure Rust, extracts cover & TOC, and routes into `Read` tab.
pub async fn ingest_local_ebook_object(
    state: &WorkerState,
    obj: &catalog_repo::SourceObjectRow,
    local_path: &Path,
    fingerprint: &str,
    pending_items: &[(Uuid, Uuid)],
) -> Result<bool> {
    let scan = scan_ebook_file(local_path)?;

    sqlx::query("UPDATE media_files SET container = $2 WHERE source_object_id = $1")
        .bind(obj.id)
        .bind(&scan.format)
        .execute(state.db.pool())
        .await
        .map_err(|e| PrismError::Database(format!("update ebook media_files failed: {e}")))?;

    let poster_id = if let Some((ref mime, ref bytes)) = scan.cover {
        cache_inline_artwork(
            state,
            &format!("ebook-cover:{fingerprint}"),
            ArtifactKind::Poster,
            mime,
            bytes,
        )
        .await
        .ok()
    } else {
        None
    };

    let fallback_title = super::file_stem_title(&obj.filename);
    let title = scan.title.clone().unwrap_or(fallback_title);
    let toc_json = serde_json::to_value(&scan.toc).unwrap_or_else(|_| serde_json::json!([]));

    for &(item_id, library_id) in pending_items {
        sqlx::query(
            r#"
            UPDATE media_items
            SET item_kind = 'ebook',
                client_tab = 'read',
                identification_state = 'matched',
                title = $2,
                sort_title = $3,
                overview = COALESCE($4, overview),
                poster_artifact_id = COALESCE($5, poster_artifact_id),
                updated_at = NOW()
            WHERE id = $1
            "#,
        )
        .bind(item_id)
        .bind(&title)
        .bind(title.to_ascii_lowercase())
        .bind(&scan.description)
        .bind(poster_id)
        .execute(state.db.pool())
        .await
        .map_err(|e| PrismError::Database(format!("update ebook item failed: {e}")))?;

        phase2_repo::upsert_ebook_details(
            state.db.pool(),
            item_id,
            &scan.format,
            scan.author.as_deref(),
            scan.series_name.as_deref(),
            scan.series_index,
            scan.publisher.as_deref(),
            scan.isbn.as_deref(),
            scan.language.as_deref(),
            scan.page_count,
            scan.spine_count,
            scan.has_drm,
            &toc_json,
        )
        .await?;

        state.emit(ServerEvent::ItemIdentified {
            item_id,
            library_id,
            title: title.clone(),
        });
    }

    catalog_repo::update_source_object_processing(
        state.db.pool(),
        obj.id,
        ProcessingState::Ready,
        None,
        None,
        None,
    )
    .await?;
    Ok(true)
}
