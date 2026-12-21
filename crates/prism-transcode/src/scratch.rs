use std::fs::{self, File, TryLockError};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use tracing::{info, warn};
use uuid::Uuid;

use crate::{ffmpeg, hls};

const MARKER: &str = ".prism-hls";

fn ownership(worker: &str, session: Uuid) -> String {
    format!("Prism HLS v1\n{worker}\n{session}\n")
}

fn claim(directory: &Path, worker: &str, session: Uuid) -> io::Result<File> {
    let mut marker = File::create_new(directory.join(MARKER))?;
    marker.try_lock()?;
    marker.write_all(ownership(worker, session).as_bytes())?;
    Ok(marker)
}

pub(super) async fn create(
    directory: PathBuf,
    worker: Option<Arc<str>>,
    session: Uuid,
) -> io::Result<Option<File>> {
    tokio::task::spawn_blocking(move || {
        fs::create_dir_all(directory.parent().expect("session under scratch directory"))?;
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder.create(&directory)?;
        Ok(
            worker.and_then(|worker| match claim(&directory, &worker, session) {
                Ok(marker) => Some(marker),
                Err(error) => {
                    warn!(%session, %error, "unable to mark HLS output for crash recovery");
                    None
                }
            }),
        )
    })
    .await?
}

pub(super) async fn clear_attempt(directory: &Path) -> io::Result<()> {
    let mut files = tokio::fs::read_dir(directory).await?;
    while let Some(file) = files.next_entry().await? {
        if file.file_name().to_str().is_some_and(hls::is_output) {
            tokio::fs::remove_file(file.path()).await?;
        }
    }
    Ok(())
}

fn recover_session(entry: fs::DirEntry, worker: &str) -> io::Result<()> {
    let name = entry.file_name();
    let Ok(session) = Uuid::parse_str(&name.to_string_lossy()) else {
        return Ok(());
    };
    if name != session.to_string().as_str() || !entry.file_type()?.is_dir() {
        return Ok(());
    }
    let directory = entry.path();
    let path = directory.join(MARKER);
    let expected = ownership(worker, session);
    let metadata = match path.symlink_metadata() {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        other => other?,
    };
    if !metadata.is_file() || metadata.len() != expected.len() as u64 {
        return Ok(());
    }
    let marker = File::open(&path)?;
    match marker.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => return Ok(()),
        Err(TryLockError::Error(error)) => return Err(error),
    }
    let mut content = Vec::new();
    (&marker)
        .take(metadata.len() + 1)
        .read_to_end(&mut content)?;
    if content != expected.as_bytes() {
        return Ok(());
    }
    let mut assets = Vec::new();
    for entry in fs::read_dir(&directory)? {
        let entry = entry?;
        if !entry.file_type()?.is_file() {
            return Ok(());
        }
        let name = entry.file_name();
        if name == MARKER {
            continue;
        }
        if !name.to_str().is_some_and(|name| {
            matches!(name, ffmpeg::FIRST_PACKET | crate::hdr::TABLE) || hls::is_output(name)
        }) {
            return Ok(());
        }
        assets.push(entry.path());
    }
    for asset in assets {
        fs::remove_file(asset)?;
    }
    fs::remove_file(path)?;
    drop(marker);
    fs::remove_dir(directory)?;
    info!(%session, "removed abandoned HLS output");
    Ok(())
}

fn scan(root: &Path, worker: &str) -> io::Result<()> {
    fs::create_dir_all(root)?;
    for entry in fs::read_dir(root)? {
        if let Err(error) = entry.and_then(|entry| recover_session(entry, worker)) {
            warn!(%error, "unable to recover HLS output");
        }
    }
    Ok(())
}

pub(super) async fn recover(root: PathBuf, worker: Arc<str>) -> io::Result<()> {
    tokio::task::spawn_blocking(move || scan(&root, &worker)).await?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn marked(root: &Path, worker: &str) -> (PathBuf, File) {
        let session = prism_core::new_id();
        let directory = root.join(session.to_string());
        fs::create_dir(&directory).unwrap();
        let lease = claim(&directory, worker, session).unwrap();
        fs::write(directory.join("seg_main_00012.m4s"), b"segment").unwrap();
        (directory, lease)
    }

    #[test]
    fn recovery_waits_for_ownership_and_handles_interrupted_writes() {
        let root = tempfile::tempdir().unwrap();
        let (active, lease) = marked(root.path(), "first");
        for name in [
            "low.m3u8.tmp",
            "init_main.mp4",
            "seg_low_00013.m4s.tmp",
            ffmpeg::FIRST_PACKET,
            crate::hdr::TABLE,
        ] {
            fs::write(active.join(name), b"incomplete").unwrap();
        }
        let (foreign, other) = marked(root.path(), "other");
        drop(other);
        scan(root.path(), "first").unwrap();
        assert!(active.join("seg_low_00013.m4s.tmp").exists());
        drop(lease);
        scan(root.path(), "first").unwrap();
        scan(root.path(), "first").unwrap();
        assert!(!active.exists());
        assert!(foreign.join("seg_main_00012.m4s").exists());
        scan(root.path(), "other").unwrap();
        assert!(!foreign.exists());
    }

    #[test]
    fn recovery_preserves_moved_and_mixed_directories() {
        let root = tempfile::tempdir().unwrap();
        let (original, lease) = marked(root.path(), "worker");
        drop(lease);
        let moved = root.path().join(prism_core::new_id().to_string());
        fs::rename(original, &moved).unwrap();
        let (mixed, lease) = marked(root.path(), "worker");
        drop(lease);
        fs::write(mixed.join("private.mp4"), b"original").unwrap();
        scan(root.path(), "worker").unwrap();
        assert_eq!(fs::read(mixed.join("private.mp4")).unwrap(), b"original");
        for directory in [mixed, moved] {
            assert_eq!(
                fs::read(directory.join("seg_main_00012.m4s")).unwrap(),
                b"segment"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn recovery_does_not_follow_links_even_to_matching_markers() {
        let root = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let (target, lease) = marked(outside.path(), "worker");
        drop(lease);
        let link = root.path().join(target.file_name().unwrap());
        std::os::unix::fs::symlink(&target, &link).unwrap();
        scan(root.path(), "worker").unwrap();
        assert!(link.is_symlink() && target.join("seg_main_00012.m4s").exists());
        fs::remove_file(&link).unwrap();
        fs::create_dir(&link).unwrap();
        std::os::unix::fs::symlink(target.join(MARKER), link.join(MARKER)).unwrap();
        scan(root.path(), "worker").unwrap();
        assert!(link.join(MARKER).is_symlink() && target.join(MARKER).exists());
    }
}
