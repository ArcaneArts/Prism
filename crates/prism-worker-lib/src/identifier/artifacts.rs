//! Provider artwork and trickplay sprites, cached as content artifacts.

use std::path::Path;

use prism_core::{ArtifactKind, PrismError, Result};
use prism_db::repos::catalog as catalog_repo;
use prism_media::generate_trickplay_for_local_file;
use tracing::warn;
use uuid::Uuid;

use crate::state::WorkerState;

pub(crate) async fn cache_remote_artwork(
    state: &WorkerState,
    fingerprint: &str,
    kind: ArtifactKind,
    url: &str,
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
    crate::activity::step(Some("Fetching artwork"));

    let (bytes, mime) = prism_media::web::download_image(&prism_media::web::client(), url).await?;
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
    let safe_fp = fingerprint.replace(':', "_");
    let path = art_dir.join(format!("{safe_fp}_{}.{ext}", kind.as_str()));
    tokio::fs::write(&path, &bytes)
        .await
        .map_err(|e| PrismError::Internal(format!("write artwork failed: {e}")))?;

    let row = catalog_repo::upsert_content_artifact(
        state.db.pool(),
        fingerprint,
        kind,
        &mime,
        None,
        None,
        &path.to_string_lossy(),
        bytes.len() as i64,
    )
    .await?;
    Ok(row.id)
}

pub(super) async fn ensure_trickplay_artifacts(
    state: &WorkerState,
    source_object_id: Uuid,
    fingerprint: &str,
    local_path: &Path,
    duration_ms: i64,
) -> Result<()> {
    let sprite_placeholder = format!("trickplay-{fingerprint}");
    let sprite_row = catalog_repo::upsert_content_artifact(
        state.db.pool(),
        fingerprint,
        ArtifactKind::Trickplay,
        "image/jpeg",
        None,
        None,
        &state
            .artifacts_dir
            .join("trickplay")
            .join(format!("{fingerprint}.jpg"))
            .to_string_lossy(),
        0,
    )
    .await?;

    let sprite_url = format!("/api/v1/artifacts/{}", sprite_row.id);
    match generate_trickplay_for_local_file(
        local_path,
        &state.artifacts_dir,
        fingerprint,
        duration_ms,
        &sprite_url,
    )
    .await
    {
        Ok(tp) => {
            let sprite_row = catalog_repo::upsert_content_artifact(
                state.db.pool(),
                fingerprint,
                ArtifactKind::Trickplay,
                "image/jpeg",
                None,
                None,
                &tp.sprite_path.to_string_lossy(),
                tp.sprite_size as i64,
            )
            .await?;
            let vtt_row = catalog_repo::upsert_content_artifact(
                state.db.pool(),
                fingerprint,
                ArtifactKind::TrickplayVtt,
                "text/vtt; charset=utf-8",
                None,
                None,
                &tp.vtt_path.to_string_lossy(),
                tp.vtt_size as i64,
            )
            .await?;
            let _ = sqlx::query(
                r#"
                UPDATE media_items
                SET trickplay_sprite_artifact_id = $2,
                    trickplay_vtt_artifact_id = $3,
                    updated_at = NOW()
                WHERE id IN (SELECT item_id FROM media_files WHERE source_object_id = $1 AND role = 'primary')
                "#,
            )
            .bind(source_object_id)
            .bind(sprite_row.id)
            .bind(vtt_row.id)
            .execute(state.db.pool())
            .await;
            let _ = sprite_placeholder;
        }
        Err(e) => {
            warn!(error = %e, "trickplay generation skipped");
        }
    }
    Ok(())
}
