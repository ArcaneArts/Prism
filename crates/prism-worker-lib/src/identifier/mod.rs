//! Automatic identification of newly scanned files: probe and hash the object, then hand it to
//! the owned-media ingest (audio, ebooks, video podcasts) or to video identification.
//!
//! - [`apply`]: applying an identification to an item (automatic or manual)
//! - [`video`]: `.nfo`, explicit ids and TMDB search for video files
//! - [`artifacts`]: provider artwork and trickplay sprites

use std::path::PathBuf;

use prism_core::{PrismError, ProcessingState, RelPath, Result};
use prism_db::repos::{catalog as catalog_repo, fingerprints, storage as storage_repo};
use prism_media::{
    compute_opensubtitles_hash_from_file, hashes::compute_edge_hashes_from_file, probe_local_file,
    TmdbClient,
};
use prism_protocol::ServerEvent;
use tracing::{debug, warn};
use uuid::Uuid;

use crate::analysis::{stage_remote_file, AnalysisCopy, MaterializedFile};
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

enum ProbeInput {
    CloudOnly(PathBuf),
    Local(PathBuf),
    RemoteTags(MaterializedFile),
    RemoteVideo,
}

struct Probe {
    input: ProbeInput,
    hashes: Option<(String, String)>,
    streams: Option<prism_media::MediaProbeResult>,
}

async fn set_probe_state(
    state: &WorkerState,
    source_object_id: Uuid,
    processing: ProcessingState,
    error: Option<&str>,
) -> Result<()> {
    catalog_repo::update_source_object_processing(
        state.db.pool(),
        source_object_id,
        processing,
        None,
        None,
        error,
    )
    .await?;
    state.emit(ServerEvent::ItemProcessingUpdated {
        source_object_id,
        item_id: None,
        state: processing,
    });
    Ok(())
}

async fn read_for_probe(
    state: &WorkerState,
    source: &storage_repo::SourceRow,
    file: &catalog_repo::MediaFileJoinedRow,
    video: bool,
    lease: &mut crate::cloud_files::CloudLease,
) -> Result<Probe> {
    let driver = state.resolve_source_driver(source).await?;
    let (input, hashes, streams) = match &driver {
        ResolvedDriver::Local(local) => {
            let path = local.resolve_existing(&RelPath::parse(&file.storage_key)?)?;
            if crate::cloud_files::is_cloud_only(&path) && !crate::cloud_files::in_cloud_lane() {
                return Ok(Probe {
                    input: ProbeInput::CloudOnly(path),
                    hashes: None,
                    streams: None,
                });
            }
            *lease = crate::cloud_files::ensure_local(&path).await?;
            let hashes = compute_opensubtitles_hash_from_file(&path)?;
            let streams = if video {
                video_streams(&path, file.source_object_id).await
            } else {
                None
            };
            (ProbeInput::Local(path), hashes, streams)
        }
        ResolvedDriver::S3(_) if video => {
            let copy = stage_remote_file(state, file, &driver, AnalysisCopy::VideoProbe).await?;
            let hashes = compute_edge_hashes_from_file(copy.path())?;
            let streams = video_streams(copy.path(), file.source_object_id).await;
            (ProbeInput::RemoteVideo, hashes, streams)
        }
        ResolvedDriver::S3(_) => {
            let copy = stage_remote_file(state, file, &driver, AnalysisCopy::Whole).await?;
            let hashes = compute_edge_hashes_from_file(copy.path())?;
            (ProbeInput::RemoteTags(copy), hashes, None)
        }
    };
    Ok(Probe {
        input,
        hashes: Some(hashes),
        streams,
    })
}

async fn video_streams(
    path: &std::path::Path,
    object: Uuid,
) -> Option<prism_media::MediaProbeResult> {
    probe_local_file(path)
        .await
        .inspect_err(|err| {
            debug!(source_object_id = %object, reason = err.error_code(), "ffprobe failed on video");
        })
        .ok()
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
    let Some(file) = crate::analysis::primary_file_for_object(state, obj.id).await? else {
        return Ok(());
    };
    if !matches!(obj.detected_kind.as_str(), "video" | "audio" | "ebook") {
        return set_probe_state(state, obj.id, ProcessingState::Uncategorized, None).await;
    }
    if mode == IdentifyMode::Ingest {
        set_probe_state(state, obj.id, ProcessingState::Probing, None).await?;
    }
    crate::activity::step(Some("Reading tags and streams"));
    let probe = match read_for_probe(state, &source, &file, obj.detected_kind == "video", lease)
        .await
    {
        Ok(probe) => probe,
        Err(err @ (PrismError::Database(_) | PrismError::NeedsCloudDownload(_))) => {
            return Err(err)
        }
        Err(err) => {
            warn!(source_object_id = %obj.id, reason = err.error_code(), "cannot read media for identification");
            let message = if matches!(err, PrismError::Crypto(_)) {
                "Can't decrypt this file. Check the encrypted file and its key backup."
            } else {
                "Can't read this file. Check storage access and free space on the worker."
            };
            if mode == IdentifyMode::Ingest {
                set_probe_state(state, obj.id, ProcessingState::Failed, Some(message)).await?;
            }
            return Err(PrismError::Storage(message.into()));
        }
    };
    let cloud_only = matches!(probe.input, ProbeInput::CloudOnly(_));
    if mode == IdentifyMode::Reidentify
        && cloud_only
        && obj.detected_kind != "video"
        && obj.content_fingerprint.is_some()
    {
        return Ok(());
    }
    let (local_full, local_path_opt) = match &probe.input {
        ProbeInput::CloudOnly(path) => (Some(path.as_path()), None),
        ProbeInput::Local(path) => (Some(path.as_path()), Some(path.as_path())),
        ProbeInput::RemoteTags(copy) => (None, Some(copy.path())),
        ProbeInput::RemoteVideo => (None, None),
    };
    let probe_opt = probe.streams;
    let (os_hash, fingerprint) = probe.hashes.unzip();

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

    let trickplay = || async {
        if let (Some(local_path), Some(probe), Some(fingerprint)) =
            (local_full, &probe_opt, &fingerprint)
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

    if mode == IdentifyMode::Reidentify {
        fingerprints::clear_suggestions(state.db.pool(), obj.id).await?;
    }

    let fp = fingerprint.as_deref().unwrap_or_default();
    if obj.detected_kind != "video" {
        let ingest = match (obj.detected_kind.as_str(), local_path_opt, &probe.input) {
            ("audio", Some(path), _) => {
                crate::ingest::ingest_local_audio_object(state, &obj, path, fp, &pending_items)
                    .await
            }
            ("audio", None, ProbeInput::CloudOnly(path)) => {
                crate::ingest::ingest_named_audio_object(state, &obj, path, &pending_items).await
            }
            ("ebook", Some(path), _) => {
                crate::ingest::ingest_local_ebook_object(state, &obj, path, fp, &pending_items)
                    .await
            }
            ("ebook", None, ProbeInput::CloudOnly(_)) => {
                crate::ingest::ingest_named_ebook_object(state, &obj, &pending_items).await
            }
            _ => Ok(false),
        };
        match ingest {
            Ok(true) => return if hand_off { handed_off() } else { Ok(()) },
            Err(error @ PrismError::Database(_)) => return Err(error),
            _ => {}
        }
        let attempted: Vec<_> = pending_items.iter().map(|(item, _)| *item).collect();
        sqlx::query(
            "UPDATE media_items SET identification_state = 'uncategorized', updated_at = NOW()
             WHERE id = ANY($1) AND identification_state = 'pending' AND NOT metadata_locked",
        )
        .bind(attempted)
        .execute(state.db.pool())
        .await
        .map_err(|error| PrismError::Database(format!("flag unreadable items failed: {error}")))?;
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

    let identified = video::identify_video(
        state,
        &obj,
        local_full,
        probe_opt.as_ref(),
        &pending_items,
        hand_off,
    )
    .await;
    trickplay().await;
    identified
}
