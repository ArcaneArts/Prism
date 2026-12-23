//! Only reclaim a decrypted file when its owner has released the lock.
//! Keep the lock on a sidecar so media tools can open the payload on Windows.

use std::fs::{self, File, TryLockError};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use tempfile::{NamedTempFile, TempPath};
use tracing::warn;

const PREFIX: &str = "prism-analysis-";

fn ownership(worker: &str, name: &str) -> String {
    format!("Prism analysis v1\n{worker}\n{name}\n")
}

pub(super) struct CopyGuard {
    pub path: PathBuf,
    owner: NamedTempFile,
}

impl Drop for CopyGuard {
    fn drop(&mut self) {
        if let Err(error) = fs::remove_file(&self.path) {
            if error.kind() != io::ErrorKind::NotFound {
                // Leave the record so the next startup can retry.
                self.owner.disable_cleanup(true);
                warn!(%error, "could not remove analysis copy");
            }
        }
    }
}

pub(super) fn create(dir: &Path, worker: &str, suffix: &str) -> io::Result<(CopyGuard, File)> {
    let copy = tempfile::Builder::new()
        .prefix(PREFIX)
        .rand_bytes(16)
        .suffix(suffix)
        .tempfile_in(dir)?;
    let name = copy.path().file_name().unwrap().to_string_lossy();
    let marker = copy.path().with_file_name(format!(".{name}.owner"));
    let mut options = File::options();
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let lock = options
        .read(true)
        .write(true)
        .create_new(true)
        .open(&marker)?;
    let mut owner = NamedTempFile::from_parts(lock, TempPath::try_from_path(marker)?);
    owner.as_file().try_lock()?;
    owner.write_all(ownership(worker, &name).as_bytes())?;
    let (file, path) = copy.keep()?;
    Ok((CopyGuard { path, owner }, file))
}

fn recover_one(entry: fs::DirEntry, worker: &str) -> io::Result<()> {
    let filename = entry.file_name();
    let Some(name) = filename
        .to_str()
        .and_then(|s| s.strip_prefix('.'))
        .and_then(|s| s.strip_suffix(".owner"))
        .filter(|s| s.starts_with(PREFIX))
    else {
        return Ok(());
    };
    if !entry.file_type()?.is_file() {
        return Ok(());
    }
    let expected = ownership(worker, name);
    if entry.metadata()?.len() != expected.len() as u64 {
        return Ok(());
    }
    let marker = entry.path();
    let owner = File::options().read(true).write(true).open(&marker)?;
    match owner.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => return Ok(()),
        Err(TryLockError::Error(error)) => return Err(error),
    }
    let mut contents = Vec::new();
    (&owner)
        .take(expected.len() as u64 + 1)
        .read_to_end(&mut contents)?;
    if contents != expected.as_bytes() {
        return Ok(());
    }
    let copy = marker.with_file_name(name);
    match copy.symlink_metadata() {
        Ok(meta) if meta.is_file() => fs::remove_file(copy)?,
        Ok(_) => return Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    fs::remove_file(marker)
}

fn recover(dir: &Path, worker: &str) -> io::Result<()> {
    match dir.symlink_metadata() {
        Ok(meta) if meta.is_dir() => {}
        Ok(_) => return Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    }
    for entry in fs::read_dir(dir)? {
        if let Err(error) = entry.and_then(|file| recover_one(file, worker)) {
            if error.kind() != io::ErrorKind::NotFound {
                warn!(%error, "could not reclaim abandoned analysis copy");
            }
        }
    }
    Ok(())
}

pub(crate) async fn recover_copies(data: &Path, worker: &str) {
    let dir = data.join("tmp/analysis");
    let worker = worker.to_owned();
    if let Err(error) = tokio::task::spawn_blocking(move || recover(&dir, &worker))
        .await
        .map_err(io::Error::other)
        .and_then(|result| result)
    {
        warn!(%error, "could not recover analysis scratch");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn recovery_skips_links_even_with_matching_ownership() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        let original = dir.join("original");
        fs::write(&original, b"keep").unwrap();
        let name = "prism-analysis-example.mp3";
        let copy = dir.join(name);
        let marker = dir.join(format!(".{name}.owner"));
        fs::write(&marker, ownership("alpha", name)).unwrap();
        std::os::unix::fs::symlink(&original, &copy).unwrap();
        recover(dir, "alpha").unwrap();
        assert!(copy.is_symlink() && marker.exists());

        fs::remove_file(&copy).unwrap();
        fs::write(&copy, b"other").unwrap();
        let moved = dir.join("moved");
        fs::rename(&marker, &moved).unwrap();
        std::os::unix::fs::symlink(&moved, &marker).unwrap();
        recover(dir, "alpha").unwrap();
        assert!(marker.is_symlink());
        assert_eq!(fs::read(copy).unwrap(), b"other");
        assert_eq!(fs::read(original).unwrap(), b"keep");
    }

    #[test]
    fn recovery_preserves_active_foreign_and_unmarked_files() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        let (active, mut file) = create(dir, "alpha", ".mp3").unwrap();
        file.write_all(b"playing").unwrap();
        drop(file);
        let (foreign, file) = create(dir, "bravo", ".pdf").unwrap();
        drop(file);
        let legacy = dir.join("prism-analysis-old.mp3");
        fs::write(&legacy, b"unmarked").unwrap();
        // Simulate a dead peer by releasing just its lock.
        foreign.owner.as_file().unlock().unwrap();
        recover(dir, "alpha").unwrap();
        assert_eq!(fs::read(&active.path).unwrap(), b"playing");
        assert!(foreign.path.exists());
        assert!(foreign.owner.path().exists());
        drop(active);
        recover(dir, "bravo").unwrap();
        assert!(!foreign.path.exists() && !foreign.owner.path().exists());
        assert_eq!(fs::read(&legacy).unwrap(), b"unmarked");
        assert_eq!(fs::read_dir(dir).unwrap().count(), 1);
    }
}
