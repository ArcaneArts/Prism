use std::path::Path;

use prism_core::{ArtifactKind, DetectedKind, PrismError, ProcessingState, Result};
use prism_db::repos::{catalog as catalog_repo, phase2 as phase2_repo};
use prism_media::{
    classify_owned_media, scan_audio_file, AudioScanResult, OwnedMediaClassification,
};
use prism_protocol::ServerEvent;
use uuid::Uuid;

use super::artwork::cache_inline_artwork;
use crate::state::WorkerState;

/// What every per-kind audio ingest step needs about the file being ingested.
#[derive(Clone, Copy)]
pub(super) struct AudioCtx<'a> {
    pub state: &'a WorkerState,
    pub obj: &'a catalog_repo::SourceObjectRow,
    pub local_path: &'a Path,
    pub scan: &'a AudioScanResult,
    pub poster_id: Option<Uuid>,
    pub fallback_title: &'a String,
}

/// Scans a local audio file via pure-Rust `lofty`/`symphonia` and organizes it into
/// Music (`Album -> Track`), Audiobook (single-file or multi-file folder virtual timeline),
/// or Audio-Only Podcast (`Listen` tab) — strictly in Postgres with ZERO file moving!
pub async fn ingest_local_audio_object(
    state: &WorkerState,
    obj: &catalog_repo::SourceObjectRow,
    local_path: &Path,
    fingerprint: &str,
    pending_items: &[(Uuid, Uuid)],
) -> Result<bool> {
    let scan = scan_audio_file(local_path)?;

    // Update media_files technical metadata without needing ffprobe
    sqlx::query(
        r#"
        UPDATE media_files
        SET container = COALESCE($2, container),
            audio_codec = COALESCE($3, audio_codec),
            bitrate_bps = COALESCE($4, bitrate_bps),
            sample_rate = COALESCE($5, sample_rate),
            bit_depth = COALESCE($6, bit_depth),
            channels = COALESCE($7, channels)
        WHERE source_object_id = $1
        "#,
    )
    .bind(obj.id)
    .bind(&scan.container)
    .bind(&scan.codec)
    .bind(scan.bitrate_bps)
    .bind(scan.sample_rate)
    .bind(scan.bit_depth)
    .bind(scan.channels)
    .execute(state.db.pool())
    .await
    .map_err(|e| PrismError::Database(format!("update audio media_files failed: {e}")))?;

    // Extract artwork from embedded tag or sibling folder cover
    let poster_id = if let Some((ref mime, ref bytes)) = scan.embedded_cover {
        cache_inline_artwork(
            state,
            &format!("audio-cover:{fingerprint}"),
            ArtifactKind::Poster,
            mime,
            bytes,
        )
        .await
        .ok()
    } else if let Some(ref folder_cover) = scan.folder_cover_path {
        if let Ok(bytes) = tokio::fs::read(folder_cover).await {
            let mime = if folder_cover
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("png"))
            {
                "image/png"
            } else {
                "image/jpeg"
            };
            let folder_fp = format!(
                "folder-cover:{}",
                blake3::hash(folder_cover.to_string_lossy().as_bytes()).to_hex()
            );
            cache_inline_artwork(state, &folder_fp, ArtifactKind::Poster, mime, &bytes)
                .await
                .ok()
        } else {
            None
        }
    } else {
        None
    };

    let fallback_title = super::file_stem_title(&obj.filename);
    let ctx = AudioCtx {
        state,
        obj,
        local_path,
        scan: &scan,
        poster_id,
        fallback_title: &fallback_title,
    };

    // Music with neither a title nor an artist tag: AcoustID candidates (when enabled).
    let mut untagged_tracks: Vec<Uuid> = Vec::new();
    for &(item_id, library_id) in pending_items {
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
            DetectedKind::Audio,
            Some(&scan),
            lib_ct.as_deref(),
        );

        match cls {
            OwnedMediaClassification::MusicTrack => {
                if ingest_music_track(&ctx, item_id, library_id).await? {
                    untagged_tracks.push(item_id);
                }
            }
            OwnedMediaClassification::Audiobook => {
                super::audiobook::ingest_audiobook_file(&ctx, item_id, library_id).await?;
            }
            OwnedMediaClassification::AudioPodcast => {
                super::podcast::ingest_audio_podcast_episode(&ctx, item_id, library_id).await?;
            }
            _ => {}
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
    crate::fingerprinting::on_untagged_tracks(state, obj.id, &untagged_tracks).await?;
    Ok(true)
}

/// Files a track under its album (created on first sight). Returns true when the file has
/// neither a title nor an artist tag, i.e. it is a candidate for audio fingerprinting.
async fn ingest_music_track(ctx: &AudioCtx<'_>, item_id: Uuid, library_id: Uuid) -> Result<bool> {
    let AudioCtx {
        state,
        obj,
        scan,
        poster_id,
        fallback_title,
        ..
    } = *ctx;
    let untagged = scan.title.is_none() && scan.artist.is_none() && scan.album_artist.is_none();
    let title = scan.title.clone().unwrap_or_else(|| fallback_title.clone());
    let artist = scan
        .artist
        .clone()
        .or_else(|| scan.album_artist.clone())
        .unwrap_or_else(|| "Unknown Artist".into());
    let album_artist = scan.album_artist.clone().unwrap_or_else(|| artist.clone());
    let album_name = scan.album.clone().unwrap_or_else(|| {
        Path::new(&obj.relative_path)
            .parent()
            .and_then(|p| p.file_name())
            .and_then(|s| s.to_str())
            .unwrap_or("Singles")
            .to_string()
    });

    let album_id = ensure_music_album(
        state,
        library_id,
        &album_name,
        &album_artist,
        scan.year,
        poster_id,
    )
    .await?;

    sqlx::query(
        r#"
        UPDATE media_items
        SET parent_id = $2,
            item_kind = 'track',
            client_tab = 'listen',
            identification_state = 'matched',
            title = $3,
            sort_title = $4,
            year = COALESCE($5, year),
            duration_ms = COALESCE($6, duration_ms),
            poster_artifact_id = COALESCE($7, poster_artifact_id),
            updated_at = NOW()
        WHERE id = $1
        "#,
    )
    .bind(item_id)
    .bind(album_id)
    .bind(&title)
    .bind(title.to_ascii_lowercase())
    .bind(scan.year)
    .bind(scan.duration_ms)
    .bind(poster_id)
    .execute(state.db.pool())
    .await
    .map_err(|e| PrismError::Database(format!("update music track item failed: {e}")))?;

    phase2_repo::upsert_music_track_details(
        state.db.pool(),
        item_id,
        Some(&artist),
        Some(&album_artist),
        Some(&album_name),
        scan.track_number,
        scan.disc_number,
        scan.replaygain_track_db,
        scan.replaygain_album_db,
        scan.lyrics_text.as_deref(),
        scan.lyrics_lrc.as_deref(),
        scan.sample_rate,
        scan.bit_depth,
        scan.channels,
    )
    .await?;
    crate::analysis::enqueue_loudness_for_item(state, item_id).await?;

    state.emit(ServerEvent::ItemIdentified {
        item_id,
        library_id,
        title,
    });
    Ok(untagged)
}

async fn ensure_music_album(
    state: &WorkerState,
    library_id: Uuid,
    album_name: &str,
    artist_name: &str,
    year: Option<i32>,
    poster_id: Option<Uuid>,
) -> Result<Uuid> {
    let existing: Option<Uuid> = sqlx::query_scalar(
        r#"
        SELECT mi.id
        FROM media_items mi
        JOIN music_album_details mad ON mad.item_id = mi.id
        WHERE mi.library_id = $1
          AND mi.item_kind = 'album'
          AND LOWER(mi.title) = LOWER($2)
          AND LOWER(mad.artist_name) = LOWER($3)
        LIMIT 1
        "#,
    )
    .bind(library_id)
    .bind(album_name)
    .bind(artist_name)
    .fetch_optional(state.db.pool())
    .await
    .map_err(|e| PrismError::Database(format!("lookup music album failed: {e}")))?;

    if let Some(id) = existing {
        if let Some(pid) = poster_id {
            let _ = sqlx::query(
                "UPDATE media_items SET poster_artifact_id = COALESCE(poster_artifact_id, $2) WHERE id = $1",
            )
            .bind(id)
            .bind(pid)
            .execute(state.db.pool())
            .await;
        }
        return Ok(id);
    }

    let id = prism_core::new_id();
    sqlx::query(
        r#"
        INSERT INTO media_items (id, library_id, item_kind, client_tab, identification_state, title, sort_title, year, poster_artifact_id)
        VALUES ($1, $2, 'album', 'listen', 'matched', $3, $4, $5, $6)
        "#,
    )
    .bind(id)
    .bind(library_id)
    .bind(album_name)
    .bind(album_name.to_ascii_lowercase())
    .bind(year)
    .bind(poster_id)
    .execute(state.db.pool())
    .await
    .map_err(|e| PrismError::Database(format!("insert music album failed: {e}")))?;

    phase2_repo::upsert_music_album_details(
        state.db.pool(),
        id,
        artist_name,
        Some("album"),
        None,
        None,
        None,
        None,
    )
    .await?;
    Ok(id)
}
