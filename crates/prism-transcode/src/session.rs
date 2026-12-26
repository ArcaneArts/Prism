use std::collections::HashMap;
use std::future::Future;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, Weak};
use std::time::Duration;

use prism_core::{PrismError, Result, TranscodeSettings};
use tokio::fs;
use tokio::sync::{oneshot, watch, Semaphore};
use tokio::time::{sleep, sleep_until, Instant};
use tracing::{info, warn};
use uuid::Uuid;

use crate::hls::{holds_reload, Asset, Playlist};
use crate::{ffmpeg, scratch};
use crate::{BitrateLimit, TranscodePlan};

pub enum TranscodeInput {
    Local(PathBuf),
    Loopback {
        url: String,
        serve: Pin<Box<dyn Future<Output = Result<()>> + Send>>,
    },
}

pub struct TranscodeRequest {
    pub session_id: Uuid,
    pub settings: TranscodeSettings,
    pub input: TranscodeInput,
    pub plan: TranscodePlan,
    pub start_position_ms: Option<i64>,
}

#[derive(Debug, Clone, Copy)]
enum Activity {
    Accessed(Instant),
    Stopped,
}

type Control = watch::Sender<Activity>;
const REPLAY_GRACE: Duration = Duration::from_secs(60);
/// Playlist requests one conversion keeps waiting. A player has one, and a second while it changes
/// quality. Any more are answered at once.
const MAX_HELD_RELOADS: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailureKind {
    Conversion,
    CopyOverLimit,
    EncodeOverLimit,
}

#[derive(Debug)]
struct Failure {
    at: Instant,
    message: String,
    kind: FailureKind,
}

#[derive(Debug, Default)]
struct Outcome {
    failure: OnceLock<Failure>,
    expired: AtomicBool,
}

#[derive(Debug, Clone, Default)]
pub struct TranscodeStatus(Arc<Outcome>);

impl TranscodeStatus {
    fn fail(&self, hint: &str) {
        self.0.failure.get_or_init(|| Failure {
            at: Instant::now(),
            message: format!("Conversion stopped: {hint}."),
            kind: FailureKind::Conversion,
        });
    }

    pub fn failure_kind(&self) -> Option<FailureKind> {
        self.0.failure.get().map(|failure| failure.kind)
    }

    pub fn failure(&self) -> Option<(&str, Duration)> {
        self.0
            .failure
            .get()
            .map(|failure| (failure.message.as_str(), failure.at.elapsed()))
    }

    fn expire(&self) {
        self.0.expired.store(true, Ordering::Release);
    }

    /// The output was cleared because nobody was reading it, not because someone stopped it.
    pub fn expired(&self) -> bool {
        self.0.expired.load(Ordering::Acquire)
    }
}

#[must_use = "dropping an unpublished transcode stops the job and removes its output"]
#[derive(Debug)]
pub struct PendingOpen {
    control: Control,
    output_dir: Option<PathBuf>,
    plan: TranscodePlan,
    pub stream_start_ms: i64,
    pub video_encoder: Option<String>,
    pub status: TranscodeStatus,
}

impl PendingOpen {
    pub fn check_limit(&self, limit: Option<BitrateLimit>) -> Result<()> {
        self.plan.check_limit(limit)
    }

    pub fn publish(mut self) -> Result<PathBuf> {
        if let Some((message, _)) = self.status.failure() {
            return Err(PrismError::Transcode(message.to_owned()));
        }
        if self.control.is_closed() || matches!(*self.control.borrow(), Activity::Stopped) {
            return Err(PrismError::Transcode(
                "session stopped during startup".into(),
            ));
        }
        Ok(self.output_dir.take().expect("unpublished output"))
    }

    pub async fn cancel(self) {
        let control = self.control.clone();
        drop(self);
        control.closed().await;
    }
}

impl Drop for PendingOpen {
    fn drop(&mut self) {
        if self.output_dir.is_some() {
            self.control.send_replace(Activity::Stopped);
        }
    }
}

#[derive(Clone)]
struct Job {
    control: Control,
    status: TranscodeStatus,
    plan: TranscodePlan,
    replay_bytes: Option<u64>,
    reloads: Arc<Semaphore>,
}

impl Job {
    async fn stop(&self) {
        self.control.send_replace(Activity::Stopped);
        self.control.closed().await;
    }

    async fn check_segment(
        &self,
        playlist: Playlist,
        path: &Path,
        name: &str,
        bytes: u64,
    ) -> Result<()> {
        let Some(limit) = self
            .plan
            .exceeded_segment_limit(playlist, path, name, bytes)
            .await?
        else {
            return Ok(());
        };
        if let Some((other, alternate)) = playlist.alternate_segment(name) {
            let path = path.with_file_name(&alternate);
            let also_over = match fs::metadata(&path).await {
                Ok(file) if file.is_file() => matches!(
                    self.plan
                        .exceeded_segment_limit(other, &path, &alternate, file.len())
                        .await,
                    Ok(Some(_))
                ),
                _ => false,
            };
            if !also_over {
                return Err(PrismError::Conflict(format!(
                    "This HLS quality exceeds the {limit} bps limit; try the other quality"
                )));
            }
        }
        let message = if self.plan.adaptive() {
            format!("Both video qualities exceed the {limit} bps limit. Try another version or ask an admin to check the limit.")
        } else {
            format!("HLS output exceeds the {limit} bps limit; restart playback at a lower quality")
        };
        self.status.0.failure.get_or_init(|| Failure {
            at: Instant::now(),
            message: message.clone(),
            kind: if self.plan.copies_video() {
                FailureKind::CopyOverLimit
            } else {
                FailureKind::EncodeOverLimit
            },
        });
        self.stop().await;
        Err(PrismError::Transcode(message))
    }
}

#[derive(Default)]
struct Sessions {
    jobs: HashMap<Uuid, Job>,
    replay_budget: u64,
    shutting_down: bool,
}

impl Sessions {
    fn trim_replays(&self) {
        let mut total = 0u64;
        let mut idle = Vec::new();
        for (id, job) in &self.jobs {
            let Some(bytes) = job.replay_bytes else {
                continue;
            };
            let Activity::Accessed(last) = *job.control.borrow() else {
                continue;
            };
            total = total.saturating_add(bytes);
            if last.elapsed() >= REPLAY_GRACE {
                idle.push((last, id, bytes, job));
            }
        }
        if total <= self.replay_budget {
            return;
        }
        idle.sort_unstable_by_key(|entry| entry.0);
        for (last, id, bytes, job) in idle {
            if job.control.send_if_modified(|activity| {
                if !matches!(*activity, Activity::Accessed(at) if at == last) {
                    return false;
                }
                job.status.expire();
                *activity = Activity::Stopped;
                true
            }) {
                info!(session_id = %id, bytes, "evicting idle HLS replay over cache budget");
                total -= bytes;
                if total <= self.replay_budget {
                    break;
                }
            }
        }
    }
}

#[derive(Clone)]
pub struct TranscodeManager {
    base_dir: PathBuf,
    worker_id: Option<Arc<str>>,
    sessions: Arc<Mutex<Sessions>>,
}

impl TranscodeManager {
    pub fn new(base_dir: PathBuf) -> Self {
        Self {
            base_dir,
            worker_id: None,
            sessions: Arc::default(),
        }
    }

    pub async fn for_worker(base_dir: PathBuf, worker_id: &str) -> Self {
        let owner = Arc::<str>::from(worker_id);
        if let Err(error) = scratch::recover(base_dir.clone(), owner.clone()).await {
            warn!(%error, "unable to prepare HLS scratch directory; retrying on conversion");
        }
        Self {
            worker_id: Some(owner),
            ..Self::new(base_dir)
        }
    }

    fn sessions(&self) -> MutexGuard<'_, Sessions> {
        self.sessions
            .lock()
            .unwrap_or_else(|error| error.into_inner())
    }

    pub async fn start_session(&self, req: TranscodeRequest) -> Result<PendingOpen> {
        let session_id = req.session_id;
        let output_dir = self.base_dir.join(session_id.to_string());
        let (control, mut activity) = watch::channel(Activity::Accessed(Instant::now()));
        let (ready, started) = oneshot::channel();
        let keyframe_seek = ffmpeg::seeks_to_keyframe(&req);
        let status = TranscodeStatus::default();
        let mut pending = PendingOpen {
            control: control.clone(),
            status: status.clone(),
            output_dir: Some(output_dir.clone()),
            plan: req.plan,
            stream_start_ms: req.start_position_ms.unwrap_or_default().max(0),
            video_encoder: None,
        };
        {
            let mut sessions = self.sessions();
            if sessions.shutting_down {
                return Err(PrismError::Transcode("transcoder is shutting down".into()));
            }
            if sessions.jobs.contains_key(&session_id) {
                return Err(PrismError::Conflict(
                    "transcode session already exists".into(),
                ));
            }
            let limit = req.settings.max_concurrent_transcodes as usize;
            let running = sessions
                .jobs
                .values()
                .filter(|job| job.replay_bytes.is_none());
            if running.count() >= limit {
                return Err(PrismError::RateLimited(
                    "All conversion slots are busy. Try again when another conversion finishes."
                        .into(),
                ));
            }
            let budget = req.settings.temp_cache_max_mb.saturating_mul(1024 * 1024);
            if budget != sessions.replay_budget {
                sessions.replay_budget = budget;
                sessions.trim_replays();
            }
            sessions.jobs.insert(
                session_id,
                Job {
                    control,
                    status: status.clone(),
                    plan: req.plan,
                    replay_bytes: None,
                    reloads: Arc::new(Semaphore::new(MAX_HELD_RELOADS)),
                },
            );
        }

        let sessions = Arc::downgrade(&self.sessions);
        let idle_timeout = Duration::from_secs(u64::from(req.settings.idle_timeout_minutes) * 60);
        let worker_id = self.worker_id.clone();
        let directory = output_dir;
        tokio::spawn(async move {
            let mut ready = Some(ready);
            let result = match scratch::create(directory.clone(), worker_id, session_id).await {
                Ok(_lease) => {
                    let result = ffmpeg::run(
                        req,
                        &directory,
                        &mut ready,
                        until_stopped(&mut activity, idle_timeout, &sessions, &status),
                        |bytes| {
                            if let Some(sessions) = sessions.upgrade() {
                                let mut sessions =
                                    sessions.lock().unwrap_or_else(|error| error.into_inner());
                                if let Some(job) = sessions.jobs.get_mut(&session_id) {
                                    job.replay_bytes = Some(bytes);
                                    sessions.trim_replays();
                                }
                            }
                        },
                    )
                    .await
                    .map_err(|failure| {
                        if ready.is_none() && !matches!(*activity.borrow(), Activity::Stopped) {
                            status.fail(&failure.hint);
                        }
                        failure.error
                    });
                    if let Err(error) = fs::remove_dir_all(&directory).await {
                        warn!(%session_id, %error, "failed to remove transcode output");
                    }
                    result
                }
                Err(error) => {
                    drop(req);
                    let hint = match error.kind() {
                        ErrorKind::StorageFull
                        | ErrorKind::QuotaExceeded
                        | ErrorKind::FileTooLarge => crate::fmp4::STORAGE_HINT,
                        ErrorKind::PermissionDenied | ErrorKind::ReadOnlyFilesystem => {
                            "check write access to the worker's transcode directory"
                        }
                        _ => "check the path to the worker's transcode directory",
                    };
                    warn!(%session_id, kind = ?error.kind(), "cannot create HLS output");
                    Err(PrismError::Transcode(format!(
                        "cannot create HLS output; {hint}"
                    )))
                }
            };
            if let Some(sessions) = sessions.upgrade() {
                sessions
                    .lock()
                    .unwrap_or_else(|error| error.into_inner())
                    .jobs
                    .remove(&session_id);
            }
            if let Some(ready) = ready {
                let error = result.err().unwrap_or_else(|| {
                    PrismError::Transcode("session stopped during startup".into())
                });
                let _ = ready.send(Err(error));
            } else if let Err(error) = result {
                warn!(%session_id, %error, "transcode ended early");
            }
        });
        pending.video_encoder = started
            .await
            .map_err(|_| PrismError::Transcode("transcode task exited during startup".into()))??
            .describe();
        if keyframe_seek {
            pending.stream_start_ms = ffmpeg::keyframe_start_ms(
                pending.output_dir.as_deref().expect("unpublished output"),
                pending.stream_start_ms,
            )
            .await;
        }
        Ok(pending)
    }

    pub fn check_recovery(
        &self,
        session_id: Uuid,
        plan: TranscodePlan,
        limit: Option<BitrateLimit>,
    ) -> Result<()> {
        let sessions = self.sessions();
        let job = sessions
            .jobs
            .get(&session_id)
            .filter(|job| {
                !job.control.is_closed() && matches!(*job.control.borrow(), Activity::Accessed(_))
            })
            .ok_or_else(|| PrismError::NotFound("transcode session not found".into()))?;
        job.plan.check_limit(limit)?;
        if job.plan != plan {
            return Err(PrismError::Conflict(
                "Conversion settings changed. Reopen playback.".into(),
            ));
        }
        if let Some((message, _)) = job.status.failure() {
            return Err(PrismError::Transcode(message.to_owned()));
        }
        Ok(())
    }

    pub async fn read_asset(
        &self,
        session_id: Uuid,
        filename: &str,
        current_limit: Option<BitrateLimit>,
    ) -> Result<Vec<u8>> {
        self.reload_asset(session_id, filename, current_limit, None)
            .await
    }

    /// Reads an asset. A playlist that is still growing waits for the segment numbered `awaited`,
    /// so a player learns about it when it is ready instead of at its next look.
    pub async fn reload_asset(
        &self,
        session_id: Uuid,
        filename: &str,
        current_limit: Option<BitrateLimit>,
        awaited: Option<u64>,
    ) -> Result<Vec<u8>> {
        let requested = Instant::now();
        let missing = || PrismError::NotFound("transcode session not found".into());
        let job = self
            .sessions()
            .jobs
            .get(&session_id)
            .cloned()
            .ok_or_else(missing)?;
        let Job {
            control,
            plan,
            status,
            reloads,
            ..
        } = &job;
        let held = awaited.and_then(|segment| Some((segment, reloads.try_acquire().ok()?)));
        plan.check_limit(current_limit)?;
        let asset = plan.asset(filename)?;
        let path = self.base_dir.join(session_id.to_string()).join(filename);
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if status.failure().is_some() {
                control.closed().await;
                return Err(missing());
            }
            if matches!(*control.borrow(), Activity::Stopped) || control.is_closed() {
                return Err(missing());
            }
            match fs::metadata(&path).await {
                Ok(metadata) if metadata.is_file() => {
                    if let Asset::Segment(playlist) = asset {
                        job.check_segment(playlist, &path, filename, metadata.len())
                            .await?;
                    }
                    let mut bytes = fs::read(&path)
                        .await
                        .map_err(|_| PrismError::NotFound("HLS asset unavailable".into()))?;
                    if let Err(error) = asset.validate(&bytes, metadata.len()) {
                        status.fail(crate::fmp4::STORAGE_HINT);
                        job.stop().await;
                        return Err(error);
                    }
                    let mut growing = matches!(asset, Asset::Playlist);
                    if growing {
                        if let Some(open) = bytes.trim_ascii_end().strip_suffix(b"#EXT-X-ENDLIST") {
                            let sessions = self.sessions();
                            let job = sessions.jobs.get(&session_id).ok_or_else(missing)?;
                            growing = job.replay_bytes.is_none();
                            if growing {
                                bytes.truncate(open.len());
                            }
                        }
                    }
                    // The request counts as use, not the wait: whoever sent it may be gone by now.
                    let mut open = false;
                    control.send_if_modified(|activity| match activity {
                        Activity::Accessed(last) => {
                            open = true;
                            let newer = requested > *last;
                            *last = requested.max(*last);
                            newer
                        }
                        Activity::Stopped => false,
                    });
                    if !open || control.is_closed() || status.failure().is_some() {
                        return Err(missing());
                    }
                    let hold = matches!(&held, Some((segment, _))
                        if growing && holds_reload(&bytes, *segment, requested.elapsed()));
                    if !hold {
                        return Ok(bytes);
                    }
                    tokio::select! {
                        _ = control.closed() => return Err(missing()),
                        _ = sleep(Duration::from_millis(50)) => {}
                    }
                    continue;
                }
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                    return Err(PrismError::Transcode(format!(
                        "read HLS asset failed: {error}"
                    )));
                }
                _ => {}
            }
            if Instant::now() >= deadline {
                return Err(PrismError::NotFound("HLS asset not found".into()));
            }
            tokio::select! {
                _ = control.closed() => return Err(missing()),
                _ = sleep(Duration::from_millis(50)) => {}
            }
        }
    }

    pub async fn stop_session(&self, session_id: Uuid) {
        let job = self.sessions().jobs.get(&session_id).cloned();
        if let Some(job) = job {
            job.stop().await;
        }
    }

    pub async fn shutdown_all(&self) {
        let controls: Vec<_> = {
            let mut sessions = self.sessions();
            sessions.shutting_down = true;
            sessions
                .jobs
                .values()
                .map(|job| job.control.clone())
                .collect()
        };
        for control in &controls {
            control.send_replace(Activity::Stopped);
        }
        for control in controls {
            control.closed().await;
        }
    }

    pub fn shutting_down(&self) -> bool {
        self.sessions().shutting_down
    }

    pub async fn active_sessions(&self) -> Vec<(Uuid, Duration)> {
        self.sessions()
            .jobs
            .iter()
            .filter_map(|(id, job)| match *job.control.borrow() {
                Activity::Accessed(last) => Some((*id, last.elapsed())),
                Activity::Stopped => None,
            })
            .collect()
    }

    pub fn base_dir(&self) -> &Path {
        &self.base_dir
    }
}

async fn until_stopped(
    activity: &mut watch::Receiver<Activity>,
    idle_timeout: Duration,
    sessions: &Weak<Mutex<Sessions>>,
    status: &TranscodeStatus,
) {
    loop {
        let Activity::Accessed(last) = *activity.borrow_and_update() else {
            return;
        };
        let idle = async {
            if idle_timeout > REPLAY_GRACE {
                sleep_until(last + REPLAY_GRACE).await;
                if let Some(sessions) = sessions.upgrade() {
                    sessions
                        .lock()
                        .unwrap_or_else(|error| error.into_inner())
                        .trim_replays();
                }
            }
            sleep_until(last + idle_timeout).await;
        };
        tokio::select! {
            result = activity.changed() => if result.is_err() { return; },
            _ = idle => {
                if !activity.has_changed().unwrap_or(false) {
                    status.expire();
                    return;
                }
            }
        }
    }
}
