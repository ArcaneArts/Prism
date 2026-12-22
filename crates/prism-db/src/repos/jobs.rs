use chrono::{DateTime, Utc};
use prism_core::{JobType, PrismError, Result};
use sqlx::{FromRow, PgPool};
use uuid::Uuid;

#[derive(Debug, Clone, FromRow)]
pub struct JobRow {
    pub id: Uuid,
    pub job_type: String,
    pub payload: serde_json::Value,
    pub state: String,
    pub progress_pct: f32,
    pub attempts: i32,
    pub error_message: Option<String>,
    pub created_at: DateTime<Utc>,
    pub started_at: Option<DateTime<Utc>>,
    pub finished_at: Option<DateTime<Utc>>,
}

pub async fn enqueue_job(
    executor: impl sqlx::PgExecutor<'_>,
    job_type: JobType,
    payload: serde_json::Value,
) -> Result<JobRow> {
    let id = prism_core::new_id();
    sqlx::query_as::<_, JobRow>(
        r#"
        INSERT INTO jobs (id, job_type, payload, state)
        VALUES ($1, $2, $3, 'queued')
        RETURNING id, job_type, payload, state, progress_pct, attempts, error_message, created_at, started_at, finished_at
        "#,
    )
    .bind(id)
    .bind(job_type.as_str())
    .bind(payload)
    .fetch_one(executor)
    .await
    .map_err(|e| PrismError::Database(format!("enqueue_job failed: {e}")))
}

pub async fn enqueue_expired_uploads(pool: &PgPool) -> Result<u64> {
    sqlx::query(
        "INSERT INTO jobs (id, job_type, payload)
         SELECT gen_random_uuid(), $1, jsonb_build_object('upload_id', uploads.id,
                                                          'source_id', uploads.target_source_id)
         FROM upload_sessions uploads
         WHERE uploads.state IN ('pending', 'uploading') AND uploads.expires_at <= NOW()
           AND NOT EXISTS (
               SELECT 1 FROM jobs WHERE job_type = $1 AND state IN ('queued', 'running', 'failed')
                 AND payload->>'upload_id' = uploads.id::text
           )
         ORDER BY uploads.expires_at, uploads.id
         LIMIT 64 FOR UPDATE OF uploads SKIP LOCKED",
    )
    .bind(JobType::CleanupUploads.as_str())
    .execute(pool)
    .await
    .map(|result| result.rows_affected())
    .map_err(|err| PrismError::Database(format!("queue expired uploads: {err}")))
}

/// Atomically claims the next runnable job using PostgreSQL `FOR UPDATE SKIP LOCKED`.
pub async fn claim_next_job(pool: &PgPool) -> Result<Option<JobRow>> {
    claim_next_job_in_lane(pool, JobLane::Main).await
}

/// Job types that only talk to online metadata services. They are paced to one request per
/// second per service, so they wait on their own lane instead of holding up the main queue.
pub const ONLINE_JOB_TYPES: [JobType; 2] = [JobType::EnrichMetadata, JobType::FetchLyrics];

/// The queues the worker drains side by side.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobLane {
    /// Everything else.
    Main,
    /// Jobs whose payload has `"cloud_lane": true` need a cloud-only file downloaded first. They
    /// run one at a time, so slow downloads never hold up the main job queue.
    Cloud,
    /// [`ONLINE_JOB_TYPES`].
    Online,
}

pub async fn claim_next_job_in_lane(pool: &PgPool, lane: JobLane) -> Result<Option<JobRow>> {
    let online: Vec<&str> = ONLINE_JOB_TYPES.iter().map(|t| t.as_str()).collect();
    sqlx::query_as::<_, JobRow>(
        r#"
        WITH next_job AS (
            SELECT id
            FROM jobs
            WHERE state = 'queued' AND run_after <= NOW()
              AND COALESCE((payload->>'cloud_lane')::boolean, FALSE) = $1
              AND (job_type = ANY($3)) = $2
            -- Lyrics wait behind every other lookup: a library's worth of them never holds up
            -- the matching of new files.
            ORDER BY (job_type = 'fetch_lyrics') ASC, created_at ASC
            FOR UPDATE SKIP LOCKED
            LIMIT 1
        )
        UPDATE jobs
        SET state = 'running',
            attempts = attempts + 1,
            started_at = NOW()
        FROM next_job
        WHERE jobs.id = next_job.id
        RETURNING jobs.id, jobs.job_type, jobs.payload, jobs.state, jobs.progress_pct,
                  jobs.attempts, jobs.error_message, jobs.created_at, jobs.started_at, jobs.finished_at
        "#,
    )
    .bind(lane == JobLane::Cloud)
    .bind(lane == JobLane::Online)
    .bind(&online)
    .fetch_optional(pool)
    .await
    .map_err(|e| PrismError::Database(format!("claim_next_job failed: {e}")))
}

/// Records how far a running job has got, 0–100.
pub async fn set_job_progress(pool: &PgPool, id: Uuid, pct: f32) -> Result<()> {
    sqlx::query("UPDATE jobs SET progress_pct = $2 WHERE id = $1")
        .bind(id)
        .bind(pct.clamp(0.0, 100.0))
        .execute(pool)
        .await
        .map_err(|e| PrismError::Database(format!("set_job_progress failed: {e}")))?;
    Ok(())
}

/// Puts a claimed job back in the queue on the cloud download lane (not counted as an attempt).
pub async fn move_job_to_cloud_lane(pool: &PgPool, id: Uuid) -> Result<()> {
    sqlx::query(
        "UPDATE jobs SET state = 'queued', started_at = NULL, attempts = GREATEST(attempts - 1, 0),
                         payload = payload || '{\"cloud_lane\": true}'::jsonb
         WHERE id = $1",
    )
    .bind(id)
    .execute(pool)
    .await
    .map_err(|e| PrismError::Database(format!("move_job_to_cloud_lane failed: {e}")))?;
    Ok(())
}

/// Puts a claimed job back in the queue unchanged (it was interrupted, not failed).
pub async fn requeue_job(pool: &PgPool, id: Uuid) -> Result<()> {
    sqlx::query("UPDATE jobs SET state = 'queued', started_at = NULL, attempts = GREATEST(attempts - 1, 0) WHERE id = $1")
        .bind(id)
        .execute(pool)
        .await
        .map_err(|e| PrismError::Database(format!("requeue_job failed: {e}")))?;
    Ok(())
}

/// At startup no job can still be running: requeues the ones a previous run left mid-way.
pub async fn requeue_interrupted_jobs(pool: &PgPool) -> Result<u64> {
    let r =
        sqlx::query("UPDATE jobs SET state = 'queued', started_at = NULL WHERE state = 'running'")
            .execute(pool)
            .await
            .map_err(|e| PrismError::Database(format!("requeue_interrupted_jobs failed: {e}")))?;
    Ok(r.rows_affected())
}

pub async fn complete_job(pool: &PgPool, id: Uuid) -> Result<()> {
    sqlx::query(
        "UPDATE jobs SET state = 'succeeded', progress_pct = 100.0, error_message = NULL, finished_at = NOW() WHERE id = $1",
    )
    .bind(id)
    .execute(pool)
    .await
    .map_err(|e| PrismError::Database(format!("complete_job failed: {e}")))?;
    Ok(())
}

pub async fn fail_job(pool: &PgPool, id: Uuid, error: &str) -> Result<()> {
    sqlx::query(
        "UPDATE jobs SET state = 'failed', error_message = $2, finished_at = NOW() WHERE id = $1",
    )
    .bind(id)
    .bind(error)
    .execute(pool)
    .await
    .map_err(|e| PrismError::Database(format!("fail_job failed: {e}")))?;
    Ok(())
}

/// Puts a failed job back in the queue to run again after `delay_secs`, keeping its error so the
/// jobs list shows why it is waiting.
pub async fn retry_job_later(pool: &PgPool, id: Uuid, error: &str, delay_secs: i64) -> Result<()> {
    sqlx::query(
        "UPDATE jobs SET state = 'queued', error_message = $2, started_at = NULL,
                run_after = NOW() + make_interval(secs => $3)
         WHERE id = $1",
    )
    .bind(id)
    .bind(error)
    .bind(delay_secs as f64)
    .execute(pool)
    .await
    .map_err(|e| PrismError::Database(format!("retry_job_later failed: {e}")))?;
    Ok(())
}

pub async fn list_recent_jobs(pool: &PgPool, limit: i64) -> Result<Vec<JobRow>> {
    sqlx::query_as::<_, JobRow>(
        r#"
        SELECT id, job_type, payload, state, progress_pct, attempts, error_message, created_at, started_at, finished_at
        FROM jobs
        ORDER BY created_at DESC
        LIMIT $1
        "#,
    )
    .bind(limit)
    .fetch_all(pool)
    .await
    .map_err(|e| PrismError::Database(format!("list_recent_jobs failed: {e}")))
}

/// Debounced enqueue keyed by `payload[dedupe_key]`: an already *queued* job with the same key
/// is pushed back to run `delay_secs` from now (coalescing bursts, e.g. a season's episodes being
/// identified one by one); otherwise a new job is queued to run after the delay. A job that is
/// already running does not absorb the request, so work arriving mid-run is never lost.
pub async fn enqueue_debounced_job(
    pool: &PgPool,
    job_type: JobType,
    payload: serde_json::Value,
    dedupe_key: &str,
    delay_secs: i64,
) -> Result<bool> {
    let key = payload
        .get(dedupe_key)
        .and_then(|v| v.as_str())
        .map(str::to_string);
    if let Some(key) = key.as_deref() {
        let bumped = sqlx::query(
            "UPDATE jobs SET run_after = NOW() + make_interval(secs => $4::double precision)
             WHERE job_type = $1 AND state = 'queued' AND payload->>$2 = $3",
        )
        .bind(job_type.as_str())
        .bind(dedupe_key)
        .bind(key)
        .bind(delay_secs as f64)
        .execute(pool)
        .await
        .map_err(|e| PrismError::Database(format!("enqueue_debounced_job failed: {e}")))?;
        if bumped.rows_affected() > 0 {
            return Ok(false);
        }
    }
    sqlx::query(
        "INSERT INTO jobs (id, job_type, payload, state, run_after)
         VALUES ($1, $2, $3, 'queued', NOW() + make_interval(secs => $4::double precision))",
    )
    .bind(prism_core::new_id())
    .bind(job_type.as_str())
    .bind(payload)
    .bind(delay_secs as f64)
    .execute(pool)
    .await
    .map_err(|e| PrismError::Database(format!("enqueue_debounced_job failed: {e}")))?;
    Ok(true)
}

/// Enqueues a job unless an identical (`job_type` + `payload->>key = value`) job is already
/// queued or running. Returns `true` when a new job was enqueued.
pub async fn enqueue_job_unless_pending(
    pool: &PgPool,
    job_type: JobType,
    payload: serde_json::Value,
    dedupe_key: &str,
) -> Result<bool> {
    let value = payload
        .get(dedupe_key)
        .and_then(|v| v.as_str())
        .map(str::to_string);
    if let Some(value) = value.as_deref() {
        let pending: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM jobs WHERE job_type = $1 AND state IN ('queued', 'running')
                            AND payload->>$2 = $3)",
        )
        .bind(job_type.as_str())
        .bind(dedupe_key)
        .bind(value)
        .fetch_one(pool)
        .await
        .map_err(|e| PrismError::Database(format!("enqueue_job_unless_pending failed: {e}")))?;
        if pending {
            return Ok(false);
        }
    }
    enqueue_job(pool, job_type, payload).await?;
    Ok(true)
}
