use std::path::Path;

use prism_core::{
    ArtifactKind, ClientTab, IdentificationState, ItemKind, PrismError, ProcessingState, RelPath,
    Result,
};
use prism_db::repos::{catalog as catalog_repo, storage as storage_repo};
use prism_media::{
    compute_opensubtitles_hash, compute_opensubtitles_hash_from_file,
    generate_trickplay_for_local_file, movie_runtime_plausible, parse_nfo_xml,
    parse_video_filename, probe_local_file, select_confident_match, TmdbClient,
};
use prism_protocol::{IdentifyItemRequest, ServerEvent};
use prism_storage::{compute_fast_fingerprint_bytes, StorageDriver};
use tracing::{debug, warn};
use uuid::Uuid;

use crate::state::{ResolvedDriver, WorkerState};

pub async fn build_tmdb_client(state: &WorkerState) -> Result<Option<TmdbClient>> {
    let secrets = state.load_provider_secrets().await?;
    let Some(api_key) = secrets.tmdb_api_key.filter(|k| !k.trim().is_empty()) else {
        return Ok(None);
    };
    Ok(Some(TmdbClient::new(
        api_key,
        state.config.tmdb_api_base_url.clone(),
    )))
}

/// Returns true when a non-`SxxExx` video should NOT be auto-matched as a Movie because either:
/// - every library it belongs to is a TV-only library (`content_type = 'tv'`), or
/// - sibling video files in the same folder tree are TV episodes (`SxxExx` / `NxNN`), as happens
///   with behind-the-scenes clips and disc extras sitting next to a show's episodes.
async fn is_in_tv_only_library_or_show_folder(
    state: &WorkerState,
    source_id: Uuid,
    relative_path: &str,
    pending_items: &[(Uuid, Uuid)],
) -> bool {
    let lib_ids: Vec<Uuid> = pending_items.iter().map(|(_, lib_id)| *lib_id).collect();
    if !lib_ids.is_empty() {
        if let Ok(types) =
            sqlx::query_scalar::<_, String>("SELECT content_type FROM libraries WHERE id = ANY($1)")
                .bind(&lib_ids)
                .fetch_all(state.db.pool())
                .await
        {
            if !types.is_empty() && types.iter().all(|t| t == "tv") {
                return true;
            }
        }
    }

    // Check immediate parent directory (if any) for sibling SxxExx video episodes.
    if let Some((parent, _)) = relative_path.rsplit_once('/') {
        if !parent.is_empty() {
            let prefix = format!("{parent}/%");
            if let Ok(siblings) = sqlx::query_as::<_, (String, String)>(
                r#"
                SELECT filename, relative_path
                FROM source_objects
                WHERE source_id = $1
                  AND detected_kind = 'video'
                  AND relative_path LIKE $2
                  AND relative_path <> $3
                LIMIT 50
                "#,
            )
            .bind(source_id)
            .bind(&prefix)
            .bind(relative_path)
            .fetch_all(state.db.pool())
            .await
            {
                if siblings.iter().any(|(fname, rel)| {
                    parse_video_filename(fname, Some(rel)).inferred_kind == ItemKind::Episode
                }) {
                    return true;
                }
            }
        }
    }

    false
}

/// Runs `ffprobe`, computes fast content fingerprint + OpenSubtitles 64-bit hash, updates
/// `source_objects` & `media_files`, generates trickplay for local videos, and runs
/// automatic TMDB / `.nfo` identification if not yet manually matched!
///
/// Cloud-only local files (iCloud Drive and similar): outside the cloud lane a video is identified
/// from its filename / `.nfo` without downloading anything, and the content work is then handed to
/// the cloud lane ([`PrismError::NeedsCloudDownload`]). On the cloud lane the file is downloaded,
/// probed, its other pending analyses run while it is local, and the download is removed again.
pub async fn probe_and_identify_object(state: &WorkerState, source_object_id: Uuid) -> Result<()> {
    let mut lease = crate::cloud_files::CloudLease::default();
    let result = probe_and_identify_inner(state, source_object_id, &mut lease).await;
    if result.is_ok() && lease.downloaded() {
        // Everything else that needs this file runs now, so it is downloaded only once.
        if let Err(e) = crate::markers::prepare_object(state, source_object_id).await {
            warn!(%source_object_id, error = %e, "intro analysis of downloaded cloud file failed");
        }
        crate::worker_loop::run_queued_jobs_for_object(state, source_object_id).await;
    }
    drop(lease);
    result
}

async fn probe_and_identify_inner(
    state: &WorkerState,
    source_object_id: Uuid,
    lease: &mut crate::cloud_files::CloudLease,
) -> Result<()> {
    let Some(obj) = catalog_repo::get_source_object(state.db.pool(), source_object_id).await?
    else {
        return Ok(());
    };
    let Some(source) = storage_repo::get_source(state.db.pool(), obj.source_id).await? else {
        return Ok(());
    };

    catalog_repo::update_source_object_processing(
        state.db.pool(),
        obj.id,
        ProcessingState::Probing,
        None,
        None,
        None,
    )
    .await?;
    state.emit(ServerEvent::ItemProcessingUpdated {
        source_object_id: obj.id,
        item_id: None,
        state: ProcessingState::Probing,
    });

    let driver = state.resolve_source_driver(&source).await?;
    let rel_path = RelPath::parse(&obj.relative_path)?;

    // Set when a cloud-only video is cataloged by name only; its contents are analyzed later.
    let mut cloud_only_video = false;
    let mut local_full: Option<std::path::PathBuf> = None;
    let (fingerprint, os_hash, probe_opt, local_path_opt) = match driver {
        ResolvedDriver::Local(local) => {
            let full = local.resolve_existing(&rel_path)?;
            local_full = Some(full.clone());
            if obj.detected_kind == "video"
                && crate::cloud_files::is_cloud_only(&full)
                && !crate::cloud_files::in_cloud_lane()
            {
                cloud_only_video = true;
                (None, None, None, None)
            } else {
                // Errors with NeedsCloudDownload outside the cloud lane (audio / ebooks need their tags).
                *lease = crate::cloud_files::ensure_local(&full).await?;
                let (os_h, fp) = compute_opensubtitles_hash_from_file(&full)?;
                // Avoid spawning ffprobe for pure audio files (handled in pure Rust by lofty/symphonia!)
                let probe = if obj.detected_kind == "video" {
                    match probe_local_file(&full).await {
                        Ok(p) => Some(p),
                        Err(e) => {
                            debug!(error = %e, file = %full.display(), "ffprobe skipped/failed on file");
                            None
                        }
                    }
                } else {
                    None
                };
                (Some(fp), Some(os_h), probe, Some(full))
            }
        }
        ResolvedDriver::S3(s3) => {
            let size = obj.size_bytes as u64;
            let head_end = size.min(65_536);
            let head = if head_end > 0 {
                s3.read_range(&RelPath::parse(&obj.storage_key)?, 0..head_end)
                    .await
                    .unwrap_or_default()
            } else {
                bytes::Bytes::new()
            };
            let tail_start = size.saturating_sub(65_536);
            let tail = if size > 0 {
                s3.read_range(&RelPath::parse(&obj.storage_key)?, tail_start..size)
                    .await
                    .unwrap_or_default()
            } else {
                bytes::Bytes::new()
            };
            let fp = compute_fast_fingerprint_bytes(size, &head, &[], &tail);
            let os_h = compute_opensubtitles_hash(size, &head, &tail);
            (Some(fp), Some(os_h), None, None)
        }
    };

    let hashes_json = serde_json::json!({ "opensubtitles": os_hash });
    catalog_repo::update_source_object_processing(
        state.db.pool(),
        obj.id,
        ProcessingState::Identifying,
        fingerprint.as_deref(),
        os_hash.is_some().then_some(&hashes_json),
        None,
    )
    .await?;

    // Update media_files with ffprobe info
    if let Some(ref probe) = probe_opt {
        sqlx::query(
            r#"
            UPDATE media_files
            SET container = COALESCE($2, container),
                video_codec = COALESCE($3, video_codec),
                audio_codec = COALESCE($4, audio_codec),
                width = COALESCE($5, width),
                height = COALESCE($6, height),
                hdr_format = COALESCE($7, hdr_format),
                bitrate_bps = COALESCE($8, bitrate_bps),
                channels = COALESCE($9, channels),
                sample_rate = COALESCE($10, sample_rate),
                probe_data = $11
            WHERE source_object_id = $1
            "#,
        )
        .bind(obj.id)
        .bind(&probe.container)
        .bind(&probe.video_codec)
        .bind(&probe.audio_codec)
        .bind(probe.width)
        .bind(probe.height)
        .bind(&probe.hdr_format)
        .bind(probe.bitrate_bps)
        .bind(probe.channels)
        .bind(probe.sample_rate)
        .bind(&probe.raw_json)
        .execute(state.db.pool())
        .await
        .map_err(|e| PrismError::Database(format!("update media_files probe failed: {e}")))?;

        if let Some(dur) = probe.duration_ms {
            sqlx::query(
                r#"
                UPDATE media_items
                SET duration_ms = COALESCE(duration_ms, $2), updated_at = NOW()
                WHERE id IN (SELECT item_id FROM media_files WHERE source_object_id = $1)
                "#,
            )
            .bind(obj.id)
            .bind(dur)
            .execute(state.db.pool())
            .await
            .map_err(|e| PrismError::Database(format!("update item duration failed: {e}")))?;
        }
    }

    // Generate trickplay sprite + VTT for local video files (deduplicated by content_fingerprint)
    if obj.detected_kind == "video" {
        if let (Some(ref local_path), Some(ref probe), Some(ref fingerprint)) =
            (&local_path_opt, &probe_opt, &fingerprint)
        {
            if let Some(dur) = probe.duration_ms {
                let _ =
                    ensure_trickplay_artifacts(state, obj.id, fingerprint, local_path, dur).await;
            }
        }
    }

    // Find all media_items linked to this object that are still pending/uncategorized
    let pending_items: Vec<(Uuid, Uuid)> = sqlx::query_as(
        r#"
        SELECT mi.id, mi.library_id
        FROM media_files mf
        JOIN media_items mi ON mi.id = mf.item_id
        WHERE mf.source_object_id = $1
          AND mi.metadata_locked = FALSE
          AND mi.identification_state IN ('pending', 'uncategorized')
        "#,
    )
    .bind(obj.id)
    .fetch_all(state.db.pool())
    .await
    .map_err(|e| PrismError::Database(format!("fetch pending items failed: {e}")))?;

    if pending_items.is_empty() {
        if cloud_only_video {
            return Err(PrismError::NeedsCloudDownload(obj.relative_path.clone()));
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
        return Ok(());
    }

    // Phase 2 pure-Rust Audio (Music, Audiobooks, Audio Podcasts) & Ebook (EPUB/PDF) ingestion!
    let fp = fingerprint.as_deref().unwrap_or_default();
    if obj.detected_kind == "audio" {
        if let Some(ref lp) = local_path_opt {
            if let Ok(true) =
                crate::phase2_ingest::ingest_local_audio_object(state, &obj, lp, fp, &pending_items)
                    .await
            {
                return Ok(());
            }
        }
    } else if obj.detected_kind == "ebook" {
        if let Some(ref lp) = local_path_opt {
            if let Ok(true) =
                crate::phase2_ingest::ingest_local_ebook_object(state, &obj, lp, fp, &pending_items)
                    .await
            {
                return Ok(());
            }
        }
    } else if obj.detected_kind == "video" {
        if let Ok(true) = crate::phase2_ingest::ingest_video_podcast_if_applicable(
            state,
            &obj,
            probe_opt.as_ref(),
            &pending_items,
        )
        .await
        {
            return Ok(());
        }
    }

    if obj.detected_kind != "video" {
        catalog_repo::update_source_object_processing(
            state.db.pool(),
            obj.id,
            ProcessingState::Uncategorized,
            None,
            None,
            None,
        )
        .await?;
        return Ok(());
    }

    // Check optional local .nfo sidecar first
    let nfo_meta = if let Some(ref lp) = local_full {
        crate::cloud_files::read_small_text(&lp.with_extension("nfo"))
            .await
            .and_then(|xml| parse_nfo_xml(&xml))
    } else {
        None
    };

    let parsed = parse_video_filename(&obj.filename, Some(&obj.relative_path));
    let tmdb_opt = build_tmdb_client(state).await?;

    let mut matched_any = false;
    if let Some(nfo) = nfo_meta {
        if let Some(tmdb_id) = nfo.tmdb_id {
            let kind = nfo.kind.unwrap_or(parsed.inferred_kind);
            let nfo_rating = nfo.content_rating.clone();
            // An episode NFO's `<title>` names the episode; the series comes from `<showtitle>`
            // or, failing that, the parsed file/folder name.
            let (req_title, episode_title) = if kind == ItemKind::Episode {
                let show = nfo.show_title.clone().or_else(|| {
                    let t = parsed.clean_title.trim();
                    (!t.is_empty()).then(|| t.to_string())
                });
                (show, nfo.title.clone())
            } else {
                (nfo.title, None)
            };
            let req = IdentifyItemRequest {
                provider: "tmdb".into(),
                external_id: tmdb_id,
                item_kind: kind,
                title: req_title,
                year: nfo.year.or(parsed.year),
                season_number: nfo.season_number.or(parsed.season_number),
                episode_number: nfo.episode_number.or(parsed.episode_number),
            };
            for (item_id, _) in &pending_items {
                if let Ok(final_id) =
                    apply_identification_to_item(state, *item_id, &req, false).await
                {
                    matched_any = true;
                    // Local NFO metadata wins over the provider's (or the "Episode N" fallback).
                    if let Some(ref ep_title) = episode_title {
                        sqlx::query(
                            "UPDATE media_items SET title = $2, updated_at = NOW() WHERE id = $1",
                        )
                        .bind(final_id)
                        .bind(ep_title)
                        .execute(state.db.pool())
                        .await
                        .map_err(|e| {
                            PrismError::Database(format!("set NFO episode title failed: {e}"))
                        })?;
                    }
                    if let Some(ref cert) = nfo_rating {
                        set_content_rating(state, final_id, cert).await?;
                    }
                }
            }
        }
    } else if let Some(ref explicit_id) = parsed.explicit_tmdb_id {
        if !parsed.looks_like_extra {
            let req = IdentifyItemRequest {
                provider: "tmdb".into(),
                external_id: explicit_id.clone(),
                item_kind: parsed.inferred_kind,
                title: Some(parsed.clean_title.clone()),
                year: parsed.year,
                season_number: parsed.season_number,
                episode_number: parsed.episode_number,
            };
            for (item_id, _) in &pending_items {
                if apply_identification_to_item(state, *item_id, &req, false)
                    .await
                    .is_ok()
                {
                    matched_any = true;
                }
            }
        }
    } else if !parsed.looks_ambiguous && !parsed.looks_like_extra {
        if let Some(ref tmdb) = tmdb_opt {
            // Never auto-match a non-SxxExx clip as a Movie if it lives in a TV library or
            // alongside SxxExx sibling episodes (e.g. show extras/behind-the-scenes clips).
            let blocked_as_tv_extra = if parsed.inferred_kind == ItemKind::Movie {
                is_in_tv_only_library_or_show_folder(
                    state,
                    obj.source_id,
                    &obj.relative_path,
                    &pending_items,
                )
                .await
            } else {
                false
            };

            if !blocked_as_tv_extra {
                let candidates = match parsed.inferred_kind {
                    ItemKind::Episode => tmdb
                        .search_tv(
                            &parsed.clean_title,
                            parsed.year,
                            parsed.season_number,
                            parsed.episode_number,
                        )
                        .await
                        .unwrap_or_default(),
                    _ => tmdb
                        .search_movie(&parsed.clean_title, parsed.year)
                        .await
                        .unwrap_or_default(),
                };
                if let Some(best) = select_confident_match(&parsed, &candidates).cloned() {
                    // For automatic Movie matches, verify probed runtime against TMDB's runtime
                    // before committing so short extras/featurettes never pollute Movies.
                    let runtime_ok = if best.item_kind == ItemKind::Movie {
                        let probe_ms = probe_opt.as_ref().and_then(|p| p.duration_ms);
                        if probe_ms.is_some() {
                            match tmdb.get_movie_details(&best.external_id).await {
                                Ok(d) => movie_runtime_plausible(
                                    probe_ms,
                                    d.runtime_ms,
                                    parsed.year.is_some(),
                                ),
                                Err(_) => true,
                            }
                        } else {
                            true
                        }
                    } else {
                        true
                    };

                    if runtime_ok {
                        let req = IdentifyItemRequest {
                            provider: best.provider,
                            external_id: best.external_id,
                            item_kind: best.item_kind,
                            title: Some(best.title),
                            year: best.year,
                            season_number: best.season_number,
                            episode_number: best.episode_number,
                        };
                        for (item_id, _) in &pending_items {
                            if apply_identification_to_item(state, *item_id, &req, false)
                                .await
                                .is_ok()
                            {
                                matched_any = true;
                            }
                        }
                    } else {
                        debug!(
                            source_object_id = %obj.id,
                            filename = %obj.filename,
                            candidate = %best.title,
                            "rejected auto movie match due to runtime mismatch; leaving in Pending"
                        );
                    }
                }
            }
        }
    }

    let final_state = if matched_any {
        ProcessingState::Ready
    } else {
        for (item_id, _) in &pending_items {
            let _ = sqlx::query(
                "UPDATE media_items SET identification_state = 'uncategorized', updated_at = NOW() WHERE id = $1",
            )
            .bind(item_id)
            .execute(state.db.pool())
            .await;
        }
        ProcessingState::Uncategorized
    };

    catalog_repo::update_source_object_processing(
        state.db.pool(),
        obj.id,
        final_state,
        None,
        None,
        None,
    )
    .await?;
    crate::fingerprinting::on_video_ingested(state, obj.id).await?;
    state.emit(ServerEvent::ItemProcessingUpdated {
        source_object_id: obj.id,
        item_id: pending_items.first().map(|(id, _)| *id),
        state: final_state,
    });

    if cloud_only_video {
        // Cataloged by name; probing, hashes and trickplay wait for the cloud lane.
        return Err(PrismError::NeedsCloudDownload(obj.relative_path.clone()));
    }
    Ok(())
}

/// Applies TMDB (or manual) identification to an existing `media_item`, organizing Movies or
/// `Series -> Season -> Episode` purely in PostgreSQL without ever touching the underlying file.
pub async fn apply_identification_to_item(
    state: &WorkerState,
    item_id: Uuid,
    req: &IdentifyItemRequest,
    is_manual: bool,
) -> Result<Uuid> {
    let item = catalog_repo::get_media_item(state.db.pool(), item_id)
        .await?
        .ok_or_else(|| PrismError::NotFound(format!("media item {item_id} not found")))?;

    let tmdb_opt = build_tmdb_client(state).await?;
    let id_state = if is_manual {
        IdentificationState::Manual
    } else {
        IdentificationState::Matched
    };

    match req.item_kind {
        ItemKind::Movie => {
            let details = if req.provider == "tmdb" {
                if let Some(ref tmdb) = tmdb_opt {
                    tmdb.get_movie_details(&req.external_id).await.ok()
                } else {
                    None
                }
            } else {
                None
            };

            let title = details
                .as_ref()
                .map(|d| d.title.clone())
                .or_else(|| req.title.clone())
                .unwrap_or_else(|| item.title.clone());
            let year = details.as_ref().and_then(|d| d.year).or(req.year);
            let overview = details.as_ref().and_then(|d| d.overview.clone());
            let original_title = details.as_ref().and_then(|d| d.original_title.clone());
            let release_date = details.as_ref().and_then(|d| d.release_date.clone());
            let rating = details.as_ref().and_then(|d| d.rating);
            let runtime_ms = details.as_ref().and_then(|d| d.runtime_ms);
            let tagline = details.as_ref().and_then(|d| d.tagline.clone());

            let poster_id = if let (Some(ref tmdb), Some(ref url)) = (
                &tmdb_opt,
                details.as_ref().and_then(|d| d.poster_url.clone()),
            ) {
                cache_remote_artwork(
                    state,
                    tmdb,
                    &format!("tmdb:movie:{}", req.external_id),
                    ArtifactKind::Poster,
                    url,
                )
                .await
                .ok()
            } else {
                None
            };
            let backdrop_id = if let (Some(ref tmdb), Some(ref url)) = (
                &tmdb_opt,
                details.as_ref().and_then(|d| d.backdrop_url.clone()),
            ) {
                cache_remote_artwork(
                    state,
                    tmdb,
                    &format!("tmdb:movie:{}", req.external_id),
                    ArtifactKind::Backdrop,
                    url,
                )
                .await
                .ok()
            } else {
                None
            };

            let ext_ids = serde_json::json!({ &req.provider: &req.external_id });
            sqlx::query(
                r#"
                UPDATE media_items
                SET item_kind = 'movie',
                    client_tab = $2,
                    identification_state = $3,
                    title = $4,
                    sort_title = $5,
                    original_title = COALESCE($6, original_title),
                    overview = COALESCE($7, overview),
                    release_date = COALESCE($8, release_date),
                    year = COALESCE($9, year),
                    duration_ms = COALESCE(duration_ms, $10),
                    rating_community = COALESCE($11, rating_community),
                    external_ids = $12,
                    poster_artifact_id = COALESCE($13, poster_artifact_id),
                    backdrop_artifact_id = COALESCE($14, backdrop_artifact_id),
                    metadata_locked = $15,
                    updated_at = NOW()
                WHERE id = $1
                "#,
            )
            .bind(item_id)
            .bind(ClientTab::Watch.as_str())
            .bind(id_state.as_str())
            .bind(&title)
            .bind(title.to_ascii_lowercase())
            .bind(&original_title)
            .bind(&overview)
            .bind(&release_date)
            .bind(year)
            .bind(runtime_ms)
            .bind(rating)
            .bind(&ext_ids)
            .bind(poster_id)
            .bind(backdrop_id)
            .bind(is_manual)
            .execute(state.db.pool())
            .await
            .map_err(|e| PrismError::Database(format!("update movie item failed: {e}")))?;

            sqlx::query(
                r#"
                INSERT INTO movie_details (item_id, tagline, runtime_ms)
                VALUES ($1, $2, $3)
                ON CONFLICT (item_id) DO UPDATE SET tagline = EXCLUDED.tagline, runtime_ms = COALESCE(EXCLUDED.runtime_ms, movie_details.runtime_ms)
                "#,
            )
            .bind(item_id)
            .bind(&tagline)
            .bind(runtime_ms)
            .execute(state.db.pool())
            .await
            .map_err(|e| PrismError::Database(format!("upsert movie_details failed: {e}")))?;

            if let Some(ref d) = details {
                attach_genres(state, item_id, &d.genres).await?;
                if let Some(ref cert) = d.content_rating {
                    set_content_rating(state, item_id, cert).await?;
                }
            }

            // A second automatically identified file of an automatically identified movie becomes a
            // version of that item. Manual identifications (and uploads pre-identified by the user)
            // stay exactly as curated.
            let item_id = if is_manual {
                item_id
            } else {
                crate::collections::merge_movie_versions(
                    state,
                    item.library_id,
                    item_id,
                    &req.provider,
                    &req.external_id,
                )
                .await?
            };

            if let (Some(d), Some(tmdb)) = (&details, &tmdb_opt) {
                if let Some(ref c) = d.collection {
                    if let Err(e) =
                        crate::collections::group_into_tmdb_collection(state, tmdb, item_id, c)
                            .await
                    {
                        tracing::warn!(%item_id, error = %e, "TMDB collection grouping failed");
                    }
                }
            }

            mark_linked_objects_ready(state, item_id).await?;
            if let Err(e) = crate::markers::enqueue_for_item(state, item_id).await {
                tracing::warn!(%item_id, error = %e, "failed to queue intro/credits detection");
            }
            state.emit(ServerEvent::ItemIdentified {
                item_id,
                library_id: item.library_id,
                title,
            });
            Ok(item_id)
        }
        ItemKind::Episode | ItemKind::Series => {
            let tv_details = if req.provider == "tmdb" {
                if let Some(ref tmdb) = tmdb_opt {
                    tmdb.get_tv_details(&req.external_id).await.ok()
                } else {
                    None
                }
            } else {
                None
            };

            let show_title = tv_details
                .as_ref()
                .map(|d| d.title.clone())
                .or_else(|| req.title.clone())
                .unwrap_or_else(|| item.title.clone());
            let show_year = tv_details.as_ref().and_then(|d| d.year).or(req.year);
            let show_overview = tv_details.as_ref().and_then(|d| d.overview.clone());
            let show_rating = tv_details.as_ref().and_then(|d| d.rating);

            let poster_id = if let (Some(ref tmdb), Some(ref url)) = (
                &tmdb_opt,
                tv_details.as_ref().and_then(|d| d.poster_url.clone()),
            ) {
                cache_remote_artwork(
                    state,
                    tmdb,
                    &format!("tmdb:tv:{}", req.external_id),
                    ArtifactKind::Poster,
                    url,
                )
                .await
                .ok()
            } else {
                None
            };
            let backdrop_id = if let (Some(ref tmdb), Some(ref url)) = (
                &tmdb_opt,
                tv_details.as_ref().and_then(|d| d.backdrop_url.clone()),
            ) {
                cache_remote_artwork(
                    state,
                    tmdb,
                    &format!("tmdb:tv:{}", req.external_id),
                    ArtifactKind::Backdrop,
                    url,
                )
                .await
                .ok()
            } else {
                None
            };

            // Find or create Series in this library (merging episodes across multiple sources!)
            let series_id = ensure_series_item(
                state,
                item.library_id,
                &req.provider,
                &req.external_id,
                &show_title,
                show_year,
                show_overview.as_deref(),
                show_rating,
                poster_id,
                backdrop_id,
            )
            .await?;

            if let Some(ref d) = tv_details {
                attach_genres(state, series_id, &d.genres).await?;
                if let Some(ref cert) = d.content_rating {
                    set_content_rating(state, series_id, cert).await?;
                }
            }

            let season_num = req.season_number.unwrap_or(1);
            let episode_num = req.episode_number.unwrap_or(1);
            let season_id =
                ensure_season_item(state, item.library_id, series_id, season_num, poster_id)
                    .await?;

            let ep_details = if req.provider == "tmdb" {
                if let Some(ref tmdb) = tmdb_opt {
                    tmdb.get_tv_episode_details(&req.external_id, season_num, episode_num)
                        .await
                        .ok()
                } else {
                    None
                }
            } else {
                None
            };

            let ep_title = ep_details
                .as_ref()
                .map(|e| e.title.clone())
                .unwrap_or_else(|| format!("Episode {episode_num}"));
            let ep_overview = ep_details.as_ref().and_then(|e| e.overview.clone());
            let ep_air_date = ep_details.as_ref().and_then(|e| e.air_date.clone());
            let ep_runtime = ep_details.as_ref().and_then(|e| e.runtime_ms);
            let ep_still = if let (Some(ref tmdb), Some(ref url)) = (
                &tmdb_opt,
                ep_details.as_ref().and_then(|e| e.still_url.clone()),
            ) {
                cache_remote_artwork(
                    state,
                    tmdb,
                    &format!(
                        "tmdb:tv:{}:s{}e{}",
                        req.external_id, season_num, episode_num
                    ),
                    ArtifactKind::Thumb,
                    url,
                )
                .await
                .ok()
            } else {
                poster_id
            };

            let ext_ids = serde_json::json!({
                &req.provider: &req.external_id,
                "season": season_num,
                "episode": episode_num,
            });

            sqlx::query(
                r#"
                UPDATE media_items
                SET parent_id = $2,
                    item_kind = 'episode',
                    client_tab = $3,
                    identification_state = $4,
                    title = $5,
                    sort_title = $6,
                    overview = COALESCE($7, overview),
                    release_date = COALESCE($8, release_date),
                    year = COALESCE($9, year),
                    duration_ms = COALESCE(duration_ms, $10),
                    external_ids = $11,
                    poster_artifact_id = COALESCE($12, poster_artifact_id),
                    backdrop_artifact_id = COALESCE($13, backdrop_artifact_id),
                    metadata_locked = $14,
                    updated_at = NOW()
                WHERE id = $1
                "#,
            )
            .bind(item_id)
            .bind(season_id)
            .bind(ClientTab::Watch.as_str())
            .bind(id_state.as_str())
            .bind(&ep_title)
            .bind(format!("s{season_num:02}e{episode_num:03}"))
            .bind(&ep_overview)
            .bind(&ep_air_date)
            .bind(show_year)
            .bind(ep_runtime)
            .bind(&ext_ids)
            .bind(ep_still)
            .bind(backdrop_id)
            .bind(is_manual)
            .execute(state.db.pool())
            .await
            .map_err(|e| PrismError::Database(format!("update episode item failed: {e}")))?;

            sqlx::query(
                r#"
                INSERT INTO episode_details (item_id, season_number, episode_number)
                VALUES ($1, $2, $3)
                ON CONFLICT (item_id) DO UPDATE SET season_number = EXCLUDED.season_number, episode_number = EXCLUDED.episode_number
                "#,
            )
            .bind(item_id)
            .bind(season_num)
            .bind(episode_num)
            .execute(state.db.pool())
            .await
            .map_err(|e| PrismError::Database(format!("upsert episode_details failed: {e}")))?;

            mark_linked_objects_ready(state, item_id).await?;
            if let Err(e) = crate::markers::enqueue_for_item(state, item_id).await {
                tracing::warn!(%item_id, error = %e, "failed to queue intro/credits detection");
            }
            state.emit(ServerEvent::ItemIdentified {
                item_id,
                library_id: item.library_id,
                title: format!("{show_title} S{season_num:02}E{episode_num:02} - {ep_title}"),
            });
            Ok(item_id)
        }
        ItemKind::Track
        | ItemKind::Album
        | ItemKind::Artist
        | ItemKind::Audiobook
        | ItemKind::PodcastShow
        | ItemKind::PodcastEpisode
        | ItemKind::Ebook => {
            crate::phase2_ingest::apply_phase2_identification(state, &item, req, is_manual).await
        }
        other => Err(PrismError::BadRequest(format!(
            "unsupported identification kind '{}'",
            other.as_str()
        ))),
    }
}

/// Stores a certification (`PG-13`, `TV-MA`, ...) used by parental restrictions.
async fn set_content_rating(state: &WorkerState, item_id: Uuid, rating: &str) -> Result<()> {
    sqlx::query("UPDATE media_items SET content_rating = $2, updated_at = NOW() WHERE id = $1")
        .bind(item_id)
        .bind(rating.trim())
        .execute(state.db.pool())
        .await
        .map_err(|e| PrismError::Database(format!("set content_rating failed: {e}")))?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn ensure_series_item(
    state: &WorkerState,
    library_id: Uuid,
    provider: &str,
    external_id: &str,
    title: &str,
    year: Option<i32>,
    overview: Option<&str>,
    rating: Option<f32>,
    poster_id: Option<Uuid>,
    backdrop_id: Option<Uuid>,
) -> Result<Uuid> {
    let existing: Option<Uuid> = sqlx::query_scalar(
        r#"
        SELECT id FROM media_items
        WHERE library_id = $1 AND item_kind = 'series' AND external_ids ->> $2 = $3
        LIMIT 1
        "#,
    )
    .bind(library_id)
    .bind(provider)
    .bind(external_id)
    .fetch_optional(state.db.pool())
    .await
    .map_err(|e| PrismError::Database(format!("lookup series failed: {e}")))?;

    if let Some(id) = existing {
        return Ok(id);
    }

    let id = prism_core::new_id();
    let ext_ids = serde_json::json!({ provider: external_id });
    sqlx::query(
        r#"
        INSERT INTO media_items (id, library_id, item_kind, client_tab, identification_state, title, sort_title, overview, year, rating_community, external_ids, poster_artifact_id, backdrop_artifact_id)
        VALUES ($1, $2, 'series', 'watch', 'matched', $3, $4, $5, $6, $7, $8, $9, $10)
        "#,
    )
    .bind(id)
    .bind(library_id)
    .bind(title)
    .bind(title.to_ascii_lowercase())
    .bind(overview)
    .bind(year)
    .bind(rating)
    .bind(&ext_ids)
    .bind(poster_id)
    .bind(backdrop_id)
    .execute(state.db.pool())
    .await
    .map_err(|e| PrismError::Database(format!("insert series failed: {e}")))?;

    sqlx::query("INSERT INTO series_details (item_id) VALUES ($1) ON CONFLICT DO NOTHING")
        .bind(id)
        .execute(state.db.pool())
        .await
        .map_err(|e| PrismError::Database(format!("insert series_details failed: {e}")))?;

    Ok(id)
}

async fn ensure_season_item(
    state: &WorkerState,
    library_id: Uuid,
    series_id: Uuid,
    season_number: i32,
    poster_id: Option<Uuid>,
) -> Result<Uuid> {
    let existing: Option<Uuid> = sqlx::query_scalar(
        r#"
        SELECT mi.id
        FROM media_items mi
        JOIN season_details sd ON sd.item_id = mi.id
        WHERE mi.parent_id = $1 AND sd.season_number = $2
        LIMIT 1
        "#,
    )
    .bind(series_id)
    .bind(season_number)
    .fetch_optional(state.db.pool())
    .await
    .map_err(|e| PrismError::Database(format!("lookup season failed: {e}")))?;

    if let Some(id) = existing {
        return Ok(id);
    }

    let id = prism_core::new_id();
    let title = if season_number == 0 {
        "Specials".to_string()
    } else {
        format!("Season {season_number}")
    };
    sqlx::query(
        r#"
        INSERT INTO media_items (id, library_id, parent_id, item_kind, client_tab, identification_state, title, sort_title, poster_artifact_id)
        VALUES ($1, $2, $3, 'season', 'watch', 'matched', $4, $5, $6)
        "#,
    )
    .bind(id)
    .bind(library_id)
    .bind(series_id)
    .bind(&title)
    .bind(format!("season-{season_number:03}"))
    .bind(poster_id)
    .execute(state.db.pool())
    .await
    .map_err(|e| PrismError::Database(format!("insert season failed: {e}")))?;

    sqlx::query("INSERT INTO season_details (item_id, season_number) VALUES ($1, $2)")
        .bind(id)
        .bind(season_number)
        .execute(state.db.pool())
        .await
        .map_err(|e| PrismError::Database(format!("insert season_details failed: {e}")))?;

    Ok(id)
}

async fn attach_genres(state: &WorkerState, item_id: Uuid, genres: &[String]) -> Result<()> {
    for name in genres {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            continue;
        }
        let existing: Option<Uuid> =
            sqlx::query_scalar("SELECT id FROM genres WHERE LOWER(name) = LOWER($1)")
                .bind(trimmed)
                .fetch_optional(state.db.pool())
                .await
                .map_err(|e| PrismError::Database(format!("lookup genre failed: {e}")))?;
        let gid = match existing {
            Some(id) => id,
            None => {
                let id = prism_core::new_id();
                sqlx::query("INSERT INTO genres (id, name) VALUES ($1, $2) ON CONFLICT DO NOTHING")
                    .bind(id)
                    .bind(trimmed)
                    .execute(state.db.pool())
                    .await
                    .map_err(|e| PrismError::Database(format!("insert genre failed: {e}")))?;
                sqlx::query_scalar("SELECT id FROM genres WHERE LOWER(name) = LOWER($1)")
                    .bind(trimmed)
                    .fetch_one(state.db.pool())
                    .await
                    .map_err(|e| PrismError::Database(format!("re-fetch genre failed: {e}")))?
            }
        };
        sqlx::query(
            "INSERT INTO media_tags (item_id, genre_id) VALUES ($1, $2) ON CONFLICT DO NOTHING",
        )
        .bind(item_id)
        .bind(gid)
        .execute(state.db.pool())
        .await
        .map_err(|e| PrismError::Database(format!("attach genre failed: {e}")))?;
    }
    Ok(())
}

async fn mark_linked_objects_ready(state: &WorkerState, item_id: Uuid) -> Result<()> {
    sqlx::query(
        r#"
        UPDATE source_objects
        SET processing_state = 'ready', updated_at = NOW()
        WHERE id IN (SELECT source_object_id FROM media_files WHERE item_id = $1)
        "#,
    )
    .bind(item_id)
    .execute(state.db.pool())
    .await
    .map_err(|e| PrismError::Database(format!("mark objects ready failed: {e}")))?;
    Ok(())
}

pub(crate) async fn cache_remote_artwork(
    state: &WorkerState,
    tmdb: &TmdbClient,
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

    let (bytes, mime) = tmdb.download_image(url).await?;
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

async fn ensure_trickplay_artifacts(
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
                WHERE id IN (SELECT item_id FROM media_files WHERE source_object_id = $1)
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
