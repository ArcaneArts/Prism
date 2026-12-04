use prism_core::{ArtifactKind, PrismError, Result};
use prism_db::repos::catalog as catalog_repo;
use uuid::Uuid;

use crate::state::WorkerState;

pub async fn cache_inline_artwork(
    state: &WorkerState,
    fingerprint: &str,
    kind: ArtifactKind,
    mime: &str,
    bytes: &[u8],
) -> Result<Uuid> {
    let existing: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM content_artifacts WHERE content_fingerprint = $1 AND artifact_kind = $2",
    )
    .bind(fingerprint)
    .bind(kind.as_str())
    .fetch_optional(state.db.pool())
    .await
    .map_err(|e| PrismError::Database(format!("lookup artwork artifact failed: {e}")))?;
    if let Some(id) = existing {
        return Ok(id);
    }

    let ext = if mime.contains("png") {
        "png"
    } else if mime.contains("webp") {
        "webp"
    } else {
        "jpg"
    };
    let art_dir = state.artifacts_dir.join("artwork");
    tokio::fs::create_dir_all(&art_dir)
        .await
        .map_err(|e| PrismError::Internal(format!("create artwork dir failed: {e}")))?;
    let safe_fp = fingerprint.replace([':', '/', '\\'], "_");
    let path = art_dir.join(format!("{safe_fp}_{}.{ext}", kind.as_str()));
    tokio::fs::write(&path, bytes)
        .await
        .map_err(|e| PrismError::Internal(format!("write artwork failed: {e}")))?;

    let row = catalog_repo::upsert_content_artifact(
        state.db.pool(),
        fingerprint,
        kind,
        mime,
        None,
        None,
        &path.to_string_lossy(),
        bytes.len() as i64,
    )
    .await?;
    Ok(row.id)
}
