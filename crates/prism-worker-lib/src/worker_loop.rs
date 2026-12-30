use std::sync::Arc;
use std::time::Duration;

use prism_core::PrismError;
use prism_db::repos::jobs::{self as jobs_repo, JobLane};
use prism_db::repos::storage as storage_repo;
use tokio::sync::watch;
use tracing::{debug, info, warn};
use uuid::Uuid;

use crate::job_gate::JobGate;
use crate::scanner;
use crate::state::WorkerState;

/// Durable background job loops polling PostgreSQL `FOR UPDATE SKIP LOCKED`: the main queue, run
/// by one loop per CPU core; the cloud lane that downloads cloud-only files one at a time (see
/// [`crate::cloud_files`]); and the online lane for paced metadata lookups (see
/// [`crate::online_match`]). [`JobGate`] keeps one file's jobs and re-identify from overlapping.
pub fn spawn_job_worker(
    state: WorkerState,
    shutdown_rx: watch::Receiver<bool>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        // Nothing can be running yet: jobs a previous run left mid-way go back in the queue.
        match jobs_repo::requeue_interrupted_jobs(state.db.pool()).await {
            Ok(n) if n > 0 => info!(
                jobs = n,
                "requeued jobs interrupted by the previous shutdown"
            ),
            Ok(_) => {}
            Err(e) => warn!(error = %e, "could not requeue interrupted jobs"),
        }
        // Albums filed before their tracks' art reached them (a catalog match with no cover).
        match crate::ingest::audio::fill_album_covers(&state, None).await {
            Ok(n) if n > 0 => info!(albums = n, "gave coverless albums their tracks' artwork"),
            Ok(_) => {}
            Err(e) => warn!(error = %e, "could not fill album covers from tracks"),
        }
        let gate = JobGate::new();
        let workers = prism_core::background_job_workers();
        info!(workers, "background job queue started");
        let mut lanes = vec![
            tokio::spawn(schedule_upload_cleanup(state.clone(), shutdown_rx.clone())),
            tokio::spawn(crate::auto_scan::run(state.clone(), shutdown_rx.clone())),
            tokio::spawn(crate::movie_thumbnails::run(
                state.clone(),
                shutdown_rx.clone(),
            )),
            tokio::spawn(run_lane(
                state.clone(),
                shutdown_rx.clone(),
                gate.clone(),
                JobLane::Cloud,
            )),
            tokio::spawn(run_lane(
                state.clone(),
                shutdown_rx.clone(),
                gate.clone(),
                JobLane::Online,
            )),
        ];
        for _ in 0..workers {
            lanes.push(tokio::spawn(run_lane(
                state.clone(),
                shutdown_rx.clone(),
                gate.clone(),
                JobLane::Main,
            )));
        }
        for lane in lanes {
            let _ = lane.await;
        }
    })
}

async fn schedule_upload_cleanup(state: WorkerState, mut shutdown_rx: watch::Receiver<bool>) {
    let mut interval = tokio::time::interval(Duration::from_secs(60));
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            _ = wait_for_shutdown(&mut shutdown_rx) => return,
            _ = interval.tick() => {}
        }
        match jobs_repo::enqueue_expired_uploads(state.db.pool()).await {
            Ok(0) => {}
            Ok(_) => state.activity.touch(),
            Err(err) => warn!(error = %err, "could not queue expired uploads"),
        }
    }
}

async fn run_lane(
    state: WorkerState,
    mut shutdown_rx: watch::Receiver<bool>,
    gate: Arc<JobGate>,
    lane: JobLane,
) {
    loop {
        if *shutdown_rx.borrow() {
            break;
        }
        if state.jobs_paused.load(std::sync::atomic::Ordering::Relaxed) {
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_millis(500)) => continue,
                _ = wait_for_shutdown(&mut shutdown_rx) => break,
            }
        }
        match jobs_repo::claim_next_job_in_lane(state.db.pool(), lane).await {
            Ok(Some(job)) => {
                let activity = state.activity.clone();
                activity.begin(job.id);
                // Online lookups only touch the database row of one item; they skip the gate.
                let _permit = if lane == JobLane::Online {
                    None
                } else {
                    let permit = gate
                        .enter_reporting(
                            &job.job_type,
                            payload_uuid(&job, "source_object_id"),
                            |reason| activity.set_waiting(job.id, reason, None),
                        )
                        .await;
                    activity.clear_waiting(job.id);
                    Some(permit)
                };
                let run =
                    crate::activity::scope(activity.clone(), job.id, execute_job(&state, &job));
                let execute = async {
                    if lane == JobLane::Cloud {
                        crate::cloud_files::on_cloud_lane(run).await
                    } else {
                        run.await
                    }
                };
                // A job must survive a crash, so it can also stop here and run again from the
                // start. Dropping it ends its FFmpeg instead of waiting for a film's previews.
                let result = tokio::select! {
                    biased;
                    _ = wait_for_shutdown(&mut shutdown_rx) => None,
                    outcome = execute => Some(outcome),
                };
                finish_job(&state, &job, result).await;
                activity.end(job.id);
            }
            Ok(None) => {
                tokio::select! {
                    _ = tokio::time::sleep(Duration::from_millis(500)) => {}
                    _ = wait_for_shutdown(&mut shutdown_rx) => break,
                }
            }
            Err(e) => {
                debug!(error = %e, "job poll error");
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
        }
    }
}

pub(crate) async fn wait_for_shutdown(rx: &mut watch::Receiver<bool>) {
    loop {
        if *rx.borrow() {
            return;
        }
        if rx.changed().await.is_err() {
            return;
        }
    }
}

/// Records a job's outcome. `None` means it was interrupted by shutdown.
async fn finish_job(
    state: &WorkerState,
    job: &jobs_repo::JobRow,
    result: Option<prism_core::Result<()>>,
) {
    let pool = state.db.pool();
    let retry = match &result {
        Some(Err(PrismError::Storage(_))) if job.job_type == "reidentify_library" => None,
        _ => retry_delay_secs(job.attempts),
    };
    let outcome = match &result {
        None => "requeued",
        Some(Ok(())) => "succeeded",
        Some(Err(PrismError::NeedsCloudDownload(_))) => "cloud",
        Some(Err(_)) if retry.is_some() => "retry",
        Some(Err(_)) => "failed",
    };
    state.metrics.record_job(&job.job_type, outcome);
    match result {
        None => {
            let _ = jobs_repo::requeue_job(pool, job.id).await;
        }
        Some(Ok(())) => {
            let _ = jobs_repo::complete_job(pool, job.id).await;
        }
        Some(Err(PrismError::NeedsCloudDownload(file)))
            if !crate::cloud_files::in_cloud_lane() && !is_cloud_job(job) =>
        {
            if cloud_download_allowed(state, job).await {
                info!(job_id = %job.id, job_type = %job.job_type, %file, "file is cloud-only; job moved to the cloud download lane");
                let _ = jobs_repo::move_job_to_cloud_lane(pool, job.id).await;
            } else {
                info!(job_id = %job.id, job_type = %job.job_type, %file, "file is cloud-only and its source keeps cloud files in the cloud; skipped");
                let _ = jobs_repo::complete_job(pool, job.id).await;
            }
        }
        Some(Err(err)) => match retry {
            Some(delay) => {
                warn!(job_id = %job.id, job_type = %job.job_type, attempt = job.attempts, retry_in_secs = delay, error = %err, "background job failed; will retry");
                let _ = jobs_repo::retry_job_later(pool, job.id, &err.to_string(), delay).await;
            }
            None => {
                warn!(job_id = %job.id, job_type = %job.job_type, attempts = job.attempts, error = %err, "background job failed");
                let _ = jobs_repo::fail_job(pool, job.id, &err.to_string()).await;
            }
        },
    }
}

/// How many times a job runs before it is marked failed.
pub const MAX_JOB_ATTEMPTS: i32 = 4;

/// The wait before a failed job runs again (30 s, 2 min, 8 min), or `None` once it has had
/// [`MAX_JOB_ATTEMPTS`]. `attempts` counts the run that just failed. A busy or briefly unreachable
/// service gets time to recover; Rescan in Admin retries everything that still failed.
pub fn retry_delay_secs(attempts: i32) -> Option<i64> {
    (attempts < MAX_JOB_ATTEMPTS).then(|| 30 * 4i64.pow(attempts.max(1) as u32 - 1))
}

fn payload_uuid(job: &jobs_repo::JobRow, key: &str) -> Option<Uuid> {
    job.payload
        .get(key)
        .and_then(|v| v.as_str())
        .and_then(|s| Uuid::parse_str(s).ok())
}

/// Whether the job's file may be downloaded: its source's "download cloud-only files" switch.
async fn cloud_download_allowed(state: &WorkerState, job: &jobs_repo::JobRow) -> bool {
    let id = |key: &str| payload_uuid(job, key);
    let pool = state.db.pool();
    let allowed = if let Some(so_id) = id("source_object_id") {
        storage_repo::cloud_download_allowed_for_object(pool, so_id).await
    } else if let Some(item_id) = id("item_id") {
        storage_repo::cloud_download_allowed_for_item(pool, item_id).await
    } else {
        Ok(true)
    };
    allowed.unwrap_or(true)
}

fn is_cloud_job(job: &jobs_repo::JobRow) -> bool {
    job.payload
        .get("cloud_lane")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
}

/// While the cloud lane has a file downloaded, runs that file's other queued analysis jobs
/// (loudness, AcoustID, keyframe hashing) right away so it is downloaded only once.
pub(crate) async fn run_queued_jobs_for_object(state: &WorkerState, source_object_id: Uuid) {
    let pool = state.db.pool();
    let claimed: Vec<jobs_repo::JobRow> = match sqlx::query_as(
        "UPDATE jobs SET state = 'running', attempts = attempts + 1, started_at = NOW()
         WHERE state = 'queued' AND payload->>'source_object_id' = $1
           AND job_type IN ('analyze_loudness', 'fingerprint_audio', 'hash_keyframes')
         RETURNING id, job_type, payload, state, progress_pct, attempts, error_message, created_at, started_at, finished_at",
    )
    .bind(source_object_id.to_string())
    .fetch_all(pool)
    .await
    {
        Ok(rows) => rows,
        Err(e) => {
            warn!(%source_object_id, error = %e, "could not claim the downloaded file's analysis jobs");
            return;
        }
    };
    for job in claimed {
        state.activity.begin(job.id);
        // Boxed: the probe job that calls this is itself an `execute_job` future.
        let run = crate::activity::scope(state.activity.clone(), job.id, execute_job(state, &job));
        let result = Box::pin(run).await;
        finish_job(state, &job, Some(result)).await;
        state.activity.end(job.id);
    }
}

async fn execute_job(state: &WorkerState, job: &jobs_repo::JobRow) -> prism_core::Result<()> {
    match job.job_type.as_str() {
        "cleanup_uploads" => {
            let upload = payload_uuid(job, "upload_id")
                .ok_or_else(|| PrismError::BadRequest("cleanup job missing upload ID".into()))?;
            crate::routes::uploads::cleanup_expired(state, upload).await
        }
        "scan_source" => {
            if let Some(id_str) = job.payload.get("source_id").and_then(|v| v.as_str()) {
                if let Ok(source_id) = Uuid::parse_str(id_str) {
                    let automatic = job.payload.get("automatic").and_then(|v| v.as_bool());
                    match scanner::scan_source(state, source_id).await {
                        // The storage says so in Admin. It is scanned again once it is back.
                        Err(PrismError::Storage(_)) if automatic == Some(true) => {}
                        report => {
                            report?;
                        }
                    }
                }
            }
            Ok(())
        }
        "probe_object" | "identify_item" => {
            if let Some(id_str) = job.payload.get("source_object_id").and_then(|v| v.as_str()) {
                if let Ok(so_id) = Uuid::parse_str(id_str) {
                    let renamed = job.payload.get("renamed").and_then(|v| v.as_bool());
                    if renamed == Some(true) {
                        crate::identifier::reidentify_object(state, so_id).await?;
                    } else {
                        crate::identifier::probe_and_identify_object(state, so_id).await?;
                    }
                }
            }
            Ok(())
        }
        "detect_intro_credits" => crate::markers::run_marker_job(state, &job.payload).await,
        "fingerprint_audio" | "hash_keyframes" => {
            if let Some(so_id) = job
                .payload
                .get("source_object_id")
                .and_then(|v| v.as_str())
                .and_then(|s| Uuid::parse_str(s).ok())
            {
                if job.job_type == "fingerprint_audio" {
                    crate::fingerprinting::run_audio_job(state, so_id).await?;
                } else {
                    crate::fingerprinting::run_keyframe_job(state, so_id).await?;
                }
            }
            Ok(())
        }
        "reidentify_library" => {
            if let Some(library_id) = job
                .payload
                .get("library_id")
                .and_then(|v| v.as_str())
                .and_then(|s| Uuid::parse_str(s).ok())
            {
                crate::reidentify::run_job(state, job.id, library_id).await?;
            }
            Ok(())
        }
        "enrich_metadata" => {
            if let Some(item_id) = job
                .payload
                .get("item_id")
                .and_then(|v| v.as_str())
                .and_then(|s| Uuid::parse_str(s).ok())
            {
                let tagged = job
                    .payload
                    .get("tagged")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                crate::online_match::run_job(state, item_id, tagged).await?;
            }
            Ok(())
        }
        "fetch_lyrics" => {
            if let Some(item_id) = job
                .payload
                .get("item_id")
                .and_then(|v| v.as_str())
                .and_then(|s| Uuid::parse_str(s).ok())
            {
                crate::online_match::lyrics::run_job(state, item_id).await?;
            }
            Ok(())
        }
        "group_collections" => crate::series::run_job(state).await,
        "analyze_loudness" => {
            if let Some(so_id) = job
                .payload
                .get("source_object_id")
                .and_then(|v| v.as_str())
                .and_then(|s| Uuid::parse_str(s).ok())
            {
                crate::analysis::run_loudness_job(state, so_id).await?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

/// Job queue counts for status displays (the desktop tray).
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct JobSummary {
    pub queued: i64,
    pub running: i64,
    /// Jobs waiting for (or running on) the cloud download lane.
    pub cloud_waiting: i64,
    pub failed_last_hour: i64,
}

pub async fn job_summary(state: &WorkerState) -> prism_core::Result<JobSummary> {
    let row: (i64, i64, i64, i64) = sqlx::query_as(
        "SELECT COUNT(*) FILTER (WHERE state = 'queued' AND run_after <= NOW()),
                COUNT(*) FILTER (WHERE state = 'running'),
                COUNT(*) FILTER (WHERE state IN ('queued', 'running') AND COALESCE((payload->>'cloud_lane')::boolean, FALSE)),
                COUNT(*) FILTER (WHERE state = 'failed' AND finished_at > NOW() - INTERVAL '1 hour')
         FROM jobs",
    )
    .fetch_one(state.db.pool())
    .await
    .map_err(|e| PrismError::Database(format!("job_summary: {e}")))?;
    Ok(JobSummary {
        queued: row.0,
        running: row.1,
        cloud_waiting: row.2,
        failed_last_hour: row.3,
    })
}

/// Queues a scan of every source. Returns how many were queued.
pub async fn rescan_all_sources(state: &WorkerState) -> prism_core::Result<usize> {
    let sources = prism_db::repos::storage::list_sources(state.db.pool()).await?;
    for s in &sources {
        jobs_repo::enqueue_job_unless_pending(
            state.db.pool(),
            prism_core::JobType::ScanSource,
            serde_json::json!({ "source_id": s.id.to_string() }),
            "source_id",
        )
        .await?;
    }
    Ok(sources.len())
}

#[cfg(test)]
mod tests {
    use super::retry_delay_secs;

    #[test]
    fn failed_jobs_back_off_then_give_up() {
        assert_eq!(retry_delay_secs(1), Some(30));
        assert_eq!(retry_delay_secs(2), Some(120));
        assert_eq!(retry_delay_secs(3), Some(480));
        assert_eq!(retry_delay_secs(4), None);
    }
}
