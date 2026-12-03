use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use prism_core::WorkerRuntimeConfig;
use prism_worker_lib::PrismWorkerHandle;
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct DesktopDaemonStatus {
    pub worker_running: bool,
    pub worker_url: String,
    pub loopback_url: String,
    pub jobs_paused: bool,
    pub autostart_enabled: bool,
}

/// Supervises the embedded `prism-worker` daemon (including its managed embedded PostgreSQL
/// subprocess) inside the desktop app lifecycle so closing the GUI window keeps the worker
/// alive in the system tray, and quitting shuts down PostgreSQL cleanly with zero orphans.
pub struct DesktopWorkerDaemon {
    handle: Option<PrismWorkerHandle>,
    pub local_addr: SocketAddr,
    pub data_dir: PathBuf,
    pub jobs_paused: Arc<AtomicBool>,
}

impl DesktopWorkerDaemon {
    pub async fn start(data_dir: PathBuf, bind_addr: SocketAddr) -> anyhow::Result<Self> {
        let handle = PrismWorkerHandle::start(
            WorkerRuntimeConfig {
                bind_addr,
                data_dir: data_dir.clone(),
                database_url: None,
                display_name: "Prism Desktop Worker".into(),
                ..Default::default()
            },
            None,
        )
        .await
        .map_err(|e| anyhow::anyhow!("failed to start desktop prism-worker daemon: {e}"))?;

        let local_addr = handle.local_addr;
        Ok(Self {
            handle: Some(handle),
            local_addr,
            data_dir,
            jobs_paused: Arc::new(AtomicBool::new(false)),
        })
    }

    pub fn worker_url(&self) -> String {
        format!("http://{}", self.local_addr)
    }

    pub fn set_jobs_paused(&self, paused: bool) -> bool {
        self.jobs_paused.store(paused, Ordering::Relaxed);
        paused
    }

    pub fn is_jobs_paused(&self) -> bool {
        self.jobs_paused.load(Ordering::Relaxed)
    }

    pub async fn shutdown(mut self) {
        if let Some(h) = self.handle.take() {
            h.shutdown().await;
        }
    }
}
