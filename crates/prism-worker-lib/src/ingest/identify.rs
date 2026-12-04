use std::path::Path;

use prism_core::{ClientTab, IdentificationState, ItemKind, PrismError, Result};
use prism_db::repos::{catalog as catalog_repo, phase2 as phase2_repo};
use prism_protocol::{IdentifyItemRequest, ServerEvent};
use uuid::Uuid;

use crate::state::WorkerState;

/// Applies manual or pre-upload ("Import All") identification for Music, Audiobooks, Podcasts, and Ebooks.
pub async fn apply_owned_media_identification(
    state: &WorkerState,
    item: &catalog_repo::MediaItemRow,
    req: &IdentifyItemRequest,
    is_manual: bool,
) -> Result<Uuid> {
    let id_state = if is_manual {
        IdentificationState::Manual
    } else {
        IdentificationState::Matched
    };
    let title = req
        .title
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| item.title.clone());
    let ext_ids = serde_json::json!({ &req.provider: &req.external_id });

    // Inspect linked file extension so Video Podcasts route to Watch and Ebooks store format ('epub'/'pdf')
    let linked_files = catalog_repo::list_media_files_for_item(state.db.pool(), item.id).await?;
    let first_ext = linked_files
        .first()
        .and_then(|f| Path::new(&f.filename).extension())
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    let is_video_ext = matches!(
        first_ext.as_str(),
        "mp4" | "mkv" | "webm" | "mov" | "avi" | "m4v"
    );

    let (client_tab, target_kind) = match req.item_kind {
        ItemKind::Track | ItemKind::Album | ItemKind::Artist => (ClientTab::Listen, req.item_kind),
        ItemKind::Audiobook => (ClientTab::Listen, ItemKind::Audiobook),
        ItemKind::PodcastEpisode | ItemKind::PodcastShow => (
            if is_video_ext {
                ClientTab::Watch
            } else {
                ClientTab::Listen
            },
            req.item_kind,
        ),
        ItemKind::Ebook => (ClientTab::Read, ItemKind::Ebook),
        other => (other.default_tab(), other),
    };

    sqlx::query(
        r#"
        UPDATE media_items
        SET item_kind = $2,
            client_tab = $3,
            identification_state = $4,
            title = $5,
            sort_title = $6,
            year = COALESCE($7, year),
            external_ids = $8,
            metadata_locked = $9,
            updated_at = NOW()
        WHERE id = $1
        "#,
    )
    .bind(item.id)
    .bind(target_kind.as_str())
    .bind(client_tab.as_str())
    .bind(id_state.as_str())
    .bind(&title)
    .bind(title.to_ascii_lowercase())
    .bind(req.year)
    .bind(&ext_ids)
    .bind(is_manual)
    .execute(state.db.pool())
    .await
    .map_err(|e| PrismError::Database(format!("apply owned-media identification failed: {e}")))?;

    match target_kind {
        ItemKind::Track => {
            phase2_repo::upsert_music_track_details(
                state.db.pool(),
                item.id,
                None,
                None,
                None,
                req.episode_number,
                req.season_number,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
            )
            .await?;
            crate::analysis::enqueue_loudness_for_item(state, item.id).await?;
        }
        ItemKind::Album => {
            phase2_repo::upsert_music_album_details(
                state.db.pool(),
                item.id,
                "Unknown Artist",
                Some("album"),
                None,
                if req.provider == "musicbrainz" {
                    Some(req.external_id.as_str())
                } else {
                    None
                },
                None,
                None,
            )
            .await?;
        }
        ItemKind::Audiobook => {
            phase2_repo::upsert_audiobook_details(
                state.db.pool(),
                item.id,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                false,
                1,
                1.0,
            )
            .await?;
        }
        ItemKind::PodcastEpisode => {
            phase2_repo::upsert_podcast_episode_details(
                state.db.pool(),
                item.id,
                None,
                req.episode_number,
                req.season_number,
                None,
                is_video_ext,
                None,
            )
            .await?;
        }
        ItemKind::Ebook => {
            let fmt = if first_ext == "pdf" { "pdf" } else { "epub" };
            phase2_repo::upsert_ebook_details(
                state.db.pool(),
                item.id,
                fmt,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                false,
                &serde_json::json!([]),
            )
            .await?;
        }
        _ => {}
    }

    sqlx::query(
        r#"
        UPDATE source_objects
        SET processing_state = 'ready', updated_at = NOW()
        WHERE id IN (SELECT source_object_id FROM media_files WHERE item_id = $1)
        "#,
    )
    .bind(item.id)
    .execute(state.db.pool())
    .await
    .map_err(|e| PrismError::Database(format!("mark objects ready failed: {e}")))?;

    state.emit(ServerEvent::ItemIdentified {
        item_id: item.id,
        library_id: item.library_id,
        title,
    });
    Ok(item.id)
}
