use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};

use prism_core::{DetectedKind, JobType, PrismError, RelPath, Result};
use prism_db::repos::catalog::{Discovery, ItemLinkState};
use prism_db::repos::{catalog as catalog_repo, jobs as jobs_repo, storage as storage_repo};
use prism_protocol::ServerEvent;
use prism_storage::ObjectMeta;
use tracing::{info, warn};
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

pub(crate) struct LibraryScan {
    pub total_objects: u64,
    pub newly_discovered: u64,
    scanned: usize,
    locations: usize,
}

impl LibraryScan {
    pub fn ensure_complete(&self) -> Result<()> {
        if self.scanned != self.locations {
            return Err(PrismError::Storage(format!(
                "Scanned {} of {} storage locations. Check the offline locations and scan again.",
                self.scanned, self.locations
            )));
        }
        Ok(())
    }
}

pub(crate) async fn scan_library(
    state: &WorkerState,
    library_id: Uuid,
    mut seen: Option<&mut Vec<Uuid>>,
) -> Result<LibraryScan> {
    let sources = storage_repo::list_library_sources(state.db.pool(), library_id).await?;
    let mut summary = LibraryScan {
        total_objects: 0,
        newly_discovered: 0,
        scanned: 0,
        locations: sources.len(),
    };
    for source in sources {
        match scan_source_into(state, source.source_id, seen.as_deref_mut()).await {
            Ok(report) => {
                summary.scanned += 1;
                summary.total_objects += report.total_objects;
                summary.newly_discovered += report.newly_discovered;
            }
            Err(PrismError::Storage(_)) => continue,
            Err(err) => return Err(err),
        }
    }
    Ok(summary)
}

async fn list_objects(
    state: &WorkerState,
    source: &storage_repo::SourceRow,
) -> Result<(ResolvedDriver, Vec<ObjectMeta>)> {
    let listing = match state.resolve_source_driver(source).await {
        Ok(driver) => driver
            .as_driver()
            .list_prefix(&RelPath::root())
            .await
            .map(|objects| (driver, objects)),
        Err(err) => Err(err),
    };
    match listing {
        Err(PrismError::Storage(_) | PrismError::NotFound(_) | PrismError::BadRequest(_)) => {
            let message = if source.driver_kind == "s3" {
                "Can't list files. Check the bucket and its list permissions, then scan again."
            } else {
                "Can't read this folder. Check the drive and its permissions, then scan again."
            };
            sqlx::query("UPDATE sources SET status = 'offline', last_error = $2 WHERE id = $1")
                .bind(source.id)
                .bind(message)
                .execute(state.db.pool())
                .await
                .map_err(|err| PrismError::Database(format!("record failed source scan: {err}")))?;
            warn!(source_id = %source.id, "{message}");
            state.emit_to(
                ServerEvent::ScanProgress {
                    source_id: source.id,
                    discovered_count: 0,
                    completed: true,
                },
                crate::events::Audience::AdminsAnd(Vec::new()),
            );
            Err(PrismError::Storage(message.into()))
        }
        other => other,
    }
}

async fn has_explicit_nfo(driver: &ResolvedDriver, storage_key: &str) -> Result<bool> {
    let ResolvedDriver::Local(local) = driver else {
        return Ok(false);
    };
    let path = match local.resolve_existing(&RelPath::parse(storage_key)?) {
        Ok(path) => path,
        Err(PrismError::NotFound(_)) => return Ok(false),
        Err(error) => return Err(error),
    };
    Ok(crate::identifier::local_nfo(&path)
        .await
        .is_some_and(|meta| meta.tmdb_id.is_some()))
}

/// Fast passive source scan:
/// 1. Lists all files in the source (local FS or S3 prefix) without ever moving or renaming files.
/// 2. Immediately inserts/updates `source_objects` and links pending `media_items` in every
///    attached Library so every discovered file is playable by filename right away!
/// 3. Enqueues background `ProbeObject` jobs for newly discovered media files.
pub async fn scan_source(state: &WorkerState, source_id: Uuid) -> Result<ScanReport> {
    scan_source_into(state, source_id, None).await
}

async fn scan_source_into(
    state: &WorkerState,
    source_id: Uuid,
    mut seen: Option<&mut Vec<Uuid>>,
) -> Result<ScanReport> {
    let lock = scan_lock(source_id);
    let _scanning = lock.lock().await;
    let source = storage_repo::get_source(state.db.pool(), source_id)
        .await?
        .ok_or_else(|| PrismError::NotFound(format!("source {source_id} not found")))?;

    crate::activity::step(Some("Listing files"));
    let (driver, objects) = list_objects(state, &source).await?;

    let attached_libs = storage_repo::list_libraries_for_source(state.db.pool(), source_id).await?;
    let mut newly_discovered = 0u64;
    let mut uploads = HashMap::new();
    for entry in
        catalog_repo::upload_scan_entries(state.db.pool(), source_id, source.driver_kind == "s3")
            .await?
    {
        if let Some(chunk_size) = entry.chunk_size_bytes {
            uploads.insert(entry.storage_key, Some((entry.relative_path, chunk_size)));
        } else {
            uploads.entry(entry.storage_key).or_insert(None);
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
        let (relative_path, size_bytes) = match uploads.get(storage_key) {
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

        let (so_row, discovery) = catalog_repo::upsert_discovered_object(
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

        let playable = detected_kind.needs_probe();
        let mut created_link = false;
        let mut awaiting_probe = false;
        let mut linked = false;
        if playable {
            let mut explicit_nfo = None;
            for library in &attached_libs {
                let link =
                    catalog_repo::scan_item_link(state.db.pool(), library.id, &so_row, discovery)
                        .await?;
                let link = if let Some(link) = link {
                    link
                } else {
                    if explicit_nfo.is_none() {
                        explicit_nfo = Some(has_explicit_nfo(&driver, storage_key).await?);
                    }
                    if explicit_nfo != Some(true) {
                        continue;
                    }
                    catalog_repo::ensure_pending_item_for_object(
                        state.db.pool(),
                        library.id,
                        &so_row,
                    )
                    .await?
                    .2
                };
                linked = true;
                match link {
                    ItemLinkState::Created => created_link = true,
                    ItemLinkState::AwaitingProbe => awaiting_probe = true,
                    ItemLinkState::Filed => {}
                }
            }
        }

        if discovery != Discovery::Unchanged {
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

        if linked {
            if let Some(ids) = &mut seen {
                ids.push(so_row.id);
            }
            let payload = || serde_json::json!({ "source_object_id": so_row.id });
            if discovery == Discovery::Inserted {
                jobs_repo::enqueue_job(state.db.pool(), JobType::ProbeObject, payload()).await?;
            } else if created_link {
                jobs_repo::enqueue_debounced_job(
                    state.db.pool(),
                    JobType::ProbeObject,
                    payload(),
                    "source_object_id",
                    0,
                )
                .await?;
            } else if discovery == Discovery::Unchanged
                && (awaiting_probe || unfinished(&so_row.processing_state))
            {
                jobs_repo::enqueue_job_unless_pending(
                    state.db.pool(),
                    JobType::ProbeObject,
                    payload(),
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
