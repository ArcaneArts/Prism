use std::path::Path;

use prism_core::{
    ArtifactKind, ClientTab, DetectedKind, IdentificationState, ItemKind, MediaFileRole,
    PrismError, ProcessingState, Result,
};
use prism_db::repos::{catalog as catalog_repo, phase2 as phase2_repo};
use prism_media::{
    classify_owned_media, parse_audiobook_sidecar, scan_audio_file, scan_ebook_file,
    MediaProbeResult, OwnedMediaClassification,
};
use prism_protocol::{IdentifyItemRequest, ServerEvent};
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

    let fallback_title = Path::new(&obj.filename)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(&obj.filename)
        .to_string();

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
                if scan.title.is_none() && scan.artist.is_none() && scan.album_artist.is_none() {
                    untagged_tracks.push(item_id);
                }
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
                .map_err(|e| {
                    PrismError::Database(format!("update music track item failed: {e}"))
                })?;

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
            }
            OwnedMediaClassification::Audiobook => {
                let parent_dir = local_path.parent();
                let sidecar = parent_dir.and_then(parse_audiobook_sidecar);
                let rel_parent = Path::new(&obj.relative_path)
                    .parent()
                    .and_then(|p| p.to_str())
                    .unwrap_or("");
                let is_folder_book = sidecar.is_some()
                    || (!rel_parent.is_empty()
                        && !rel_parent.eq_ignore_ascii_case("audiobooks")
                        && !obj.filename.to_ascii_lowercase().ends_with(".m4b"));

                let book_title = sidecar
                    .as_ref()
                    .and_then(|s| s.title.clone())
                    .or_else(|| scan.album.clone())
                    .or_else(|| {
                        if is_folder_book {
                            Path::new(rel_parent)
                                .file_name()
                                .and_then(|s| s.to_str())
                                .map(ToString::to_string)
                        } else {
                            None
                        }
                    })
                    .unwrap_or_else(|| fallback_title.clone());
                let author = sidecar
                    .as_ref()
                    .and_then(|s| s.author.clone())
                    .or_else(|| scan.artist.clone())
                    .or_else(|| scan.album_artist.clone());
                let narrator = sidecar.as_ref().and_then(|s| s.narrator.clone());
                let overview = sidecar
                    .as_ref()
                    .and_then(|s| s.description.clone())
                    .or_else(|| scan.comment.clone());
                let year = sidecar.as_ref().and_then(|s| s.year).or(scan.year);

                if is_folder_book {
                    // Merge multi-file folder audiobook into a single virtual Audiobook item without touching files!
                    let folder_key = format!("{}:{rel_parent}", obj.source_id);
                    let existing_book_id: Option<Uuid> = sqlx::query_scalar(
                        r#"
                        SELECT id FROM media_items
                        WHERE library_id = $1 AND item_kind = 'audiobook'
                          AND external_ids ->> 'prism_audiobook_folder' = $2
                        LIMIT 1
                        "#,
                    )
                    .bind(library_id)
                    .bind(&folder_key)
                    .fetch_optional(state.db.pool())
                    .await
                    .map_err(|e| {
                        PrismError::Database(format!("lookup folder audiobook failed: {e}"))
                    })?;

                    let book_id = if let Some(existing_id) = existing_book_id {
                        if existing_id != item_id {
                            // Re-link this part's media_file onto the unified Audiobook item and delete the temporary stub item!
                            sqlx::query(
                                r#"
                                UPDATE media_files
                                SET item_id = $2, role = $3, part_index = COALESCE($4, part_index)
                                WHERE source_object_id = $1 AND item_id = $5
                                "#,
                            )
                            .bind(obj.id)
                            .bind(existing_id)
                            .bind(MediaFileRole::AudiobookPart.as_str())
                            .bind(scan.track_number)
                            .bind(item_id)
                            .execute(state.db.pool())
                            .await
                            .map_err(|e| {
                                PrismError::Database(format!("relink audiobook part failed: {e}"))
                            })?;
                            let _ = sqlx::query("DELETE FROM media_items WHERE id = $1")
                                .bind(item_id)
                                .execute(state.db.pool())
                                .await;
                        }
                        existing_id
                    } else {
                        let ext_ids = serde_json::json!({ "prism_audiobook_folder": folder_key });
                        sqlx::query(
                            r#"
                            UPDATE media_items
                            SET item_kind = 'audiobook',
                                client_tab = 'listen',
                                identification_state = 'matched',
                                title = $2,
                                sort_title = $3,
                                overview = COALESCE($4, overview),
                                year = COALESCE($5, year),
                                external_ids = $6,
                                poster_artifact_id = COALESCE($7, poster_artifact_id),
                                updated_at = NOW()
                            WHERE id = $1
                            "#,
                        )
                        .bind(item_id)
                        .bind(&book_title)
                        .bind(book_title.to_ascii_lowercase())
                        .bind(&overview)
                        .bind(year)
                        .bind(&ext_ids)
                        .bind(poster_id)
                        .execute(state.db.pool())
                        .await
                        .map_err(|e| {
                            PrismError::Database(format!("promote folder audiobook failed: {e}"))
                        })?;
                        sqlx::query(
                            "UPDATE media_files SET role = $2, part_index = COALESCE($3, 1) WHERE source_object_id = $1 AND item_id = $4",
                        )
                        .bind(obj.id)
                        .bind(MediaFileRole::AudiobookPart.as_str())
                        .bind(scan.track_number)
                        .bind(item_id)
                        .execute(state.db.pool())
                        .await
                        .map_err(|e| PrismError::Database(format!("set audiobook part role failed: {e}")))?;
                        item_id
                    };

                    // Rebuild unified virtual chapter timeline across all files currently attached to this audiobook
                    let attached_files: Vec<(Uuid, String, Option<i32>, i64)> = sqlx::query_as(
                        r#"
                        SELECT mf.id, so.filename, mf.part_index,
                               COALESCE((mf.probe_data ->> 'duration_ms')::bigint, 0)
                        FROM media_files mf
                        JOIN source_objects so ON so.id = mf.source_object_id
                        WHERE mf.item_id = $1
                        ORDER BY COALESCE(mf.part_index, 999999) ASC, so.filename ASC
                        "#,
                    )
                    .bind(book_id)
                    .fetch_all(state.db.pool())
                    .await
                    .map_err(|e| {
                        PrismError::Database(format!("list audiobook parts failed: {e}"))
                    })?;

                    // Store this file's duration inside probe_data so multi-file rebuild sees accurate durations
                    if let Some(dur) = scan.duration_ms {
                        let _ = sqlx::query(
                            r#"
                            UPDATE media_files
                            SET probe_data = COALESCE(probe_data, '{}'::jsonb) || jsonb_build_object('duration_ms', $2, 'chapter_title', $3)
                            WHERE source_object_id = $1 AND item_id = $4
                            "#,
                        )
                        .bind(obj.id)
                        .bind(dur)
                        .bind(scan.title.as_deref().unwrap_or(&fallback_title))
                        .bind(book_id)
                        .execute(state.db.pool())
                        .await;
                    }

                    let refreshed: Vec<(Uuid, String, Option<String>, i64)> = sqlx::query_as(
                        r#"
                        SELECT mf.id, so.filename,
                               mf.probe_data ->> 'chapter_title',
                               COALESCE((mf.probe_data ->> 'duration_ms')::bigint, 0)
                        FROM media_files mf
                        JOIN source_objects so ON so.id = mf.source_object_id
                        WHERE mf.item_id = $1
                        ORDER BY COALESCE(mf.part_index, 999999) ASC, so.filename ASC
                        "#,
                    )
                    .bind(book_id)
                    .fetch_all(state.db.pool())
                    .await
                    .map_err(|e| {
                        PrismError::Database(format!("list refreshed audiobook parts failed: {e}"))
                    })?;

                    let mut cursor = 0i64;
                    let mut chapters =
                        Vec::with_capacity(refreshed.len().max(attached_files.len()));
                    for (idx, (mf_id, fname, ch_title, dur)) in refreshed.into_iter().enumerate() {
                        let d = dur.max(0);
                        let title = ch_title.unwrap_or_else(|| {
                            Path::new(&fname)
                                .file_stem()
                                .and_then(|s| s.to_str())
                                .unwrap_or(&fname)
                                .to_string()
                        });
                        chapters.push(phase2_repo::ChapterInput {
                            media_file_id: Some(mf_id),
                            chapter_index: idx as i32,
                            title,
                            start_ms: cursor,
                            end_ms: cursor + d,
                            file_offset_ms: 0,
                        });
                        cursor += d;
                    }
                    let total_ch = chapters.len() as i32;
                    phase2_repo::replace_media_chapters(state.db.pool(), book_id, &chapters)
                        .await?;
                    sqlx::query(
                        "UPDATE media_items SET duration_ms = $2, updated_at = NOW() WHERE id = $1",
                    )
                    .bind(book_id)
                    .bind(cursor)
                    .execute(state.db.pool())
                    .await
                    .map_err(|e| {
                        PrismError::Database(format!("update audiobook duration failed: {e}"))
                    })?;
                    phase2_repo::upsert_audiobook_details(
                        state.db.pool(),
                        book_id,
                        author.as_deref(),
                        narrator.as_deref(),
                        sidecar.as_ref().and_then(|s| s.series_name.as_deref()),
                        sidecar.as_ref().and_then(|s| s.series_index),
                        sidecar.as_ref().and_then(|s| s.publisher.as_deref()),
                        sidecar.as_ref().and_then(|s| s.isbn.as_deref()),
                        sidecar.as_ref().and_then(|s| s.asin.as_deref()),
                        false,
                        total_ch,
                        1.0,
                    )
                    .await?;
                    state.emit(ServerEvent::ItemIdentified {
                        item_id: book_id,
                        library_id,
                        title: book_title,
                    });
                } else {
                    // Single-file audiobook (.m4b / standalone audio book)
                    sqlx::query(
                        r#"
                        UPDATE media_items
                        SET item_kind = 'audiobook',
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
                    .bind(&book_title)
                    .bind(book_title.to_ascii_lowercase())
                    .bind(&overview)
                    .bind(year)
                    .bind(scan.duration_ms)
                    .bind(poster_id)
                    .execute(state.db.pool())
                    .await
                    .map_err(|e| {
                        PrismError::Database(format!("update single-file audiobook failed: {e}"))
                    })?;

                    let dur = scan.duration_ms.unwrap_or(0);
                    let chapters = vec![phase2_repo::ChapterInput {
                        media_file_id: None,
                        chapter_index: 0,
                        title: book_title.clone(),
                        start_ms: 0,
                        end_ms: dur,
                        file_offset_ms: 0,
                    }];
                    phase2_repo::replace_media_chapters(state.db.pool(), item_id, &chapters)
                        .await?;
                    phase2_repo::upsert_audiobook_details(
                        state.db.pool(),
                        item_id,
                        author.as_deref(),
                        narrator.as_deref(),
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
                    state.emit(ServerEvent::ItemIdentified {
                        item_id,
                        library_id,
                        title: book_title,
                    });
                }
            }
            OwnedMediaClassification::AudioPodcast => {
                let title = scan.title.clone().unwrap_or_else(|| fallback_title.clone());
                let show_name = scan.album.clone().or_else(|| {
                    Path::new(&obj.relative_path)
                        .parent()
                        .and_then(|p| p.file_name())
                        .and_then(|s| s.to_str())
                        .map(ToString::to_string)
                });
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
                    scan.track_number,
                    scan.disc_number,
                    None,
                    false,
                    scan.comment.as_deref(),
                )
                .await?;
                state.emit(ServerEvent::ItemIdentified {
                    item_id,
                    library_id,
                    title,
                });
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

/// Classifies and stores an owned Video Podcast (routed into the `Watch` tab!).
pub async fn ingest_video_podcast_if_applicable(
    state: &WorkerState,
    obj: &catalog_repo::SourceObjectRow,
    probe: Option<&MediaProbeResult>,
    pending_items: &[(Uuid, Uuid)],
) -> Result<bool> {
    let mut matched = false;
    let fallback_title = Path::new(&obj.filename)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(&obj.filename)
        .to_string();
    let show_name = Path::new(&obj.relative_path)
        .parent()
        .and_then(|p| p.file_name())
        .and_then(|s| s.to_str())
        .map(ToString::to_string);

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
            DetectedKind::Video,
            None,
            lib_ct.as_deref(),
        );
        if cls != OwnedMediaClassification::VideoPodcast {
            continue;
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
        .bind(&fallback_title)
        .bind(fallback_title.to_ascii_lowercase())
        .bind(probe.and_then(|p| p.duration_ms))
        .execute(state.db.pool())
        .await
        .map_err(|e| PrismError::Database(format!("update video podcast item failed: {e}")))?;

        phase2_repo::upsert_podcast_episode_details(
            state.db.pool(),
            item_id,
            show_name.as_deref(),
            None,
            None,
            None,
            true,
            None,
        )
        .await?;

        state.emit(ServerEvent::ItemIdentified {
            item_id,
            library_id,
            title: fallback_title.clone(),
        });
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

/// Scans an EPUB 2/3 or PDF ebook in pure Rust, extracts cover & TOC, and routes into `Read` tab.
pub async fn ingest_local_ebook_object(
    state: &WorkerState,
    obj: &catalog_repo::SourceObjectRow,
    local_path: &Path,
    fingerprint: &str,
    pending_items: &[(Uuid, Uuid)],
) -> Result<bool> {
    let scan = scan_ebook_file(local_path)?;

    sqlx::query("UPDATE media_files SET container = $2 WHERE source_object_id = $1")
        .bind(obj.id)
        .bind(&scan.format)
        .execute(state.db.pool())
        .await
        .map_err(|e| PrismError::Database(format!("update ebook media_files failed: {e}")))?;

    let poster_id = if let Some((ref mime, ref bytes)) = scan.cover {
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

    let fallback_title = Path::new(&obj.filename)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(&obj.filename)
        .to_string();
    let title = scan.title.clone().unwrap_or(fallback_title);
    let toc_json = serde_json::to_value(&scan.toc).unwrap_or_else(|_| serde_json::json!([]));

    for &(item_id, library_id) in pending_items {
        sqlx::query(
            r#"
            UPDATE media_items
            SET item_kind = 'ebook',
                client_tab = 'read',
                identification_state = 'matched',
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

        state.emit(ServerEvent::ItemIdentified {
            item_id,
            library_id,
            title: title.clone(),
        });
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
    Ok(true)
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

/// Applies manual or pre-upload ("Import All") identification for Music, Audiobooks, Podcasts, and Ebooks.
pub async fn apply_phase2_identification(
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
    .map_err(|e| PrismError::Database(format!("apply_phase2_identification failed: {e}")))?;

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
