use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::time::Duration;

use prism_core::WorkerRuntimeConfig;
use prism_worker_lib::worker_loop::{self, JobSummary};
use prism_worker_lib::state::WorkerState;
use prism_worker_lib::{PrismWorkerHandle, dashboard};
use serde::Serialize;
use tokio::sync::watch;

use crate::awake::{Awake, Keep};

const USE_CHECK: Duration = Duration::from_secs(15);

#[derive(Debug, Clone, Serialize)]
pub struct DesktopDaemonStatus {
    pub worker_running: bool,
    pub worker_url: String,
    pub loopback_url: String,
    pub jobs_paused: bool,
    pub autostart_enabled: bool,
    pub data_dir: String,
    pub jobs: Option<JobSummary>,
}

/// Supervises the embedded `prism-worker` daemon (including its managed embedded PostgreSQL
/// subprocess) inside the desktop app lifecycle so closing the GUI window keeps the worker
/// alive in the system tray, and quitting shuts down PostgreSQL cleanly with zero orphans.
pub struct DesktopWorkerDaemon {
    handle: Option<PrismWorkerHandle>,
    pub local_addr: SocketAddr,
    pub data_dir: PathBuf,
    /// Dropping it lets the computer sleep again.
    _stay_awake: watch::Sender<()>,
}

/// Holds the computer awake while other devices play from this worker or send files to it.
fn stay_awake_while_used(state: WorkerState) -> watch::Sender<()> {
    let (alive, mut ended) = watch::channel(());
    tokio::spawn(async move {
        let mut awake = None;
        loop {
            // Without an answer from the database, leave things as they are.
            if let Ok(used) = dashboard::in_use(&state).await
                && used != awake.is_some()
            {
                awake = used
                    .then(|| Awake::hold(Keep::Computer, "Prism is streaming or receiving files"))
                    .flatten();
            }
            tokio::select! {
                _ = ended.changed() => return,
                () = tokio::time::sleep(USE_CHECK) => {}
            }
        }
    });
    alive
}

impl DesktopWorkerDaemon {
    pub async fn start(data_dir: PathBuf, bind_addr: SocketAddr) -> anyhow::Result<Self> {
        let handle = PrismWorkerHandle::start(
            WorkerRuntimeConfig {
                bind_addr,
                data_dir: data_dir.clone(),
                transcode_temp_dir: std::env::var_os("PRISM_TRANSCODE_TEMP_DIR")
                    .filter(|path| !path.is_empty())
                    .map(PathBuf::from),
                database_url: None,
                display_name: "Prism Desktop Worker".into(),
                tmdb_api_base_url: std::env::var("PRISM_TMDB_API_BASE_URL").ok(),
                musicbrainz_api_base_url: std::env::var("PRISM_MUSICBRAINZ_API_BASE_URL").ok(),
                coverart_api_base_url: std::env::var("PRISM_COVERART_API_BASE_URL").ok(),
                openlibrary_api_base_url: std::env::var("PRISM_OPENLIBRARY_API_BASE_URL").ok(),
                audnexus_api_base_url: std::env::var("PRISM_AUDNEXUS_API_BASE_URL").ok(),
                audible_api_base_url: std::env::var("PRISM_AUDIBLE_API_BASE_URL").ok(),
                lrclib_api_base_url: std::env::var("PRISM_LRCLIB_API_BASE_URL").ok(),
                deezer_api_base_url: std::env::var("PRISM_DEEZER_API_BASE_URL").ok(),
                itunes_api_base_url: std::env::var("PRISM_ITUNES_API_BASE_URL").ok(),
                tvmaze_api_base_url: std::env::var("PRISM_TVMAZE_API_BASE_URL").ok(),
                ..Default::default()
            },
            None,
        )
        .await
        .map_err(|e| anyhow::anyhow!("failed to start desktop prism-worker daemon: {e}"))?;

        let local_addr = handle.local_addr;
        let _stay_awake = stay_awake_while_used(handle.state.clone());
        Ok(Self { handle: Some(handle), local_addr, data_dir, _stay_awake })
    }

    pub fn worker_url(&self) -> String {
        format!("http://{}", self.local_addr)
    }

    /// Stops (or resumes) claiming new background jobs; running jobs finish.
    pub fn set_jobs_paused(&self, paused: bool) -> bool {
        if let Some(h) = &self.handle {
            h.state.jobs_paused.store(paused, Ordering::Relaxed);
        }
        paused
    }

    pub fn is_jobs_paused(&self) -> bool {
        self.handle.as_ref().is_some_and(|h| h.state.jobs_paused.load(Ordering::Relaxed))
    }

    pub async fn job_summary(&self) -> Option<JobSummary> {
        worker_loop::job_summary(&self.handle.as_ref()?.state).await.ok()
    }

    pub async fn rescan_all_sources(&self) -> anyhow::Result<usize> {
        let h = self.handle.as_ref().ok_or_else(|| anyhow::anyhow!("worker is not running"))?;
        worker_loop::rescan_all_sources(&h.state).await.map_err(|e| anyhow::anyhow!("{e}"))
    }

    pub async fn shutdown(mut self) {
        if let Some(h) = self.handle.take() {
            h.shutdown().await;
        }
    }
}
