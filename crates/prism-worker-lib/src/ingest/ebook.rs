use std::path::Path;

use prism_core::{ArtifactKind, IdentificationState, PrismError, ProcessingState, Result};
use prism_db::repos::{catalog as catalog_repo, phase2 as phase2_repo};
use prism_media::{is_opaque_name, scan_ebook_file, EbookScanResult};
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
    ingest_ebook(state, obj, &scan, fingerprint, pending_items).await
}

/// Files a cloud-only ebook from its file name alone, without downloading it. Its metadata, cover
/// and contents are read if and when the cloud lane downloads it.
pub async fn ingest_named_ebook_object(
    state: &WorkerState,
    obj: &catalog_repo::SourceObjectRow,
    pending_items: &[(Uuid, Uuid)],
) -> Result<bool> {
    let format = Path::new(&obj.filename)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("pdf")
        .to_ascii_lowercase();
    let scan = EbookScanResult {
        format,
        ..Default::default()
    };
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

    let (title, needs_review) = ebook_title(scan.title.as_deref(), &obj.filename, &scan.format);
    // A book with no usable title is still filed in Read, and listed in Pending to be identified.
    let id_state = if needs_review {
        IdentificationState::Uncategorized
    } else {
        IdentificationState::Matched
    };
    let toc_json = serde_json::to_value(&scan.toc).unwrap_or_else(|_| serde_json::json!([]));
    // A titled book with no author or no cover is looked up online.
    let look_up = !needs_review && (scan.author.is_none() || poster_id.is_none());
    let mut lookups = Vec::new();

    for &(item_id, library_id) in pending_items {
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
                updated_at = NOW()
            WHERE id = $1
            "#,
        )
        .bind(item_id)
        .bind(&title)
        .bind(title.to_ascii_lowercase())
        .bind(&scan.description)
        .bind(poster_id)
        .bind(id_state.as_str())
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

/// The title to file a book under, and whether it still needs identifying. Metadata titles win;
/// then the file name, unless it is a machine id (`01M7TQ…-export.pdf`), in which case the book
/// is "Untitled PDF" until someone identifies it.
fn ebook_title(scanned: Option<&str>, filename: &str, format: &str) -> (String, bool) {
    if let Some(t) = scanned
        .map(str::trim)
        .filter(|t| !t.is_empty() && !is_opaque_name(t))
    {
        return (t.to_string(), false);
    }
    let stem = super::file_stem_title(filename);
    if !is_opaque_name(&stem) {
        let readable = stem.replace('_', " ");
        return (
            readable.split_whitespace().collect::<Vec<_>>().join(" "),
            false,
        );
    }
    (format!("Untitled {}", format.to_ascii_uppercase()), true)
}

#[cfg(test)]
mod tests {
    use super::ebook_title;

    #[test]
    fn titles_from_metadata_then_name_then_untitled() {
        assert_eq!(
            ebook_title(Some("Moby Dick"), "x.epub", "epub"),
            ("Moby Dick".into(), false)
        );
        assert_eq!(
            ebook_title(None, "Sample_Guide.pdf", "pdf"),
            ("Sample Guide".into(), false)
        );
        assert_eq!(
            ebook_title(None, "01M7TQ62A898AZ6JAVFW7H45AW-export.pdf", "pdf"),
            ("Untitled PDF".into(), true)
        );
        assert_eq!(
            ebook_title(
                Some("3f2504e0-4f89-11d3-9a0c-0305e82c3301"),
                "scan_0001.epub",
                "epub"
            ),
            ("Untitled EPUB".into(), true)
        );
    }
}
