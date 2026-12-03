use std::time::Duration;

use prism_db::repos::jobs as jobs_repo;
use tokio::sync::watch;
use tracing::{debug, warn};
use uuid::Uuid;

use crate::scanner;
use crate::state::WorkerState;

/// Durable background job loop polling PostgreSQL `FOR UPDATE SKIP LOCKED`.
pub fn spawn_job_worker(state: WorkerState, mut shutdown_rx: watch::Receiver<bool>) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        loop {
            if *shutdown_rx.borrow() {
                break;
            }
            match jobs_repo::claim_next_job(state.db.pool()).await {
                Ok(Some(job)) => {
                    let result = execute_job(&state, &job).await;
                    match result {
                        Ok(()) => {
                            let _ = jobs_repo::complete_job(state.db.pool(), job.id).await;
                        }
                        Err(err) => {
                            warn!(job_id = %job.id, job_type = %job.job_type, error = %err, "background job failed");
                            let _ = jobs_repo::fail_job(state.db.pool(), job.id, &err.to_string()).await;
                        }
                    }
                }
                Ok(None) => {
                    tokio::select! {
                        _ = tokio::time::sleep(Duration::from_millis(500)) => {}
                        _ = shutdown_rx.changed() => {
                            if *shutdown_rx.borrow() {
                                break;
                            }
                        }
                    }
                }
                Err(e) => {
                    debug!(error = %e, "job poll error");
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
            }
        }
    })
}

async fn execute_job(state: &WorkerState, job: &jobs_repo::JobRow) -> prism_core::Result<()> {
    match job.job_type.as_str() {
        "scan_source" => {
            if let Some(id_str) = job.payload.get("source_id").and_then(|v| v.as_str()) {
                if let Ok(source_id) = Uuid::parse_str(id_str) {
                    let _ = scanner::scan_source(state, source_id).await?;
                }
            }
            Ok(())
        }
        "probe_object" | "identify_item" => {
            if let Some(id_str) = job.payload.get("source_object_id").and_then(|v| v.as_str()) {
                if let Ok(so_id) = Uuid::parse_str(id_str) {
                    crate::identifier::probe_and_identify_object(state, so_id).await?;
                }
            }
            Ok(())
        }
        "detect_intro_credits" => crate::markers::run_marker_job(state, &job.payload).await,
        "fingerprint_audio" | "hash_keyframes" => {
            if let Some(so_id) = job.payload.get("source_object_id").and_then(|v| v.as_str()).and_then(|s| Uuid::parse_str(s).ok()) {
                if job.job_type == "fingerprint_audio" {
                    let check_tags = job.payload.get("check_tags").and_then(|v| v.as_bool()).unwrap_or(false);
                    crate::fingerprinting::run_audio_job(state, so_id, check_tags).await?;
                } else {
                    crate::fingerprinting::run_keyframe_job(state, so_id).await?;
                }
            }
            Ok(())
        }
        "analyze_loudness" => {
            if let Some(so_id) = job.payload.get("source_object_id").and_then(|v| v.as_str()).and_then(|s| Uuid::parse_str(s).ok()) {
                crate::analysis::run_loudness_job(state, so_id).await?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}
