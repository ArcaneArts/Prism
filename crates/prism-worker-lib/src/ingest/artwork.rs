use prism_core::{ArtifactKind, PrismError, Result};
use prism_db::repos::catalog as catalog_repo;
use uuid::Uuid;

use crate::state::WorkerState;

/// Largest picture accepted (a phone photo fits).
pub const MAX_IMAGE_BYTES: usize = 12 * 1024 * 1024;

/// The image type, read from the file's first bytes (the declared type isn't trusted).
pub(crate) fn sniff_image(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("image/gif")
    } else {
        None
    }
}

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
