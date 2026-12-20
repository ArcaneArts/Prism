use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use prism_core::{PrismError, Result};
use tokio::fs;
use tokio::sync::{oneshot, watch};
use tokio::time::{sleep, sleep_until, Instant};
use tracing::warn;
use uuid::Uuid;

use crate::decision::TranscodeMode;
use crate::ffmpeg;

#[derive(Debug, Clone)]
pub struct TranscodeRequest {
    pub session_id: Uuid,
    pub input_path: PathBuf,
    pub cleanup_input_on_stop: bool,
    pub mode: TranscodeMode,
    pub start_position_ms: Option<i64>,
    pub max_bitrate_bps: Option<i64>,
}

#[derive(Clone, Copy)]
enum Activity {
    Accessed(Instant),
    Stopped,
}

type Control = watch::Sender<Activity>;

struct PendingOpen(Option<Control>);

impl Drop for PendingOpen {
    fn drop(&mut self) {
        if let Some(control) = self.0.take() {
            control.send_replace(Activity::Stopped);
        }
    }
}

#[derive(Default)]
struct Sessions {
    jobs: HashMap<Uuid, Control>,
    shutting_down: bool,
}

#[derive(Clone)]
pub struct TranscodeManager {
    base_dir: PathBuf,
    sessions: Arc<Mutex<Sessions>>,
    idle_timeout: Duration,
}

impl TranscodeManager {
    pub fn new(base_dir: PathBuf) -> Self {
        Self {
            base_dir,
            sessions: Arc::default(),
            idle_timeout: Duration::from_secs(15 * 60),
        }
    }

    pub fn with_idle_timeout(mut self, timeout: Duration) -> Self {
        self.idle_timeout = timeout;
        self
    }

    fn sessions(&self) -> MutexGuard<'_, Sessions> {
        self.sessions
            .lock()
            .unwrap_or_else(|error| error.into_inner())
    }

    pub async fn start_session(&self, req: TranscodeRequest) -> Result<PathBuf> {
        let session_id = req.session_id;
        let output_dir = self.base_dir.join(session_id.to_string());
        let (control, mut activity) = watch::channel(Activity::Accessed(Instant::now()));
        let (ready, started) = oneshot::channel();
        let mut pending = PendingOpen(Some(control.clone()));
        let shutting_down = {
            let mut sessions = self.sessions();
            if sessions.jobs.contains_key(&session_id) {
                return Err(PrismError::Conflict(
                    "transcode session already exists".into(),
                ));
            }
            if !sessions.shutting_down {
                sessions.jobs.insert(session_id, control);
            }
            sessions.shutting_down
        };
        if shutting_down {
            req.remove_staged_input().await;
            return Err(PrismError::Transcode("transcoder is shutting down".into()));
        }

        let sessions = Arc::downgrade(&self.sessions);
        let idle_timeout = self.idle_timeout;
        let directory = output_dir.clone();
        tokio::spawn(async move {
            let mut ready = Some(ready);
            let result = match fs::create_dir(&directory).await {
                Ok(()) => {
                    let result = ffmpeg::run(
                        &req,
                        &directory,
                        &mut ready,
                        until_stopped(&mut activity, idle_timeout),
                    )
                    .await;
                    if let Err(error) = fs::remove_dir_all(&directory).await {
                        warn!(%session_id, %error, "failed to remove transcode output");
                    }
                    result
                }
                Err(error) => Err(PrismError::Transcode(format!(
                    "create transcode dir failed: {error}"
                ))),
            };
            req.remove_staged_input().await;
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
        started
            .await
            .map_err(|_| PrismError::Transcode("transcode task exited during startup".into()))??;
        pending.0.take();
        Ok(output_dir)
    }

    pub async fn resolve_segment_path(&self, session_id: Uuid, filename: &str) -> Result<PathBuf> {
        if !ffmpeg::is_asset(filename) {
            return Err(PrismError::InvalidPath("invalid HLS asset name".into()));
        }
        let missing = || PrismError::NotFound("transcode session not found".into());
        let control = self
            .sessions()
            .jobs
            .get(&session_id)
            .cloned()
            .ok_or_else(missing)?;
        let path = self.base_dir.join(session_id.to_string()).join(filename);
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if matches!(*control.borrow(), Activity::Stopped) || control.is_closed() {
                return Err(missing());
            }
            match fs::metadata(&path).await {
                Ok(metadata) if metadata.is_file() && metadata.len() > 0 => {
                    let touched = control.send_if_modified(|activity| match activity {
                        Activity::Accessed(last) => {
                            *last = Instant::now();
                            true
                        }
                        Activity::Stopped => false,
                    });
                    return if touched { Ok(path) } else { Err(missing()) };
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
        let control = self.sessions().jobs.get(&session_id).cloned();
        if let Some(control) = control {
            control.send_replace(Activity::Stopped);
            control.closed().await;
        }
    }

    pub async fn shutdown_all(&self) {
        let controls: Vec<_> = {
            let mut sessions = self.sessions();
            sessions.shutting_down = true;
            sessions.jobs.values().cloned().collect()
        };
        for control in &controls {
            control.send_replace(Activity::Stopped);
        }
        for control in controls {
            control.closed().await;
        }
    }

    pub async fn active_sessions(&self) -> Vec<(Uuid, Duration)> {
        self.sessions()
            .jobs
            .iter()
            .filter_map(|(id, control)| match *control.borrow() {
                Activity::Accessed(last) => Some((*id, last.elapsed())),
                Activity::Stopped => None,
            })
            .collect()
    }

    pub fn base_dir(&self) -> &Path {
        &self.base_dir
    }
}

impl TranscodeRequest {
    async fn remove_staged_input(&self) {
        if self.cleanup_input_on_stop {
            if let Err(error) = fs::remove_file(&self.input_path).await {
                warn!(session_id = %self.session_id, %error, "failed to remove staged transcode input");
            }
        }
    }
}

async fn until_stopped(activity: &mut watch::Receiver<Activity>, idle_timeout: Duration) {
    loop {
        let Activity::Accessed(last) = *activity.borrow_and_update() else {
            return;
        };
        tokio::select! {
            result = activity.changed() => if result.is_err() { return; },
            _ = sleep_until(last + idle_timeout) => {
                if !activity.has_changed().unwrap_or(false) {
                    return;
                }
            }
        }
    }
}
