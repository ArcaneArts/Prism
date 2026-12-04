//! Cloud-only ("dataless") files in synced folders such as iCloud Drive, Google Drive or Dropbox
//! on macOS.
//!
//! macOS File Provider folders can hold placeholders whose bytes live only in the cloud. Their
//! name, size and dates are available locally, but the first read of their contents makes
//! macOS download the whole file. Prism catalogs placeholders from their metadata alone and
//! downloads one only when a background job really needs its contents. After the job it evicts
//! the file again so the local disk ends up where it started.
//!
//! On other platforms nothing is a placeholder, and these functions do nothing.

use std::path::Path;

use prism_core::{PrismError, Result};

/// `SF_DATALESS` from `<sys/stat.h>`: the file's contents are not on local storage.
#[cfg(target_os = "macos")]
const SF_DATALESS: u32 = 0x4000_0000;

/// True when `path` is a cloud placeholder whose contents are not downloaded. Reads only
/// metadata, which never triggers a download.
pub fn is_cloud_placeholder(path: &Path) -> bool {
    #[cfg(target_os = "macos")]
    {
        use std::os::macos::fs::MetadataExt;
        std::fs::metadata(path)
            .map(|m| m.st_flags() & SF_DATALESS != 0)
            .unwrap_or(false)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = path;
        false
    }
}

/// Downloads a placeholder's contents, blocking until macOS has them locally. Reading from a
/// dataless file makes the system fetch it before the read returns.
pub fn download_blocking(path: &Path) -> Result<()> {
    use std::io::Read;
    let mut file = std::fs::File::open(path)
        .map_err(|e| PrismError::Storage(format!("open {} for download: {e}", path.display())))?;
    let mut byte = [0u8; 1];
    file.read(&mut byte).map_err(|e| {
        PrismError::Storage(format!("download {} from the cloud: {e}", path.display()))
    })?;
    if is_cloud_placeholder(path) {
        return Err(PrismError::Storage(format!(
            "{} is still not available locally after download",
            path.display()
        )));
    }
    Ok(())
}

/// Downloads a placeholder without blocking a thread: asks macOS to start the download, then
/// waits for the file to become local. Dropping the future stops waiting (macOS may finish the
/// download in the background). Gives up after `timeout`.
pub async fn download(path: &Path, timeout: std::time::Duration) -> Result<()> {
    if !is_cloud_placeholder(path) {
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    let started = {
        use objc2_foundation::{NSFileManager, NSString, NSURL};
        let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
        NSFileManager::defaultManager()
            .startDownloadingUbiquitousItemAtURL_error(&url)
            .is_ok()
    };
    #[cfg(not(target_os = "macos"))]
    let started = false;
    if !started {
        // Not a provider that takes download requests: a read fetches it instead.
        let p = path.to_path_buf();
        return tokio::task::spawn_blocking(move || download_blocking(&p))
            .await
            .map_err(|e| PrismError::Internal(format!("cloud download task: {e}")))?;
    }
    let deadline = tokio::time::Instant::now() + timeout;
    let mut delay = std::time::Duration::from_millis(100);
    while is_cloud_placeholder(path) || provider_still_downloading(path) {
        if tokio::time::Instant::now() >= deadline {
            return Err(PrismError::Storage(format!(
                "{} did not finish downloading within {} s",
                path.display(),
                timeout.as_secs()
            )));
        }
        tokio::time::sleep(delay).await;
        delay = (delay * 2).min(std::time::Duration::from_secs(1));
    }
    Ok(())
}

/// True while the cloud provider still counts the file as downloading. iCloud makes a file
/// readable a moment before its download request finishes, and downloads a file removed in that
/// window all over again.
fn provider_still_downloading(path: &Path) -> bool {
    #[cfg(target_os = "macos")]
    {
        use objc2_foundation::{NSNumber, NSString, NSURLUbiquitousItemIsDownloadingKey, NSURL};
        let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
        let mut value = None;
        // SAFETY: this key's value is an NSNumber, received as an untyped object and checked below.
        let read = unsafe {
            url.getResourceValue_forKey_error(&mut value, NSURLUbiquitousItemIsDownloadingKey)
        };
        read.is_ok()
            && value
                .and_then(|v| v.downcast::<NSNumber>().ok())
                .is_some_and(|n| n.boolValue())
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = path;
        false
    }
}

/// Removes the local copy of a synced file, leaving the cloud placeholder (Finder's "Remove
/// Download"). The file stays in the cloud and in its folder.
pub fn evict_blocking(path: &Path) -> Result<()> {
    #[cfg(target_os = "macos")]
    {
        use objc2_foundation::{NSFileManager, NSString, NSURL};
        let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
        NSFileManager::defaultManager()
            .evictUbiquitousItemAtURL_error(&url)
            .map_err(|e| {
                PrismError::Storage(format!(
                    "remove download of {}: {}",
                    path.display(),
                    e.localizedDescription()
                ))
            })
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = path;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn regular_files_are_not_placeholders() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("a.bin");
        std::fs::write(&f, b"hello").unwrap();
        assert!(!is_cloud_placeholder(&f));
        assert!(!is_cloud_placeholder(&dir.path().join("missing")));
        download_blocking(&f).unwrap();
    }
}
