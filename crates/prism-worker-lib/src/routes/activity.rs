//! `GET /api/v1/admin/activity`: the import activity feed, job by job (see [`crate::activity`]).

use std::collections::{HashMap, HashSet};
use std::sync::atomic::Ordering;

use axum::extract::{Query, State};
use axum::Json;
use chrono::{DateTime, Utc};
use prism_core::{JobType, PrismError};
use prism_protocol::{
    ActivityDto, ActivityJobDto, ActivityState, ActivitySummaryDto, ActivityTargetDto, WaitReason,
};
use serde::Deserialize;
use sqlx::FromRow;
use uuid::Uuid;

use crate::activity::{job_label, Live};
use crate::auth::AdminUser;
use crate::error::AppResult;
use crate::routes::catalog::parse_item_kind;
use crate::state::WorkerState;

/// Running and queued jobs read per request; anything past this is counted, not listed.
const ACTIVE_CAP: i64 = 2000;
/// Queued jobs listed after the running and waiting ones.
const QUEUED_LISTED: usize = 40;

#[derive(Debug, Deserialize)]
pub struct ActivityQuery {
    /// Only jobs for this library's files, items, storage or rescans.
    pub library_id: Option<Uuid>,
}

#[derive(Debug, Clone, FromRow)]
struct Row {
    id: Uuid,
    job_type: String,
    payload: serde_json::Value,
    state: String,
    progress_pct: f32,
    attempts: i32,
    error_message: Option<String>,
    created_at: DateTime<Utc>,
    started_at: Option<DateTime<Utc>>,
    finished_at: Option<DateTime<Utc>>,
    run_after: DateTime<Utc>,
}

const COLUMNS: &str = "id, job_type, payload, state, progress_pct, attempts, error_message, \
                       created_at, started_at, finished_at, run_after";

fn db(what: &'static str) -> impl Fn(sqlx::Error) -> PrismError {
    move |e| PrismError::Database(format!("{what}: {e}"))
}

pub async fn get_activity(
    State(state): State<WorkerState>,
    _admin: AdminUser,
    Query(q): Query<ActivityQuery>,
) -> AppResult<Json<ActivityDto>> {
    Ok(Json(activity(&state, q.library_id).await?))
}

pub async fn activity(
    state: &WorkerState,
    library: Option<Uuid>,
) -> prism_core::Result<ActivityDto> {
    let pool = state.db.pool();
    let active: Vec<Row> = sqlx::query_as(&format!(
        "SELECT {COLUMNS} FROM jobs WHERE state IN ('running', 'queued')
         ORDER BY (state = 'running') DESC, created_at ASC LIMIT $1"
    ))
    .bind(ACTIVE_CAP)
    .fetch_all(pool)
    .await
    .map_err(db("activity jobs"))?;
    let (total_active, failed_hour): (i64, i64) = sqlx::query_as(
        "SELECT COUNT(*) FILTER (WHERE state IN ('running', 'queued')),
                COUNT(*) FILTER (WHERE state = 'failed' AND finished_at > NOW() - INTERVAL '1 hour')
         FROM jobs",
    )
    .fetch_one(pool)
    .await
    .map_err(db("activity counts"))?;
    let recent: Vec<Row> = sqlx::query_as(&format!(
        "SELECT {COLUMNS} FROM jobs
         WHERE (state = 'succeeded' AND finished_at > NOW() - INTERVAL '3 minutes')
            OR (state = 'failed' AND finished_at > NOW() - INTERVAL '1 hour')
         ORDER BY finished_at DESC LIMIT 30"
    ))
    .fetch_all(pool)
    .await
    .map_err(db("activity recent"))?;

    let live = state.activity.snapshot();
    let paused = state.jobs_paused.load(Ordering::Relaxed);
    let now = Utc::now();
    let cloud_running = active.iter().any(|r| r.state == "running" && cloud_lane(r));
    let rescan_running = active
        .iter()
        .any(|r| r.state == "running" && r.job_type == "reidentify_library");
    let targets = Targets::load(state, active.iter().chain(&recent)).await?;

    let mut jobs: Vec<ActivityJobDto> = active
        .iter()
        .map(|r| {
            let dto = to_dto(r, live.get(&r.id), &targets);
            classify(dto, r, paused, cloud_running, rescan_running, now)
        })
        .collect();
    let mut recent: Vec<ActivityJobDto> =
        recent.iter().map(|r| to_dto(r, None, &targets)).collect();
    if let Some(lib) = library {
        let mine = |j: &ActivityJobDto| j.target.as_ref().and_then(|t| t.library_id) == Some(lib);
        jobs.retain(mine);
        recent.retain(mine);
    }

    let count = |s: ActivityState| jobs.iter().filter(|j| j.state == s).count() as i64;
    let unread = if library.is_none() {
        (total_active - active.len() as i64).max(0)
    } else {
        0
    };
    let summary = ActivitySummaryDto {
        running: count(ActivityState::Running),
        waiting: count(ActivityState::Waiting),
        queued: count(ActivityState::Queued) + unread,
        failed: if library.is_none() {
            failed_hour
        } else {
            recent
                .iter()
                .filter(|j| j.state == ActivityState::Failed)
                .count() as i64
        },
        paused,
    };

    // Running first (by start), then waiting, then the head of the queue in the order it runs.
    jobs.sort_by_key(|j| match j.state {
        ActivityState::Running => 0,
        ActivityState::Waiting => 1,
        _ => 2,
    });
    let listed_queued = jobs
        .iter()
        .filter(|j| j.state == ActivityState::Queued)
        .count();
    let mut queued_seen = 0;
    jobs.retain(|j| {
        if j.state != ActivityState::Queued {
            return true;
        }
        queued_seen += 1;
        queued_seen <= QUEUED_LISTED
    });
    let more_queued = (listed_queued.saturating_sub(QUEUED_LISTED)) as i64 + unread;

    Ok(ActivityDto {
        summary,
        jobs,
        more_queued,
        recent,
    })
}

fn cloud_lane(r: &Row) -> bool {
    r.payload
        .get("cloud_lane")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
}

fn payload_uuid(r: &Row, key: &str) -> Option<Uuid> {
    r.payload
        .get(key)
        .and_then(|v| v.as_str())
        .and_then(|s| Uuid::parse_str(s).ok())
}

fn to_dto(r: &Row, live: Option<&Live>, targets: &Targets) -> ActivityJobDto {
    let state = match r.state.as_str() {
        "running" => ActivityState::Running,
        "succeeded" => ActivityState::Done,
        "failed" => ActivityState::Failed,
        _ => ActivityState::Queued,
    };
    let (waiting_on, wait_detail) = match live.and_then(|l| l.waiting.clone()) {
        Some((reason, detail)) => (Some(reason), detail),
        None => (None, None),
    };
    // A job that keeps no progress of its own sits at 0 until it's done.
    let progress_pct = match state {
        ActivityState::Running if r.progress_pct > 0.0 => Some(r.progress_pct),
        ActivityState::Done => Some(100.0),
        _ => None,
    };
    ActivityJobDto {
        id: r.id,
        job_type: JobType::parse(&r.job_type).unwrap_or(JobType::CleanupUploads),
        label: job_label(&r.job_type).to_string(),
        state,
        step: live.and_then(|l| l.step.clone()),
        waiting_on,
        wait_detail,
        progress_pct,
        target: targets.for_job(r),
        attempts: r.attempts,
        // A queued job keeps the error of the run that failed, to say why it's retrying.
        error_message: r.error_message.clone(),
        created_at: r.created_at,
        started_at: r.started_at,
        finished_at: r.finished_at,
        run_after: r.run_after,
    }
}

/// Decides whether a running or queued job is really running, waiting, or just in line.
fn classify(
    mut dto: ActivityJobDto,
    r: &Row,
    paused: bool,
    cloud_running: bool,
    rescan_running: bool,
    now: DateTime<Utc>,
) -> ActivityJobDto {
    match dto.state {
        ActivityState::Running if dto.waiting_on.is_some() => dto.state = ActivityState::Waiting,
        ActivityState::Queued => {
            let reason = if r.run_after > now && r.error_message.is_some() {
                Some(WaitReason::Retry)
            } else if paused {
                Some(WaitReason::Paused)
            } else if cloud_lane(r) && cloud_running {
                Some(WaitReason::CloudDownload)
            } else if rescan_running {
                Some(WaitReason::LibraryRescan)
            } else {
                None
            };
            if let Some(reason) = reason {
                dto.state = ActivityState::Waiting;
                dto.waiting_on = Some(reason);
            }
        }
        _ => {}
    }
    dto
}

#[derive(Debug, FromRow)]
struct ObjectRow {
    id: Uuid,
    filename: String,
    relative_path: String,
    source_id: Uuid,
    item_id: Option<Uuid>,
}

#[derive(Debug, FromRow)]
struct ItemRow {
    id: Uuid,
    title: String,
    item_kind: String,
    library_id: Uuid,
    artwork: Option<Uuid>,
    parent_title: Option<String>,
    grandparent_title: Option<String>,
}

#[derive(Debug, FromRow)]
struct SourceRow {
    id: Uuid,
    name: String,
    root_path_or_prefix: String,
    library_id: Option<Uuid>,
}

/// Names and artwork for the files, items, storage and libraries jobs work on.
#[derive(Default)]
struct Targets {
    objects: HashMap<Uuid, ObjectRow>,
    items: HashMap<Uuid, ItemRow>,
    sources: HashMap<Uuid, SourceRow>,
    libraries: HashMap<Uuid, String>,
}

impl Targets {
    async fn load<'a>(
        state: &WorkerState,
        rows: impl Iterator<Item = &'a Row>,
    ) -> prism_core::Result<Self> {
        let pool = state.db.pool();
        let (mut objects, mut items, mut sources) =
            (HashSet::new(), HashSet::new(), HashSet::new());
        for r in rows {
            objects.extend(payload_uuid(r, "source_object_id"));
            items.extend(payload_uuid(r, "item_id"));
            sources.extend(payload_uuid(r, "source_id"));
        }
        let objects: Vec<ObjectRow> = sqlx::query_as(
            "SELECT so.id, so.filename, so.relative_path, so.source_id,
                    (SELECT mf.item_id FROM media_files mf WHERE mf.source_object_id = so.id
                     ORDER BY mf.role = 'primary' DESC LIMIT 1) AS item_id
             FROM source_objects so WHERE so.id = ANY($1)",
        )
        .bind(objects.into_iter().collect::<Vec<_>>())
        .fetch_all(pool)
        .await
        .map_err(db("activity files"))?;
        items.extend(objects.iter().filter_map(|o| o.item_id));
        sources.extend(objects.iter().map(|o| o.source_id));
        let items: Vec<ItemRow> = sqlx::query_as(
            "SELECT mi.id, mi.title, mi.item_kind, mi.library_id,
                    COALESCE(mi.poster_artifact_id, p.poster_artifact_id, gp.poster_artifact_id) AS artwork,
                    p.title AS parent_title, gp.title AS grandparent_title
             FROM media_items mi
             LEFT JOIN media_items p ON p.id = mi.parent_id
             LEFT JOIN media_items gp ON gp.id = p.parent_id
             WHERE mi.id = ANY($1)",
        )
        .bind(items.into_iter().collect::<Vec<_>>())
        .fetch_all(pool)
        .await
        .map_err(db("activity items"))?;
        let sources: Vec<SourceRow> = sqlx::query_as(
            "SELECT s.id, s.name, s.root_path_or_prefix,
                    (SELECT ls.library_id FROM library_sources ls WHERE ls.source_id = s.id
                     ORDER BY ls.priority LIMIT 1) AS library_id
             FROM sources s WHERE s.id = ANY($1)",
        )
        .bind(sources.into_iter().collect::<Vec<_>>())
        .fetch_all(pool)
        .await
        .map_err(db("activity storage"))?;
        let libraries: Vec<(Uuid, String)> = sqlx::query_as("SELECT id, name FROM libraries")
            .fetch_all(pool)
            .await
            .map_err(db("activity libraries"))?;
        Ok(Self {
            objects: objects.into_iter().map(|o| (o.id, o)).collect(),
            items: items.into_iter().map(|i| (i.id, i)).collect(),
            sources: sources.into_iter().map(|s| (s.id, s)).collect(),
            libraries: libraries.into_iter().collect(),
        })
    }

    fn library(&self, id: Option<Uuid>) -> (Option<Uuid>, Option<String>) {
        (id, id.and_then(|id| self.libraries.get(&id).cloned()))
    }

    fn item_target(&self, item: &ItemRow) -> ActivityTargetDto {
        let parents: Vec<&str> = [&item.parent_title, &item.grandparent_title]
            .into_iter()
            .flatten()
            .map(String::as_str)
            .collect();
        let (library_id, library_name) = self.library(Some(item.library_id));
        ActivityTargetDto {
            name: item.title.clone(),
            detail: (!parents.is_empty()).then(|| parents.join(" · ")),
            item_id: Some(item.id),
            item_kind: Some(parse_item_kind(&item.item_kind)),
            artwork_artifact_id: item.artwork,
            library_id,
            library_name,
        }
    }

    fn for_job(&self, r: &Row) -> Option<ActivityTargetDto> {
        if let Some(object) =
            payload_uuid(r, "source_object_id").and_then(|id| self.objects.get(&id))
        {
            let folder = object
                .relative_path
                .rsplit_once('/')
                .map(|(dir, _)| dir.to_string());
            let source_library = self
                .sources
                .get(&object.source_id)
                .and_then(|s| s.library_id);
            return Some(match object.item_id.and_then(|id| self.items.get(&id)) {
                // Named by what it was filed as; the file name says little once it's identified.
                Some(item) => ActivityTargetDto {
                    detail: self.item_target(item).detail.or(folder),
                    ..self.item_target(item)
                },
                None => {
                    let (library_id, library_name) = self.library(source_library);
                    ActivityTargetDto {
                        name: object.filename.clone(),
                        detail: folder,
                        item_id: None,
                        item_kind: None,
                        artwork_artifact_id: None,
                        library_id,
                        library_name,
                    }
                }
            });
        }
        if let Some(item) = payload_uuid(r, "item_id").and_then(|id| self.items.get(&id)) {
            return Some(self.item_target(item));
        }
        if let Some(source) = payload_uuid(r, "source_id").and_then(|id| self.sources.get(&id)) {
            let (library_id, library_name) = self.library(source.library_id);
            return Some(ActivityTargetDto {
                name: source.name.clone(),
                detail: Some(source.root_path_or_prefix.clone()),
                item_id: None,
                item_kind: None,
                artwork_artifact_id: None,
                library_id,
                library_name,
            });
        }
        let library = payload_uuid(r, "library_id")?;
        let (library_id, library_name) = self.library(Some(library));
        Some(ActivityTargetDto {
            name: library_name.clone()?,
            detail: None,
            item_id: None,
            item_kind: None,
            artwork_artifact_id: None,
            library_id,
            library_name,
        })
    }
}

/// `POST /api/v1/admin/jobs/{id}/retry`: runs a failed job again, with its attempts reset.
pub async fn retry_job(
    State(state): State<WorkerState>,
    _admin: AdminUser,
    axum::extract::Path(id): axum::extract::Path<Uuid>,
) -> AppResult<axum::http::StatusCode> {
    let r = sqlx::query(
        "UPDATE jobs SET state = 'queued', attempts = 0, run_after = NOW(), error_message = NULL,
                         started_at = NULL, finished_at = NULL, progress_pct = 0
         WHERE id = $1 AND state = 'failed'",
    )
    .bind(id)
    .execute(state.db.pool())
    .await
    .map_err(db("retry job"))?;
    if r.rows_affected() == 0 {
        return Err(PrismError::NotFound("no failed job with that id".into()).into());
    }
    state.activity.touch();
    Ok(axum::http::StatusCode::NO_CONTENT)
}
