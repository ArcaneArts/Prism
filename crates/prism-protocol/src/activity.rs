//! The live import activity feed: what the background job queue is doing, job by job.

use chrono::{DateTime, Utc};
use prism_core::{ItemKind, JobType};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

/// Where a job stands, as the activity list shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ActivityState {
    Running,
    /// In line; it starts when a worker is free.
    Queued,
    /// Held back by something named in `waiting_on`.
    Waiting,
    Done,
    Failed,
}

/// What a waiting job is waiting on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum WaitReason {
    /// Its file is cloud-only; cloud files download one at a time.
    CloudDownload,
    /// An online service that takes requests at a fixed pace, or asked us to slow down.
    Provider,
    /// Another job is working on the same file.
    SameFile,
    /// A library rescan runs alone.
    LibraryRescan,
    /// A library rescan waits for running jobs to finish.
    OtherJobs,
    /// It failed and runs again at `run_after`.
    Retry,
    /// The job queue is paused (desktop tray).
    Paused,
}

/// The file, item, storage or library a job works on.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ActivityTargetDto {
    /// The file name, item title, storage or library name.
    pub name: String,
    /// More context: the folder a file is in, or the album / show an item belongs to.
    pub detail: Option<String>,
    pub item_id: Option<Uuid>,
    pub item_kind: Option<ItemKind>,
    pub artwork_artifact_id: Option<Uuid>,
    pub library_id: Option<Uuid>,
    pub library_name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ActivityJobDto {
    pub id: Uuid,
    pub job_type: JobType,
    /// The job in plain words: "Identifying", "Measuring loudness".
    pub label: String,
    pub state: ActivityState,
    /// What a running job is doing right now: "Downloading from the cloud", "Fetching artwork".
    pub step: Option<String>,
    pub waiting_on: Option<WaitReason>,
    /// Names what it waits on, when known ("MusicBrainz").
    pub wait_detail: Option<String>,
    /// 0–100 for jobs that report progress.
    pub progress_pct: Option<f32>,
    pub target: Option<ActivityTargetDto>,
    pub attempts: i32,
    pub error_message: Option<String>,
    pub created_at: DateTime<Utc>,
    pub started_at: Option<DateTime<Utc>>,
    pub finished_at: Option<DateTime<Utc>>,
    /// When a queued job may start (a retry or a debounced job).
    pub run_after: DateTime<Utc>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, ToSchema)]
pub struct ActivitySummaryDto {
    pub running: i64,
    pub queued: i64,
    pub waiting: i64,
    /// Failed in the last hour.
    pub failed: i64,
    pub paused: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ActivityDto {
    pub summary: ActivitySummaryDto,
    /// Running and waiting jobs first, then the head of the queue.
    pub jobs: Vec<ActivityJobDto>,
    /// Queued jobs not listed in `jobs`.
    pub more_queued: i64,
    /// Jobs that finished in the last few minutes and failures from the last hour, newest first.
    pub recent: Vec<ActivityJobDto>,
}
