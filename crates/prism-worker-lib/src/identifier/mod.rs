//! Automatic identification of newly scanned files: probe and hash the object, then hand it to
//! the owned-media ingest (audio, ebooks, video podcasts) or to video identification.
//!
//! - [`apply`]: applying an identification to an item (automatic or manual)
//! - [`video`]: `.nfo`, explicit ids and TMDB search for video files
//! - [`artifacts`]: provider artwork and trickplay sprites

use prism_core::{PrismError, ProcessingState, RelPath, Result};
use prism_db::repos::{catalog as catalog_repo, storage as storage_repo};
use prism_media::{
    compute_opensubtitles_hash, compute_opensubtitles_hash_from_file, probe_local_file, TmdbClient,
};
use prism_protocol::ServerEvent;
use prism_storage::{compute_fast_fingerprint_bytes, StorageDriver};
use tracing::{debug, warn};
use uuid::Uuid;

use crate::state::{ResolvedDriver, WorkerState};

mod apply;
mod artifacts;
mod episodes;
mod extras;
mod refile;
mod sources;
mod video;

pub use episodes::missing_episodes;
pub(crate) use extras::adopt_waiting_extras;

pub use apply::apply_identification_to_item;
pub(crate) use apply::attach_genres;
pub(crate) use artifacts::cache_remote_artwork;
use artifacts::ensure_trickplay_artifacts;
pub use refile::refile_series;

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

/// Why identification runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum IdentifyMode {
    /// A new or changed file: its pending / needs-review items.
    Ingest,
    /// An admin's re-identify: also its automatically matched items, and never a download.
    Reidentify,
}

/// Runs `ffprobe`, computes fast content fingerprint + OpenSubtitles 64-bit hash, updates
/// `source_objects` & `media_files`, generates trickplay for local videos, and runs
/// automatic TMDB / `.nfo` identification if not yet manually matched!
///
/// Cloud-only local files (iCloud Drive and similar): outside the cloud lane a file is identified
/// from its name (and a video's `.nfo`) without downloading anything. When its source allows
/// downloads, the content work is then handed to the cloud lane
/// ([`PrismError::NeedsCloudDownload`]): there the file is downloaded, probed or re-read for its
/// tags, its other pending analyses run while it is local, and the download is removed again.
pub async fn probe_and_identify_object(state: &WorkerState, source_object_id: Uuid) -> Result<()> {
    run(state, source_object_id, IdentifyMode::Ingest).await
}

/// Identifies an object again: its automatically matched, unidentified and needs-review items get
/// the current tag, file-name and provider logic. Manual and locked items are left alone. A
/// cloud-only file is identified from its name; nothing is ever downloaded.
pub async fn reidentify_object(state: &WorkerState, source_object_id: Uuid) -> Result<()> {
    run(state, source_object_id, IdentifyMode::Reidentify).await
}

async fn run(state: &WorkerState, source_object_id: Uuid, mode: IdentifyMode) -> Result<()> {
    let mut lease = crate::cloud_files::CloudLease::default();
    let result = probe_and_identify_inner(state, source_object_id, &mut lease, mode).await;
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

/// True when the object is a local cloud-only placeholder (outside the cloud lane).
async fn is_cloud_only_object(
    state: &WorkerState,
    source: &storage_repo::SourceRow,
    obj: &catalog_repo::SourceObjectRow,
) -> Result<bool> {
    let ResolvedDriver::Local(local) = state.resolve_source_driver(source).await? else {
        return Ok(false);
    };
    let full = local.resolve_existing(&RelPath::parse(&obj.relative_path)?)?;
    Ok(crate::cloud_files::is_cloud_only(&full) && !crate::cloud_files::in_cloud_lane())
}

/// A local copy of an S3 object's primary file for reading tags.
async fn stage_s3_copy(
    state: &WorkerState,
    source_object_id: Uuid,
) -> Result<crate::analysis::MaterializedFile> {
    let file = crate::analysis::primary_file_for_object(state, source_object_id)
        .await?
        .ok_or_else(|| PrismError::NotFound("the object has no media file yet".into()))?;
    crate::analysis::materialize_media_file(state, &file).await
}

/// `ffprobe` on an S3 video, read through [`crate::analysis::materialize_probe_copy`].
async fn probe_s3_video(
    state: &WorkerState,
    source_object_id: Uuid,
) -> Option<prism_media::MediaProbeResult> {
    let file = crate::analysis::primary_file_for_object(state, source_object_id)
        .await
        .ok()??;
    let copy = match crate::analysis::materialize_probe_copy(state, &file).await {
        Ok(copy) => copy,
        Err(e) => {
            warn!(%source_object_id, error = %e, "couldn't read the S3 video to probe it");
            return None;
        }
    };
    match probe_local_file(copy.path()).await {
        Ok(p) => Some(p),
        Err(e) => {
            debug!(%source_object_id, error = %e, "ffprobe failed on the S3 video");
            None
        }
    }
}

async fn probe_and_identify_inner(
    state: &WorkerState,
    source_object_id: Uuid,
    lease: &mut crate::cloud_files::CloudLease,
    mode: IdentifyMode,
) -> Result<()> {
    let Some(obj) = catalog_repo::get_source_object(state.db.pool(), source_object_id).await?
    else {
        return Ok(());
    };
    let Some(source) = storage_repo::get_source(state.db.pool(), obj.source_id).await? else {
        return Ok(());
    };
    // A cloud-only audio file or ebook that was once read from its contents: its name says less
    // than the tags already filed, and re-identify never downloads, so it stays as it is.
    if mode == IdentifyMode::Reidentify
        && obj.detected_kind != "video"
        && obj.content_fingerprint.is_some()
        && is_cloud_only_object(state, &source, &obj).await?
    {
        return Ok(());
    }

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
    crate::activity::step(Some("Reading tags and streams"));

    let driver = state.resolve_source_driver(&source).await?;
    let rel_path = RelPath::parse(&obj.relative_path)?;

    // Set when a cloud-only file is cataloged by name only; its contents are analyzed later (when
    // its source allows the download).
    let mut cloud_only = false;
    let mut local_full: Option<std::path::PathBuf> = None;
    // A temp copy of an S3 object, deleted when this goes out of scope.
    let mut _staged: Option<crate::analysis::MaterializedFile> = None;
    let (fingerprint, os_hash, probe_opt, local_path_opt) = match driver {
        ResolvedDriver::Local(local) => {
            let full = local.resolve_existing(&rel_path)?;
            local_full = Some(full.clone());
            if crate::cloud_files::is_cloud_only(&full) && !crate::cloud_files::in_cloud_lane() {
                cloud_only = true;
                (None, None, None, None)
            } else {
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
            // Audio is filed from its tags and books from their metadata, so those are read from
            // a temp copy (decrypted when the source is encrypted; plaintext stays on this disk
            // and is removed when identification ends).
            let local = if matches!(obj.detected_kind.as_str(), "audio" | "ebook") {
                match stage_s3_copy(state, obj.id).await {
                    Ok(copy) => {
                        let path = copy.path().to_path_buf();
                        _staged = Some(copy);
                        Some(path)
                    }
                    Err(e) => {
                        warn!(source_object_id = %obj.id, error = %e, "couldn't read the S3 object's tags; filing it by name");
                        None
                    }
                }
            } else {
                None
            };
            // Video is probed from a temp copy of its two ends (removed right after), so S3
            // films get their running time, streams and runtime check like local ones.
            let probe = if obj.detected_kind == "video" {
                probe_s3_video(state, obj.id).await
            } else {
                None
            };
            (Some(fp), Some(os_h), probe, local)
        }
    };

    let hashes_json = serde_json::json!({ "opensubtitles": os_hash });
    crate::activity::step(Some("Matching"));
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

    // Scrub thumbnails read the whole video, so they are made after the file is named.
    let trickplay = || async {
        if obj.detected_kind != "video" {
            return;
        }
        if let (Some(local_path), Some(probe), Some(fingerprint)) =
            (&local_path_opt, &probe_opt, &fingerprint)
        {
            if let Some(dur) = probe.duration_ms {
                let _ =
                    ensure_trickplay_artifacts(state, obj.id, fingerprint, local_path, dur).await;
            }
        }
    };

    // A cloud-only file identified by name goes to the cloud lane for its contents, unless this is
    // a re-identify (never a download) or its source keeps cloud files in the cloud.
    let hand_off = cloud_only && mode == IdentifyMode::Ingest && source.cloud_download_enabled;
    let handed_off = || Err(PrismError::NeedsCloudDownload(obj.relative_path.clone()));

    // The items to identify: pending and needs-review ones; on a re-identify also automatic
    // matches. On the cloud lane an audio file or ebook was filed by name only, so its automatic
    // matches are redone from the downloaded contents.
    let redo_matched = mode == IdentifyMode::Reidentify
        || (crate::cloud_files::in_cloud_lane() && obj.detected_kind != "video");
    let pending_items: Vec<(Uuid, Uuid)> = sqlx::query_as(
        r#"
        SELECT mi.id, mi.library_id
        FROM media_files mf
        JOIN media_items mi ON mi.id = mf.item_id
        WHERE mf.source_object_id = $1
          AND mi.metadata_locked = FALSE
          AND (mi.identification_state IN ('pending', 'uncategorized')
               OR ($2 AND mi.identification_state = 'matched'))
        "#,
    )
    .bind(obj.id)
    .bind(redo_matched)
    .fetch_all(state.db.pool())
    .await
    .map_err(|e| PrismError::Database(format!("fetch pending items failed: {e}")))?;

    if pending_items.is_empty() {
        if hand_off {
            return handed_off();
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
        trickplay().await;
        return Ok(());
    }

    // Phase 2 pure-Rust Audio (Music, Audiobooks, Audio Podcasts) & Ebook (EPUB/PDF) ingestion!
    let fp = fingerprint.as_deref().unwrap_or_default();
    if obj.detected_kind == "audio" {
        if let Some(ref lp) = local_path_opt {
            if let Ok(true) =
                crate::ingest::ingest_local_audio_object(state, &obj, lp, fp, &pending_items).await
            {
                return Ok(());
            }
        } else if let (true, Some(full)) = (cloud_only, &local_full) {
            if let Ok(true) =
                crate::ingest::ingest_named_audio_object(state, &obj, full, &pending_items).await
            {
                return if hand_off { handed_off() } else { Ok(()) };
            }
        }
    } else if obj.detected_kind == "ebook" {
        if let Some(ref lp) = local_path_opt {
            if let Ok(true) =
                crate::ingest::ingest_local_ebook_object(state, &obj, lp, fp, &pending_items).await
            {
                return Ok(());
            }
        } else if cloud_only {
            if let Ok(true) =
                crate::ingest::ingest_named_ebook_object(state, &obj, &pending_items).await
            {
                return if hand_off { handed_off() } else { Ok(()) };
            }
        } else if let Some(file) =
            catalog_repo::get_media_file_for_source_object(state.db.pool(), obj.id).await?
        {
            // On S3 the book is read down (and decrypted, for encrypted sources) into worker temp,
            // so its metadata, cover and comic pages are read like a local file's.
            match crate::analysis::materialize_media_file(state, &file).await {
                Ok(m) => {
                    if let Ok(true) = crate::ingest::ingest_local_ebook_object(
                        state,
                        &obj,
                        m.path(),
                        fp,
                        &pending_items,
                    )
                    .await
                    {
                        return Ok(());
                    }
                }
                Err(e) => {
                    debug!(error = %e, object = %obj.id, "couldn't read the book down from S3")
                }
            }
        }
    } else if obj.detected_kind == "video" {
        if let Ok(true) = crate::ingest::ingest_video_podcast_if_applicable(
            state,
            &obj,
            probe_opt.as_ref(),
            &pending_items,
        )
        .await
        {
            trickplay().await;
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

    let identified = video::identify_video(
        state,
        &obj,
        local_full.as_deref(),
        probe_opt.as_ref(),
        &pending_items,
        hand_off,
    )
    .await;
    trickplay().await;
    identified
}
