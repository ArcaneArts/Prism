use std::path::Path;

use prism_core::{ArtifactKind, IdentificationState, PrismError, ProcessingState, Result};
use prism_db::repos::{catalog as catalog_repo, phase2 as phase2_repo};
use prism_media::ebook::{scan_ebook_file_as, scan_ebook_name, UnorderedCredit};
use prism_media::EbookScanResult;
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
    let scan = scan_ebook_file_as(local_path, Path::new(&obj.filename))?;
    ingest_ebook(state, obj, &scan, fingerprint, pending_items).await
}

/// Files a cloud-only ebook from its file name alone, without downloading it. Its metadata, cover
/// and contents are read if and when the cloud lane downloads it.
pub async fn ingest_named_ebook_object(
    state: &WorkerState,
    obj: &catalog_repo::SourceObjectRow,
    pending_items: &[(Uuid, Uuid)],
) -> Result<bool> {
    let scan = scan_ebook_name(Path::new(&obj.filename));
    ingest_ebook(state, obj, &scan, "", pending_items).await
}

async fn ingest_ebook(
    state: &WorkerState,
    obj: &catalog_repo::SourceObjectRow,
    scan: &EbookScanResult,
    fingerprint: &str,
    pending_items: &[(Uuid, Uuid)],
) -> Result<bool> {
    sqlx::query("UPDATE media_files SET container = $2 WHERE source_object_id = $1")
        .bind(obj.id)
        .bind(&scan.format)
        .execute(state.db.pool())
        .await
        .map_err(|e| PrismError::Database(format!("update ebook media_files failed: {e}")))?;

    let poster_id = if let Some((mime, bytes)) = &scan.cover {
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

    let (title, needs_review) = scan.catalog_title(Path::new(&obj.filename));
    let unordered = match (scan.format.as_str(), &scan.title, &scan.author, &scan.isbn) {
        ("epub" | "pdf", None, None, None) => UnorderedCredit::from_stem(&title),
        _ => None,
    };
    // A book with no usable title is still filed in Read, and listed in Pending to be identified.
    let id_state = if needs_review {
        IdentificationState::Uncategorized
    } else {
        IdentificationState::Matched
    };
    let toc_json = serde_json::to_value(&scan.toc).unwrap_or_else(|_| serde_json::json!([]));
    let look_up = if needs_review {
        scan.isbn.is_some()
    } else {
        scan.author.is_none() || poster_id.is_none()
    };
    let mut lookups = Vec::new();

    for &(item_id, library_id) in pending_items {
        let confirmed = if let Some(credit) = &unordered {
            sqlx::query_as::<_, (String, String)>(
                "SELECT item.title, book.author FROM media_items item
                 JOIN ebook_details book ON book.item_id = item.id
                 WHERE item.id = $1 AND item.external_ids ? 'openlibrary' AND book.author IS NOT NULL",
            )
            .bind(item_id)
            .fetch_optional(state.db.pool())
            .await
            .map_err(|error| PrismError::Database(format!("read previous book credit: {error}")))?
            .filter(|(name, author)| credit.agrees_with(name, author))
        } else {
            None
        };
        let title = confirmed.as_ref().map_or(&title, |(name, _)| name);
        sqlx::query(
            r#"
            UPDATE media_items
            SET item_kind = 'ebook',
                client_tab = 'read',
                identification_state = $6,
                title = $2,
                sort_title = $3,
                overview = COALESCE($4, overview),
                poster_artifact_id = COALESCE($5, poster_artifact_id),
                external_ids = CASE WHEN $7 THEN external_ids || '{"prism_order_guess": true}'
                                    ELSE external_ids - 'prism_order_guess' END,
                updated_at = NOW()
            WHERE id = $1
            "#,
        )
        .bind(item_id)
        .bind(title)
        .bind(title.to_ascii_lowercase())
        .bind(&scan.description)
        .bind(poster_id)
        .bind(id_state.as_str())
        .bind(unordered.is_some() && confirmed.is_none())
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
        if let (Some(archive), Some(pages)) = (&scan.archive_format, &scan.comic_pages) {
            phase2_repo::set_comic_details(
                state.db.pool(),
                item_id,
                archive,
                scan.reading_direction.as_deref().unwrap_or("ltr"),
                &serde_json::to_value(pages).unwrap_or_else(|_| serde_json::json!([])),
            )
            .await?;
        }

        state.emit(ServerEvent::ItemIdentified {
            item_id,
            library_id,
            title: title.clone(),
        });
        if look_up {
            lookups.push(item_id);
        }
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
    crate::online_match::enqueue(state, &lookups).await?;
    Ok(true)
}
