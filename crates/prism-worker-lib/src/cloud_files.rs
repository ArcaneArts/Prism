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
use tracing::{debug, info, warn};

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

/// Analysis downloads waiting to be removed. Taking a new lease on one cancels its removal.
static PENDING_EVICT: std::sync::LazyLock<std::sync::Mutex<std::collections::HashSet<PathBuf>>> =
    std::sync::LazyLock::new(Default::default);

/// Removal attempts before giving up; the delay between them doubles from 500 ms (~15 s total).
const EVICT_ATTEMPTS: u32 = 6;

fn pending_evict() -> std::sync::MutexGuard<'static, std::collections::HashSet<PathBuf>> {
    PENDING_EVICT.lock().unwrap_or_else(|e| e.into_inner())
}

/// Removes an analysis download, retrying while macOS refuses ("The file couldn't be locked":
/// the provider is still finishing the download, or a reader still has the file open). Runs on
/// a blocking thread. Stops early when a new lease took the file back.
fn evict_with_retry(path: PathBuf) {
    let mut delay = Duration::from_millis(500);
    for attempt in 1..=EVICT_ATTEMPTS {
        if !pending_evict().contains(&path) {
            debug!(file = %path.display(), "analysis download is in use again; not removing it");
            return;
        }
        if cloud::is_cloud_placeholder(&path) {
            pending_evict().remove(&path);
            return;
        }
        match cloud::evict_blocking(&path) {
            Ok(()) => {
                pending_evict().remove(&path);
                info!(file = %path.display(), "removed the analysis download; the file is cloud-only again");
                return;
            }
            Err(e) if attempt < EVICT_ATTEMPTS => {
                debug!(file = %path.display(), error = %e, attempt, "removing the analysis download failed; retrying");
                std::thread::sleep(delay);
                delay *= 2;
            }
            Err(e) => {
                pending_evict().remove(&path);
                warn!(file = %path.display(), error = %e, attempts = EVICT_ATTEMPTS, "could not remove the analysis download");
            }
        }
    }
}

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
        pending_evict().insert(path.clone());
        // Eviction is a coordinated file operation that can block for a while; never on the
        // async runtime (this drop usually runs at the end of a job).
        match tokio::runtime::Handle::try_current() {
            Ok(rt) => {
                rt.spawn_blocking(move || evict_with_retry(path));
            }
            Err(_) => evict_with_retry(path),
        }
    }
}

/// Makes `path` readable. Local files pass straight through. A cloud-only file is downloaded on
/// the cloud lane; anywhere else this returns [`PrismError::NeedsCloudDownload`] so the job moves
/// to the cloud lane instead of downloading in the main queue.
pub async fn ensure_local(path: &Path) -> Result<CloudLease> {
    let removal_cancelled = pending_evict().remove(path);
    if let Some(shared) = CloudLease::share(path) {
        return Ok(shared);
    }
    if removal_cancelled && !cloud::is_cloud_placeholder(path) {
        // Still our analysis download: keep it for this job, then remove it after.
        return Ok(CloudLease::first(path));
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
    crate::activity::step(Some("Downloading from the cloud"));
    cloud::download(path, download_timeout(path)).await?;
    crate::activity::step(None);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_new_lease_cancels_a_pending_removal_and_keeps_tracking_the_download() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("movie.mkv");
        std::fs::write(&file, b"local now").unwrap();
        pending_evict().insert(file.clone());

        let mut lease = ensure_local(&file).await.unwrap();
        assert!(
            !pending_evict().contains(&file),
            "removal was not cancelled"
        );
        assert!(
            lease.downloaded(),
            "the re-taken download must be removed after this job"
        );

        // Release the tracking without starting a real eviction of the temp file.
        DOWNLOADED
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&file);
        lease.downloaded = None;
    }

    #[test]
    fn removal_stops_when_the_file_is_no_longer_pending() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("song.flac");
        std::fs::write(&file, b"in use").unwrap();
        let started = std::time::Instant::now();
        evict_with_retry(file.clone());
        assert!(started.elapsed() < Duration::from_millis(100));
        assert!(file.exists());
    }

    #[tokio::test]
    async fn local_files_get_an_untracked_lease() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("local.mkv");
        std::fs::write(&file, b"x").unwrap();
        assert!(!ensure_local(&file).await.unwrap().downloaded());
    }
}
