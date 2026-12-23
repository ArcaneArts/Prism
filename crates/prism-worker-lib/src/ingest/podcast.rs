use std::path::Path;

use prism_core::{DetectedKind, PrismError, ProcessingState, Result};
use prism_db::repos::{catalog as catalog_repo, phase2 as phase2_repo};
use prism_media::{
    classify_owned_media, clean_episode_title, parse_podcast_path, MediaProbeResult,
    OwnedMediaClassification, ParsedPodcastName,
};
use prism_protocol::ServerEvent;
use uuid::Uuid;

use super::audio::AudioCtx;
use crate::state::WorkerState;

/// Files an audio-only podcast episode (Listen) under its show.
pub(super) async fn ingest_audio_podcast_episode(
    ctx: &AudioCtx<'_>,
    item_id: Uuid,
    library_id: Uuid,
) -> Result<()> {
    let AudioCtx {
        state,
        obj,
        scan,
        poster_id,
        fallback_title,
        ..
    } = *ctx;
    let named = parse_podcast_path(&obj.relative_path);
    let show_name = scan.album.clone().or_else(|| named.show.clone());
    let episode = episode_name(&obj.filename, scan.title.as_deref(), show_name.as_deref());
    let title = if episode.title.trim().is_empty() {
        fallback_title.clone()
    } else {
        episode.title.clone()
    };
    sqlx::query(
        r#"
        UPDATE media_items
        SET item_kind = 'podcast_episode',
            client_tab = 'listen',
            identification_state = 'matched',
            title = $2,
            sort_title = $3,
            overview = COALESCE($4, overview),
            year = COALESCE($5, year),
            duration_ms = COALESCE($6, duration_ms),
            poster_artifact_id = COALESCE($7, poster_artifact_id),
            updated_at = NOW()
        WHERE id = $1
        "#,
    )
    .bind(item_id)
    .bind(&title)
    .bind(title.to_ascii_lowercase())
    .bind(&scan.comment)
    .bind(scan.year)
    .bind(scan.duration_ms)
    .bind(poster_id)
    .execute(state.db.pool())
    .await
    .map_err(|e| PrismError::Database(format!("update audio podcast failed: {e}")))?;

    phase2_repo::upsert_podcast_episode_details(
        state.db.pool(),
        item_id,
        show_name.as_deref(),
        scan.track_number.or(episode.episode),
        scan.disc_number.or(episode.season),
        episode.published.as_deref(),
        false,
        scan.comment.as_deref(),
    )
    .await?;
    state.emit(ServerEvent::ItemIdentified {
        item_id,
        library_id,
        title,
    });
    crate::online_match::enqueue(state, &[item_id]).await?;
    Ok(())
}

/// The episode's title (its tag, else its file name) without the show's name, number or date.
fn episode_name(filename: &str, tag_title: Option<&str>, show: Option<&str>) -> ParsedPodcastName {
    let stem = Path::new(filename)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(filename);
    clean_episode_title(tag_title.unwrap_or(stem), show)
}

/// Classifies and stores an owned Video Podcast (routed into the `Watch` tab!).
pub async fn ingest_video_podcast_if_applicable(
    state: &WorkerState,
    obj: &catalog_repo::SourceObjectRow,
    probe: Option<&MediaProbeResult>,
    pending_items: &[(Uuid, Uuid)],
) -> Result<bool> {
    let mut matched = false;
    let fallback_title = super::file_stem_title(&obj.filename);
    let tagged = probe.and_then(|p| {
        prism_media::podcast_name::tagged_video_podcast(&p.raw_json, &obj.relative_path)
    });
    let has_podcast_tag = tagged.is_some();
    let episode = tagged.unwrap_or_else(|| parse_podcast_path(&obj.relative_path));
    let title = if episode.title.trim().is_empty() {
        fallback_title.clone()
    } else {
        episode.title.clone()
    };

    for &(item_id, library_id) in pending_items {
        if !has_podcast_tag {
            let lib_ct: Option<String> =
                sqlx::query_scalar("SELECT content_type FROM libraries WHERE id = $1")
                    .bind(library_id)
                    .fetch_optional(state.db.pool())
                    .await
                    .map_err(|e| {
                        PrismError::Database(format!("lookup library content_type failed: {e}"))
                    })?;
            let cls = classify_owned_media(
                &obj.relative_path,
                DetectedKind::Video,
                None,
                lib_ct.as_deref(),
            );
            if cls != OwnedMediaClassification::VideoPodcast {
                continue;
            }
        }
        sqlx::query(
            r#"
            UPDATE media_items
            SET item_kind = 'podcast_episode',
                client_tab = 'watch',
                identification_state = 'matched',
                title = $2,
                sort_title = $3,
                duration_ms = COALESCE($4, duration_ms),
                updated_at = NOW()
            WHERE id = $1
            "#,
        )
        .bind(item_id)
        .bind(&title)
        .bind(title.to_ascii_lowercase())
        .bind(probe.and_then(|p| p.duration_ms))
        .execute(state.db.pool())
        .await
        .map_err(|e| PrismError::Database(format!("update video podcast item failed: {e}")))?;

        phase2_repo::upsert_podcast_episode_details(
            state.db.pool(),
            item_id,
            episode.show.as_deref(),
            episode.episode,
            episode.season,
            episode.published.as_deref(),
            true,
            None,
        )
        .await?;

        state.emit(ServerEvent::ItemIdentified {
            item_id,
            library_id,
            title: title.clone(),
        });
        crate::online_match::enqueue(state, &[item_id]).await?;
        matched = true;
    }

    if matched {
        catalog_repo::update_source_object_processing(
            state.db.pool(),
            obj.id,
            ProcessingState::Ready,
            None,
            None,
            None,
        )
        .await?;
    }
    Ok(matched)
}
