//! Finds new files without anyone pressing Scan. Storage that looks for files by itself is scanned
//! when the worker starts, on an interval, and for a local folder also when something in it
//! changes. The interval covers S3, network shares and anything else that reports no changes.

use std::collections::{HashMap, HashSet};
use std::fs::Metadata;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use chrono::{DateTime, Utc};
use notify::event::ModifyKind;
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use prism_core::{DetectedKind, JobType, Result};
use prism_db::repos::jobs as jobs_repo;
use prism_db::repos::storage::{self as storage_repo, AutomaticSource};
use tokio::sync::watch;
use tracing::{info, warn};
use uuid::Uuid;

use crate::state::WorkerState;

const TICK: Duration = Duration::from_secs(2);
/// How often added or changed storage and returning drives are noticed.
const RECONCILE: Duration = Duration::from_secs(10);
/// A copy counts as finished once its files kept their size this long.
const SETTLE: Duration = Duration::from_secs(5);
/// Files that arrive all the time, or one very slow copy, hold the others up no longer than this.
const SETTLE_LIMIT: Duration = Duration::from_secs(600);
/// Between scans of one folder that keeps changing.
const MIN_GAP: Duration = Duration::from_secs(30);
/// Changed files whose size is followed. Beyond this many only the events count.
const FOLLOWED_FILES: usize = 2_000;

/// Paths that changed since the last tick, by source. Filled by the watchers' own threads.
type Changes = Arc<Mutex<HashMap<Uuid, HashSet<PathBuf>>>>;
type FileState = Option<(u64, Option<SystemTime>)>;

/// Which folder is at a source's path. Another one appears there when a drive is mounted.
type FolderId = (u64, u64);

struct Folder {
    root: PathBuf,
    id: Option<FolderId>,
    /// Kept alive to keep watching. `None` when the folder is away or can't be watched.
    _watcher: Option<RecommendedWatcher>,
}

struct Pending {
    since: Instant,
    changed: Instant,
    files: HashMap<PathBuf, FileState>,
}

pub(crate) async fn run(state: WorkerState, mut shutdown_rx: watch::Receiver<bool>) {
    let mut scans = AutoScan {
        state,
        changes: Changes::default(),
        folders: HashMap::new(),
        pending: HashMap::new(),
        queued: HashMap::new(),
        starting: true,
    };
    let mut interval = tokio::time::interval(TICK);
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut reconciled: Option<Instant> = None;
    loop {
        tokio::select! {
            _ = crate::worker_loop::wait_for_shutdown(&mut shutdown_rx) => return,
            _ = interval.tick() => {}
        }
        if reconciled.is_none_or(|at| at.elapsed() >= RECONCILE) {
            if let Err(error) = scans.reconcile().await {
                warn!(%error, "could not check which storage to scan");
            }
            reconciled = Some(Instant::now());
        }
        scans.queue_settled().await;
    }
}

struct AutoScan {
    state: WorkerState,
    changes: Changes,
    folders: HashMap<Uuid, Folder>,
    pending: HashMap<Uuid, Pending>,
    /// When each source was last scanned or queued. The wall clock also counts a sleeping laptop.
    queued: HashMap<Uuid, DateTime<Utc>>,
    starting: bool,
}

impl AutoScan {
    /// Matches the watchers to the storage in Admin and queues the scans that are due.
    async fn reconcile(&mut self) -> Result<()> {
        let sources = storage_repo::list_automatic_sources(self.state.db.pool()).await?;
        let ids: HashSet<Uuid> = sources.iter().map(|source| source.id).collect();
        self.folders.retain(|id, _| ids.contains(id));
        self.pending.retain(|id, _| ids.contains(id));
        self.queued.retain(|id, _| ids.contains(id));
        for source in sources {
            let returned = source.is_local && self.watch_folder(&source).await;
            let now = Utc::now();
            // Adding storage to a library scans it, so only a start scans without waiting.
            let due = match self.queued.get(&source.id) {
                Some(at) => {
                    let since = now.signed_duration_since(*at);
                    since.num_seconds() < 0 || since >= source.interval()
                }
                None => self.starting,
            };
            if due || returned {
                self.queue(source.id).await?;
            } else {
                self.queued.entry(source.id).or_insert(now);
            }
        }
        self.starting = false;
        Ok(())
    }

    /// Returns whether the folder came back after it was away.
    async fn watch_folder(&mut self, source: &AutomaticSource) -> bool {
        let root = PathBuf::from(&source.root);
        let id = {
            let root = root.clone();
            // A drive that is spinning up or a network share can take a while to answer.
            let look = tokio::task::spawn_blocking(move || std::fs::metadata(root).ok());
            look.await.ok().flatten().map(|meta| folder_id(&meta))
        };
        let known = self.folders.get(&source.id);
        if known.is_some_and(|folder| folder.root == root && folder.id == id) {
            return false;
        }
        let returned = known.is_some() && id.is_some();
        let watcher = match id {
            None => None,
            Some(_) => {
                let changes = self.changes.clone();
                let (source_id, folder) = (source.id, root.clone());
                // Linux adds a watch for every subfolder here.
                let started =
                    tokio::task::spawn_blocking(move || start_watcher(source_id, &folder, changes))
                        .await;
                match started {
                    Ok(Ok(watcher)) => Some(watcher),
                    Ok(Err(error)) => {
                        let every = source.interval().num_minutes();
                        warn!(source_id = %source.id, %error, every_minutes = every,
                              "can't watch this folder for changes; it is scanned on its interval only");
                        None
                    }
                    Err(_) => None,
                }
            }
        };
        self.folders.insert(
            source.id,
            Folder {
                root,
                id,
                _watcher: watcher,
            },
        );
        returned
    }

    /// Queues a scan of each folder whose changed files have stopped growing.
    async fn queue_settled(&mut self) {
        let changes = {
            let mut changes = self.changes.lock().unwrap_or_else(|e| e.into_inner());
            std::mem::take(&mut *changes)
        };
        let now = Instant::now();
        for (source_id, paths) in changes {
            let pending = self.pending.entry(source_id).or_insert_with(|| Pending {
                since: now,
                changed: now,
                files: HashMap::new(),
            });
            pending.changed = now;
            for path in paths {
                if pending.files.len() < FOLLOWED_FILES {
                    pending.files.entry(path).or_default();
                }
            }
        }
        for source_id in self.pending.keys().copied().collect::<Vec<_>>() {
            let Some(mut pending) = self.pending.remove(&source_id) else {
                continue;
            };
            let files = std::mem::take(&mut pending.files);
            let Ok((files, growing)) = tokio::task::spawn_blocking(move || measure(files)).await
            else {
                continue;
            };
            if growing {
                pending.changed = Instant::now();
            }
            let settled = pending.changed.elapsed() >= SETTLE;
            let overdue = pending.since.elapsed() >= SETTLE_LIMIT;
            let rested = self.queued.get(&source_id).is_none_or(|at| {
                let since = Utc::now().signed_duration_since(*at).num_milliseconds();
                since < 0 || since >= MIN_GAP.as_millis() as i64
            });
            if (settled || overdue) && rested && self.queue(source_id).await.is_ok() {
                if settled {
                    continue;
                }
                pending.since = Instant::now();
            }
            pending.files = files;
            self.pending.insert(source_id, pending);
        }
    }

    async fn queue(&mut self, source_id: Uuid) -> Result<()> {
        // A scan that is running may have listed the folder before the change.
        jobs_repo::enqueue_debounced_job(
            self.state.db.pool(),
            JobType::ScanSource,
            serde_json::json!({ "source_id": source_id.to_string(), "automatic": true }),
            "source_id",
            0,
        )
        .await?;
        self.queued.insert(source_id, Utc::now());
        self.state.activity.touch();
        Ok(())
    }
}

fn start_watcher(
    source_id: Uuid,
    root: &Path,
    changes: Changes,
) -> notify::Result<RecommendedWatcher> {
    let base = root.to_owned();
    let mut watcher = notify::recommended_watcher(move |event: notify::Result<Event>| {
        let paths = match event {
            Ok(event) if event.need_rescan() => vec![base.clone()],
            Ok(event) if is_change(&event.kind) => event.paths,
            Ok(_) => return,
            // Changes may have been missed.
            Err(_) => vec![base.clone()],
        };
        let paths: Vec<PathBuf> = paths
            .into_iter()
            .filter(|path| matters(&base, path))
            .collect();
        if !paths.is_empty() {
            let mut changes = changes.lock().unwrap_or_else(|e| e.into_inner());
            changes.entry(source_id).or_default().extend(paths);
        }
    })?;
    watcher.watch(root, RecursiveMode::Recursive)?;
    info!(%source_id, "watching this folder for new files");
    Ok(watcher)
}

/// Reading a file or changing its attributes is no reason to scan.
fn is_change(kind: &EventKind) -> bool {
    !matches!(
        kind,
        EventKind::Access(_) | EventKind::Modify(ModifyKind::Metadata(_))
    )
}

/// Skips hidden files and folders, and files Prism never shows, like a download in progress.
fn matters(root: &Path, path: &Path) -> bool {
    let inside = path.strip_prefix(root).unwrap_or(path);
    let hidden = inside.components().any(
        |part| matches!(part, Component::Normal(name) if name.to_string_lossy().starts_with('.')),
    );
    if hidden {
        return false;
    }
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    DetectedKind::from_file_name(&name) != DetectedKind::Other || path.is_dir()
}

/// Looks at the files again. True if any of them is still changing.
fn measure(mut files: HashMap<PathBuf, FileState>) -> (HashMap<PathBuf, FileState>, bool) {
    let mut growing = false;
    for (path, state) in &mut files {
        let now = std::fs::metadata(path)
            .ok()
            .filter(Metadata::is_file)
            .map(|meta| (meta.len(), meta.modified().ok()));
        growing |= *state != now;
        *state = now;
    }
    (files, growing)
}

#[cfg(unix)]
fn folder_id(meta: &Metadata) -> FolderId {
    use std::os::unix::fs::MetadataExt;
    (meta.dev(), meta.ino())
}

#[cfg(not(unix))]
fn folder_id(meta: &Metadata) -> FolderId {
    let created = meta
        .created()
        .ok()
        .and_then(|at| at.duration_since(SystemTime::UNIX_EPOCH).ok());
    (0, created.map_or(0, |at| at.as_millis() as u64))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_and_unfinished_files_do_not_start_a_scan() {
        let root = tempfile::tempdir().unwrap();
        let path = |name: &str| root.path().join(name);
        for name in ["Film.mkv", "Show/Season 1", "Film.srt", "Notes", "gone.mp3"] {
            assert!(matters(root.path(), &path(name)), "{name}");
        }
        for name in [".DS_Store", ".Trashes/Film.mkv", "Film.mkv.part", "rip.log"] {
            assert!(!matters(root.path(), &path(name)), "{name}");
        }
        std::fs::create_dir(path("Vol. 1.zip")).unwrap();
        assert!(matters(root.path(), &path("Vol. 1.zip")));
    }

    #[test]
    fn a_growing_file_is_not_settled() {
        let root = tempfile::tempdir().unwrap();
        let film = root.path().join("Film.mkv");
        std::fs::write(&film, b"one").unwrap();
        let (files, growing) = measure(HashMap::from([(film.clone(), None)]));
        assert!(growing);
        let (files, growing) = measure(files);
        assert!(!growing);
        std::fs::write(&film, b"one two").unwrap();
        assert!(measure(files).1);
    }
}
