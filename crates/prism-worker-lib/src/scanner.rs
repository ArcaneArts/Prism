use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};

use prism_core::{DetectedKind, JobType, PrismError, RelPath, Result};
use prism_db::repos::{catalog as catalog_repo, jobs as jobs_repo, storage as storage_repo};
use prism_protocol::ServerEvent;
use prism_storage::StorageDriver;
use tracing::info;
use uuid::Uuid;

use crate::state::{ResolvedDriver, WorkerState};

/// Processing states that mean a file was never fully read and identified.
fn unfinished(processing_state: &str) -> bool {
    matches!(
        processing_state,
        "discovered" | "probing" | "identifying" | "failed"
    )
}

/// One scan of a source at a time. A queued scan and "Scan now" running together would each
/// file every new file (look up, then insert) and queue its probe, so a file could end up as two
/// items. The second scan waits, then finds everything already filed.
fn scan_lock(source_id: Uuid) -> Arc<tokio::sync::Mutex<()>> {
    static LOCKS: LazyLock<Mutex<HashMap<Uuid, Arc<tokio::sync::Mutex<()>>>>> =
        LazyLock::new(Default::default);
    LOCKS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .entry(source_id)
        .or_default()
        .clone()
}

#[derive(Debug, Clone)]
pub struct ScanReport {
    pub source_id: Uuid,
    pub total_objects: u64,
    pub newly_discovered: u64,
}

/// Fast passive source scan:
/// 1. Lists all files in the source (local FS or S3 prefix) without ever moving or renaming files.
/// 2. Immediately inserts/updates `source_objects` and links pending `media_items` in every
///    attached Library so every discovered file is playable by filename right away!
/// 3. Enqueues background `ProbeObject` jobs for newly discovered media files.
pub async fn scan_source(state: &WorkerState, source_id: Uuid) -> Result<ScanReport> {
    let lock = scan_lock(source_id);
    let _scanning = lock.lock().await;
    let source = storage_repo::get_source(state.db.pool(), source_id)
        .await?
        .ok_or_else(|| PrismError::NotFound(format!("source {source_id} not found")))?;

    let driver = state.resolve_source_driver(&source).await?;
    crate::activity::step(Some("Listing files"));
    let objects = match driver {
        ResolvedDriver::Local(d) => d.list_prefix(&RelPath::root()).await?,
        ResolvedDriver::S3(d) => d.list_prefix(&RelPath::root()).await?,
    };

    let attached_libs = storage_repo::list_libraries_for_source(state.db.pool(), source_id).await?;
    let mut newly_discovered = 0u64;
    let mut encrypted = HashMap::new();
    if source.driver_kind == "s3" {
        for entry in catalog_repo::encrypted_scan_entries(state.db.pool(), source_id).await? {
            if let Some(chunk_size) = entry.chunk_size_bytes {
                encrypted.insert(entry.storage_key, Some((entry.relative_path, chunk_size)));
            } else {
                encrypted.entry(entry.storage_key).or_insert(None);
            }
        }
    }

    let total = objects.len();
    let mut videos = Vec::new();
    let mut subtitles = Vec::new();
    for (n, obj) in objects.iter().enumerate() {
        if n % 50 == 0 {
            crate::activity::step(Some(&format!("Checking {} of {total} files", n + 1)));
        }
        let storage_key = obj.relative_path.as_str();
        let (relative_path, size_bytes) = match encrypted.get(storage_key) {
            Some(Some((logical, chunk_size))) => {
                let Ok(size) =
                    prism_crypto::plaintext_size_for_ciphertext(obj.size_bytes, *chunk_size as u32)
                else {
                    tracing::warn!(%source_id, "skipping encrypted object with invalid length");
                    continue;
                };
                (logical.as_str(), size)
            }
            Some(None) => continue,
            None => (storage_key, obj.size_bytes),
        };
        let filename = relative_path.rsplit('/').next().unwrap_or(relative_path);
        // `.DS_Store`, `._` copies, partial downloads and the like are `Other`: indexed, never Pending.
        let detected_kind = DetectedKind::from_file_name(filename);

        let (so_row, is_new_or_changed) = catalog_repo::upsert_discovered_object(
            state.db.pool(),
            source_id,
            relative_path,
            storage_key,
            filename,
            size_bytes as i64,
            if source.encrypt_s3 {
                Some(obj.size_bytes as i64)
            } else {
                None
            },
            obj.etag_or_mtime.as_deref(),
            detected_kind,
        )
        .await?;

        let playable = matches!(
            detected_kind,
            DetectedKind::Video | DetectedKind::Audio | DetectedKind::Ebook
        );
        if playable {
            for library in &attached_libs {
                catalog_repo::ensure_pending_item_for_object(state.db.pool(), library.id, &so_row)
                    .await?;
            }
        }

        if is_new_or_changed {
            newly_discovered += 1;
            state.emit(ServerEvent::SourceFileDiscovered {
                source_id,
                source_object_id: so_row.id,
                filename: so_row.filename.clone(),
                relative_path: so_row.relative_path.clone(),
            });
        }

        if detected_kind == DetectedKind::Subtitle
            && crate::sidecar_subs::is_sidecar_subtitle(filename)
        {
            subtitles.push(so_row.clone());
        }

        if playable {
            // New and changed files are probed; so is a file whose processing never finished
            // (it failed, or the worker stopped mid-way), unless it is already queued.
            if is_new_or_changed {
                let _ = jobs_repo::enqueue_job(
                    state.db.pool(),
                    JobType::ProbeObject,
                    serde_json::json!({ "source_object_id": so_row.id }),
                )
                .await;
            } else if unfinished(&so_row.processing_state) {
                jobs_repo::enqueue_job_unless_pending(
                    state.db.pool(),
                    JobType::ProbeObject,
                    serde_json::json!({ "source_object_id": so_row.id.to_string() }),
                    "source_object_id",
                )
                .await?;
            }
            if detected_kind == DetectedKind::Video {
                videos.push(so_row);
            }
        }
    }

    // After every video has its item: file `.srt` / `.vtt` / `.ass` files next to them as tracks.
    crate::sidecar_subs::attach(state, &videos, &subtitles).await?;

    sqlx::query("UPDATE sources SET last_scanned_at = NOW(), status = 'online', last_error = NULL WHERE id = $1")
        .bind(source_id)
        .execute(state.db.pool())
        .await
        .map_err(|e| PrismError::Database(format!("update source last_scanned_at failed: {e}")))?;

    let total_objects = objects.len() as u64;
    state.emit(ServerEvent::ScanProgress {
        source_id,
        discovered_count: total_objects,
        completed: true,
    });
    info!(source_id = %source_id, total_objects, newly_discovered, "passive source scan finished");

    Ok(ScanReport {
        source_id,
        total_objects,
        newly_discovered,
    })
}
