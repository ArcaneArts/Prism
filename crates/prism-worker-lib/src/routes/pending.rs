//! `GET /api/v1/pending`: files that still need identifying, with what ingest made of them and the
//! strongest suggestion, so Import → Pending can offer a one-click accept.

use axum::extract::State;
use axum::Json;
use prism_db::repos::{catalog as catalog_repo, fingerprints as fp_repo};
use prism_protocol::PendingObjectDto;

use crate::auth::AuthUser;
use crate::error::AppResult;
use crate::routes::catalog::{parse_detected_kind, parse_item_kind, parse_processing_state};
use crate::routes::fingerprints::suggestion_dto;
use crate::state::WorkerState;

/// Placeholder artists ingest files untagged music under; they say nothing to search with.
const PLACEHOLDER_ARTISTS: [&str; 2] = ["Unknown Artist", "Various Artists"];

pub async fn list_pending(
    State(state): State<WorkerState>,
    auth: AuthUser,
) -> AppResult<Json<Vec<PendingObjectDto>>> {
    let lib_ids = state.accessible_library_ids(&auth.user).await?;
    if auth.restrictions(&state).await?.is_restricted() {
        return Ok(Json(Vec::new()));
    }
    let pool = state.db.pool();
    let rows = catalog_repo::list_pending_objects_for_libraries(pool, &lib_ids).await?;
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        let top_suggestion = if r.suggestion_count > 0 {
            fp_repo::list_suggestions(pool, r.source_object_id)
                .await?
                .first()
                .map(suggestion_dto)
        } else {
            None
        };
        out.push(PendingObjectDto {
            source_object_id: r.source_object_id,
            item_id: r.item_id,
            library_id: r.library_id,
            source_id: r.source_id,
            filename: r.filename,
            relative_path: r.relative_path,
            size_bytes: r.size_bytes,
            detected_kind: parse_detected_kind(&r.detected_kind),
            processing_state: parse_processing_state(&r.processing_state),
            processing_error: r.processing_error,
            discovered_at: r.discovered_at,
            suggestion_count: r.suggestion_count,
            item_kind: r.item_kind.as_deref().map(parse_item_kind),
            guess_title: r.guess_title,
            guess_artist: r
                .guess_artist
                .filter(|a| !a.trim().is_empty() && !PLACEHOLDER_ARTISTS.contains(&a.as_str())),
            top_suggestion,
        });
    }
    Ok(Json(out))
}
