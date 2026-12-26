//! Comics: the reader's manifest, and pages the worker extracts.
//!
//! CBZ is a zip, whose central directory lets the reader fetch any page with two ranged reads, so
//! the reader reads CBZ itself, from the worker stream or directly from (encrypted) S3. RAR and
//! 7z archives are often solid and have no central index, so their pages come from here:
//! `GET /api/v1/comics/{file_id}/pages/{index}`. The first request for a file extracts every page
//! in one pass into `data_dir/tmp/comics/` (encrypted S3 files are decrypted on the worker for
//! this; plaintext never goes back to S3), and later pages are served from there. Extractions
//! untouched for six hours are swept.

use std::collections::HashMap;
use std::path::{Path as FsPath, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, SystemTime};

use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{header, StatusCode};
use axum::response::Response;
use axum::Json;
use prism_core::{PrismError, Result};
use prism_db::repos::{catalog as catalog_repo, phase2 as phase2_repo, users as users_repo};
use prism_media::comic::{cbz_size, extract_entries, page_mime, write_cbz, ComicPage};
use prism_media::ArchiveFormat;
use prism_protocol::{ComicArchiveFormat, ComicManifestResponse, ComicPageDto, ReadingDirection};
use uuid::Uuid;

use crate::auth::AuthUser;
use crate::error::AppResult;
use crate::routes::catalog::ensure_item_allowed;
use crate::state::WorkerState;

const SWEEP_AFTER: Duration = Duration::from_secs(6 * 3600);
const DONE: &str = ".complete";

struct Comic {
    format: ArchiveFormat,
    direction: ReadingDirection,
    pages: Vec<ComicPage>,
}

async fn load_comic(state: &WorkerState, auth: &AuthUser, item_id: Uuid) -> Result<(Comic, Uuid)> {
    let pool = state.db.pool();
    let item = catalog_repo::get_media_item(pool, item_id)
        .await?
        .ok_or_else(|| PrismError::NotFound("media item not found".into()))?;
    if !users_repo::check_library_access(pool, &auth.user, item.library_id, false).await? {
        return Err(PrismError::Forbidden("no access to library".into()));
    }
    ensure_item_allowed(state, auth, item.id)
        .await
        .map_err(|e| e.0)?;
    Ok((comic_details(state, item_id).await?, item.library_id))
}

async fn comic_details(state: &WorkerState, item_id: Uuid) -> Result<Comic> {
    let details = phase2_repo::get_comic_details(state.db.pool(), item_id)
        .await?
        .ok_or_else(|| PrismError::NotFound("not a book".into()))?;
    let format = details
        .archive_format
        .as_deref()
        .and_then(ArchiveFormat::parse)
        .ok_or_else(|| PrismError::NotFound("not a comic".into()))?;
    let pages: Vec<ComicPage> = details
        .comic_pages
        .map(serde_json::from_value)
        .transpose()
        .map_err(|e| PrismError::Internal(format!("bad comic page list: {e}")))?
        .unwrap_or_default();
    let direction = if details.reading_direction.as_deref() == Some("rtl") {
        ReadingDirection::Rtl
    } else {
        ReadingDirection::Ltr
    };
    Ok(Comic {
        format,
        direction,
        pages,
    })
}

fn wire_format(f: ArchiveFormat) -> ComicArchiveFormat {
    match f {
        ArchiveFormat::Zip => ComicArchiveFormat::Zip,
        ArchiveFormat::Rar => ComicArchiveFormat::Rar,
        ArchiveFormat::SevenZ => ComicArchiveFormat::SevenZ,
    }
}

async fn primary_file(
    state: &WorkerState,
    item_id: Uuid,
) -> Result<catalog_repo::MediaFileJoinedRow> {
    let files = catalog_repo::list_media_files_for_item(state.db.pool(), item_id).await?;
    files
        .iter()
        .find(|f| f.role == "primary")
        .or_else(|| files.first())
        .cloned()
        .ok_or_else(|| PrismError::NotFound("comic has no file".into()))
}

/// `GET /api/v1/items/{item_id}/comic`.
pub async fn manifest(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path(item_id): Path<Uuid>,
) -> AppResult<Json<ComicManifestResponse>> {
    let scope = auth.scope(&state).await?;
    let (comic, _) = load_comic(&state, &auth, item_id).await?;
    let file = primary_file(&state, item_id).await?;
    let progress_page = catalog_repo::get_progress(state.db.pool(), scope, item_id)
        .await?
        .and_then(|p| p.ebook_locator)
        .and_then(|l| l.get("page_number").and_then(|n| n.as_i64()))
        .map(|n| (n as i32 - 1).clamp(0, comic.pages.len().saturating_sub(1) as i32));
    let cover = 0;
    Ok(Json(ComicManifestResponse {
        item_id,
        media_file_id: file.id,
        format: wire_format(comic.format),
        reading_direction: comic.direction,
        pages: comic
            .pages
            .iter()
            .enumerate()
            .map(|(i, p)| ComicPageDto {
                index: i as i32,
                name: p.name.clone(),
                mime: page_mime(&p.name).to_string(),
                size_bytes: p.size.and_then(|n| n.try_into().ok()),
                is_cover: i == cover,
                double_page: p.double_page,
            })
            .collect(),
        delivery: if comic.format == ArchiveFormat::Zip {
            "client_ranged".into()
        } else {
            "worker".into()
        },
        page_url_template: format!("/api/v1/comics/{}/pages/{{index}}", file.id),
        progress_page,
    }))
}

/// One extraction at a time per file; requests for other pages of the same file wait for it.
static LOCKS: LazyLock<Mutex<HashMap<Uuid, Arc<tokio::sync::Mutex<()>>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn file_lock(id: Uuid) -> Arc<tokio::sync::Mutex<()>> {
    let mut locks = LOCKS.lock().unwrap_or_else(|e| e.into_inner());
    locks.entry(id).or_default().clone()
}

fn cache_root(state: &WorkerState) -> PathBuf {
    state.config.data_dir.join("tmp").join("comics")
}

fn page_path(dir: &FsPath, index: usize) -> PathBuf {
    dir.join(format!("{index:05}"))
}

/// Removes extractions whose marker hasn't been touched for [`SWEEP_AFTER`].
fn sweep(root: &FsPath, keep: &FsPath) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    let now = SystemTime::now();
    for e in entries.flatten() {
        let dir = e.path();
        if dir == keep {
            continue;
        }
        // Other files can be mid-extraction, with no marker yet.
        let stale = std::fs::metadata(dir.join(DONE))
            .or_else(|_| e.metadata())
            .and_then(|m| m.modified())
            .map(|t| now.duration_since(t).unwrap_or_default() > SWEEP_AFTER)
            .unwrap_or(true);
        if stale {
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
}

/// The folder holding every page of `file`, extracting it first if needed.
async fn ensure_extracted(
    state: &WorkerState,
    file: &catalog_repo::MediaFileJoinedRow,
    comic: &Comic,
) -> Result<PathBuf> {
    let root = cache_root(state);
    // A rescan can replace a file without changing its size.
    let object = catalog_repo::get_source_object(state.db.pool(), file.source_object_id)
        .await?
        .ok_or_else(|| PrismError::NotFound("comic source missing".into()))?;
    let version = blake3::hash(
        format!(
            "{:?}:{:?}",
            object.etag_or_mtime, object.content_fingerprint
        )
        .as_bytes(),
    );
    let dir = root.join(format!("{}-{}-{version}", file.id, file.size_bytes));
    let guard = file_lock(file.id).lock_owned().await;
    let marker = dir.join(DONE);
    if marker.exists() {
        // Touch the marker so a comic being read isn't swept.
        let _ = std::fs::File::options()
            .write(true)
            .open(&marker)
            .and_then(|f| f.set_modified(SystemTime::now()));
        return Ok(dir);
    }

    let materialized = crate::analysis::materialize_media_file(state, file).await?;
    let format = comic.format;
    let names: Vec<String> = comic.pages.iter().map(|p| p.name.clone()).collect();
    let work = dir.clone();
    let root2 = root.clone();
    tokio::task::spawn_blocking(move || -> Result<()> {
        let _guard = guard;
        let _ = std::fs::remove_dir_all(&work);
        std::fs::create_dir_all(&work)
            .map_err(|e| PrismError::Storage(format!("create comic cache: {e}")))?;
        extract_entries(materialized.path(), format, &names, |i, bytes| {
            std::fs::write(page_path(&work, i), bytes)
                .map_err(|e| PrismError::Storage(format!("write comic page: {e}")))
        })?;
        std::fs::write(work.join(DONE), b"")
            .map_err(|e| PrismError::Storage(format!("write comic cache marker: {e}")))?;
        sweep(&root2, &work);
        Ok(())
    })
    .await
    .map_err(|e| PrismError::Internal(format!("comic extraction panicked: {e}")))??;
    Ok(dir)
}

pub(crate) fn needs_zip(container: Option<&str>) -> bool {
    matches!(container, Some("cbr" | "cb7"))
}

/// Plan the device's actual bytes without fetching the source. Older scans have no sizes,
/// so build the same cached archive the download will read and measure that instead.
pub(crate) async fn plan_zip(
    state: &WorkerState,
    row: &mut prism_db::repos::offline::PlanFileRow,
) -> Result<()> {
    let pages: Vec<ComicPage> = row
        .comic_pages
        .take()
        .map(serde_json::from_value)
        .transpose()
        .map_err(|e| PrismError::Internal(format!("bad comic page list: {e}")))?
        .unwrap_or_default();
    let size = match cbz_size(&pages).filter(|_| !pages.is_empty()) {
        Some(size) => size,
        None => {
            let file = catalog_repo::get_media_file_joined(state.db.pool(), row.media_file_id)
                .await?
                .filter(|f| f.item_id == row.item_id)
                .ok_or_else(|| PrismError::NotFound("comic file missing".into()))?;
            offline_archive(state, &file).await?.size
        }
    };
    row.size_bytes =
        i64::try_from(size).map_err(|_| PrismError::Storage("comic too large".into()))?;
    row.container = Some("cbz".into());
    Ok(())
}

pub(crate) struct OfflineArchive {
    pub dir: PathBuf,
    pub size: u64,
    pub digest: String,
}

pub(crate) const OFFLINE_ZIP: &str = "offline.cbz";

/// Only called for an authorized file. Keep the ZIP with its pages so retries and range
/// requests share one extraction and the normal comic cache sweep removes both.
pub(crate) async fn offline_archive(
    state: &WorkerState,
    file: &catalog_repo::MediaFileJoinedRow,
) -> Result<OfflineArchive> {
    let comic = comic_details(state, file.item_id).await?;
    if comic.pages.is_empty() {
        return Err(PrismError::NotFound("comic has no pages".into()));
    }
    let dir = ensure_extracted(state, file, &comic).await?;
    let guard = file_lock(file.id).lock_owned().await;
    tokio::task::spawn_blocking(move || {
        let _guard = guard;
        let path = dir.join(OFFLINE_ZIP);
        let marker = dir.join("offline.blake3");
        let storage = |e| PrismError::Storage(format!("cache comic download: {e}"));
        let digest = match std::fs::read_to_string(&marker) {
            Ok(digest) if path.is_file() => digest,
            _ => {
                let tmp = tempfile::NamedTempFile::new_in(&dir).map_err(storage)?;
                write_cbz(tmp.path(), &comic.pages, |i| {
                    std::fs::read(page_path(&dir, i)).map_err(storage)
                })?;
                let mut hash = blake3::Hasher::new();
                hash.update_reader(tmp.reopen().map_err(storage)?)
                    .map_err(storage)?;
                let digest = hash.finalize().to_hex().to_string();
                tmp.persist(&path).map_err(|e| storage(e.error))?;
                std::fs::write(marker, &digest).map_err(storage)?;
                digest
            }
        };
        let size = std::fs::metadata(path).map_err(storage)?.len();
        Ok(OfflineArchive { dir, size, digest })
    })
    .await
    .map_err(|e| PrismError::Internal(format!("comic packing panicked: {e}")))?
}

/// `GET /api/v1/comics/{file_id}/pages/{index}`: one page image, for any archive format.
pub async fn page(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path((file_id, index)): Path<(Uuid, usize)>,
) -> AppResult<Response> {
    let file = catalog_repo::get_media_file_joined(state.db.pool(), file_id)
        .await?
        .ok_or_else(|| PrismError::NotFound("media file not found".into()))?;
    let (comic, library_id) = load_comic(&state, &auth, file.item_id).await?;
    let page = comic
        .pages
        .get(index)
        .ok_or_else(|| PrismError::NotFound(format!("page {index} isn't in this comic")))?;
    let dir = ensure_extracted(&state, &file, &comic).await?;
    let bytes = tokio::fs::read(page_path(&dir, index))
        .await
        .map_err(|e| PrismError::NotFound(format!("page {index} missing from the archive: {e}")))?;
    let mut res = Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, page_mime(&page.name))
        .header(header::CONTENT_LENGTH, bytes.len().to_string())
        .header(header::CACHE_CONTROL, "private, max-age=3600")
        .body(Body::from(bytes))
        .map_err(|e| PrismError::Internal(format!("response build failed: {e}")))?;
    res.extensions_mut().insert(crate::dashboard::TrafficTag {
        user_id: Some(auth.user.id),
        library_id: Some(library_id),
        kind: "stream",
    });
    Ok(res)
}
