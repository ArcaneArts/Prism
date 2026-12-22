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
            -- The chosen catalog's id replaces the old match's; Prism's own markers stay.
            external_ids = (SELECT COALESCE(jsonb_object_agg(e.key, e.value), '{}'::jsonb)
                              FROM jsonb_each(media_items.external_ids) e
                             WHERE e.key LIKE 'prism\_%' AND ($2 <> 'ebook' OR e.key <> 'prism_order_guess')) || $8,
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

    let person = req
        .person
        .as_deref()
        .map(str::trim)
        .filter(|p| !p.is_empty());
    match target_kind {
        ItemKind::Track => {
            phase2_repo::upsert_music_track_details(
                state.db.pool(),
                item.id,
                person,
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
            let mbid = (req.provider == "musicbrainz").then_some(req.external_id.as_str());
            sqlx::query(
                "INSERT INTO music_album_details (item_id, artist_name, release_type, musicbrainz_release_id)
                 VALUES ($1, COALESCE($2, 'Unknown Artist'), 'album', $3)
                 ON CONFLICT (item_id) DO UPDATE
                 SET artist_name = COALESCE($2, music_album_details.artist_name),
                     musicbrainz_release_id = COALESCE($3, music_album_details.musicbrainz_release_id)",
            )
            .bind(item.id)
            .bind(person)
            .bind(mbid)
            .execute(state.db.pool())
            .await
            .map_err(|e| PrismError::Database(format!("identify album: {e}")))?;
            // The album's songs follow its name and artist.
            sqlx::query(
                "UPDATE music_track_details
                 SET album_name = $2, album_artist = COALESCE($3, album_artist)
                 WHERE item_id IN (SELECT id FROM media_items WHERE parent_id = $1)",
            )
            .bind(item.id)
            .bind(&title)
            .bind(person)
            .execute(state.db.pool())
            .await
            .map_err(|e| PrismError::Database(format!("identify album songs: {e}")))?;
        }
        ItemKind::Audiobook => {
            // Chapters, parts and the rest read from the files stay.
            sqlx::query(
                "INSERT INTO audiobook_details (item_id, author) VALUES ($1, $2)
                 ON CONFLICT (item_id) DO UPDATE
                 SET author = COALESCE($2, audiobook_details.author)",
            )
            .bind(item.id)
            .bind(person)
            .execute(state.db.pool())
            .await
            .map_err(|e| PrismError::Database(format!("identify audiobook: {e}")))?;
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
            // The format, DRM and contents read from the file stay.
            let fmt = if first_ext == "pdf" { "pdf" } else { "epub" };
            sqlx::query(
                "INSERT INTO ebook_details (item_id, format, author) VALUES ($1, $2, $3)
                 ON CONFLICT (item_id) DO UPDATE
                 SET author = COALESCE($3, ebook_details.author)",
            )
            .bind(item.id)
            .bind(fmt)
            .bind(person)
            .execute(state.db.pool())
            .await
            .map_err(|e| PrismError::Database(format!("identify ebook: {e}")))?;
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

    if let Some((fingerprint, url)) = chosen_cover(state, req).await {
        match crate::identifier::cache_remote_artwork(
            state,
            &fingerprint,
            prism_core::ArtifactKind::Poster,
            &url,
        )
        .await
        {
            Ok(poster) => {
                sqlx::query("UPDATE media_items SET poster_artifact_id = $2 WHERE id = $1")
                    .bind(item.id)
                    .bind(poster)
                    .execute(state.db.pool())
                    .await
                    .map_err(|e| PrismError::Database(format!("set chosen cover: {e}")))?;
            }
            Err(e) => {
                tracing::warn!(item_id = %item.id, error = %e, "chosen cover download failed")
            }
        }
    }

    state.emit(ServerEvent::ItemIdentified {
        item_id: item.id,
        library_id: item.library_id,
        title,
    });
    Ok(item.id)
}

/// The cover of the chosen release or book, looked up by its id (never a URL from the client).
async fn chosen_cover(state: &WorkerState, req: &IdentifyItemRequest) -> Option<(String, String)> {
    match (req.provider.as_str(), req.item_kind) {
        ("musicbrainz", ItemKind::Album) => {
            let art = crate::routes::identify::build_musicbrainz_client(state)
                .release_art(&req.external_id)
                .await
                .ok()?;
            let first = art.into_iter().next()?;
            Some((format!("musicbrainz:cover:{}", req.external_id), first.url))
        }
        ("openlibrary", ItemKind::Ebook | ItemKind::Audiobook) => {
            let covers = crate::routes::identify::build_openlibrary_client(state)
                .work_covers(&req.external_id)
                .await
                .ok()?;
            let first = covers.into_iter().next()?;
            Some((format!("openlibrary:cover:{}", req.external_id), first.url))
        }
        _ => None,
    }
}
