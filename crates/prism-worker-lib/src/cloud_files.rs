//! Cloud-only files (iCloud Drive / File Provider placeholders, see [`prism_storage::cloud`]).
//!
//! Scans never download anything: listing a folder reads only names, sizes and dates. A cloud-only
//! video is identified from its filename (and `.nfo`) right away. Work that needs a file's
//! contents (probing, hashes, trickplay, tags, loudness, audio prints, keyframes) moves to the
//! **cloud lane**, a second job loop that processes one such file at a time:
//!
//! 1. download the file,
//! 2. run every pending analysis for it (so it is downloaded once, not once per job),
//! 3. remove the download again (the file stays in the cloud and in its folder).
//!
//! Files that are already downloaded are analyzed in place and never evicted.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::time::Duration;

use prism_core::{PrismError, Result};
use prism_storage::cloud;
use tracing::{info, warn};

tokio::task_local! {
    static CLOUD_LANE: bool;
}

/// True inside a job running on the cloud lane, the only place downloads are allowed.
pub fn in_cloud_lane() -> bool {
    CLOUD_LANE.try_with(|v| *v).unwrap_or(false)
}

/// Runs `f` as cloud-lane work.
pub async fn on_cloud_lane<F: Future>(f: F) -> F::Output {
    CLOUD_LANE.scope(true, f).await
}

pub fn is_cloud_only(path: &Path) -> bool {
    cloud::is_cloud_placeholder(path)
}

/// Download time limit: 10 minutes plus 1 s per MB.
fn download_timeout(path: &Path) -> Duration {
    let mb = std::fs::metadata(path)
        .map(|m| m.len() / 1_000_000)
        .unwrap_or(0);
    Duration::from_secs(600 + mb)
}

/// Cloud-only files currently downloaded for analysis, with how many leases use each.
static DOWNLOADED: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashMap<PathBuf, usize>>,
> = std::sync::LazyLock::new(Default::default);

/// Keeps a file local while held. If the file was cloud-only, it was downloaded for analysis and
/// the download is removed when the last lease on it drops (also on errors and cancellation), so
/// a job that starts reading the file while it is downloaded never has it evicted mid-read.
#[derive(Debug, Default)]
pub struct CloudLease {
    downloaded: Option<PathBuf>,
}

impl CloudLease {
    /// True when the file is a cloud-only file downloaded for analysis.
    pub fn downloaded(&self) -> bool {
        self.downloaded.is_some()
    }

    fn share(path: &Path) -> Option<Self> {
        let mut map = DOWNLOADED.lock().unwrap_or_else(|e| e.into_inner());
        let users = map.get_mut(path)?;
        *users += 1;
        Some(Self {
            downloaded: Some(path.to_path_buf()),
        })
    }

    fn first(path: &Path) -> Self {
        *DOWNLOADED
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(path.to_path_buf())
            .or_insert(0) += 1;
        Self {
            downloaded: Some(path.to_path_buf()),
        }
    }
}

impl Drop for CloudLease {
    fn drop(&mut self) {
        let Some(path) = self.downloaded.take() else {
            return;
        };
        {
            let mut map = DOWNLOADED.lock().unwrap_or_else(|e| e.into_inner());
            match map.get_mut(&path) {
                Some(users) if *users > 1 => {
                    *users -= 1;
                    return;
                }
                _ => {
                    map.remove(&path);
                }
            }
        }
        if cloud::is_cloud_placeholder(&path) {
            return;
        }
        match cloud::evict_blocking(&path) {
            Ok(()) => {
                info!(file = %path.display(), "removed the analysis download; the file is cloud-only again")
            }
            Err(e) => {
                warn!(file = %path.display(), error = %e, "could not remove the analysis download")
            }
        }
    }
}

/// Makes `path` readable. Local files pass straight through. A cloud-only file is downloaded on
/// the cloud lane; anywhere else this returns [`PrismError::NeedsCloudDownload`] so the job moves
/// to the cloud lane instead of downloading in the main queue.
pub async fn ensure_local(path: &Path) -> Result<CloudLease> {
    if let Some(shared) = CloudLease::share(path) {
        return Ok(shared);
    }
    if !cloud::is_cloud_placeholder(path) {
        return Ok(CloudLease::default());
    }
    if !in_cloud_lane() {
        return Err(PrismError::NeedsCloudDownload(path.display().to_string()));
    }
    info!(file = %path.display(), "downloading cloud-only file for analysis");
    // Created first so a failed or cancelled download is also cleaned up.
    let lease = CloudLease::first(path);
    cloud::download(path, download_timeout(path)).await?;
    Ok(lease)
}

/// Reads a small sidecar (`.nfo`) even when it is cloud-only, then removes that download again.
/// `None` when it does not exist or cannot be read.
pub async fn read_small_text(path: &Path) -> Option<String> {
    let was_cloud_only = cloud::is_cloud_placeholder(path);
    let text = tokio::fs::read_to_string(path).await.ok();
    if was_cloud_only {
        let p = path.to_path_buf();
        let _ = tokio::task::spawn_blocking(move || cloud::evict_blocking(&p)).await;
    }
    text
}
