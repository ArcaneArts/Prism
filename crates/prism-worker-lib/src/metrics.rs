//! Prometheus metrics at `GET /metrics`.
//!
//! Off by default. An admin turns them on in Settings, which mints a scrape token (only its
//! BLAKE3 hash is stored in `worker_config.metrics_token_hash`); Prometheus sends it as a bearer
//! token. Off: 404. On, without the right token: 401.
//!
//! Counters (requests, latency, bytes served, finished jobs) live in [`Metrics`] on the worker
//! state from start, whether or not scraping is on. Gauges (jobs by state, live transcodes,
//! rooms, DB pool, library storage) are read at scrape time; library storage is cached for a
//! minute because it sums every file.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::extract::{MatchedPath, Request, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::Json;
use prism_core::PrismError;
use prism_protocol::{MetricsSettingsDto, MetricsTokenResponse, UpdateMetricsSettingsRequest};
use prometheus_client::encoding::{text::encode, EncodeLabelSet};
use prometheus_client::metrics::counter::Counter;
use prometheus_client::metrics::family::Family;
use prometheus_client::metrics::gauge::Gauge;
use prometheus_client::metrics::histogram::{exponential_buckets, Histogram};
use prometheus_client::registry::Registry;

use crate::auth::AdminUser;
use crate::error::AppResult;
use crate::state::WorkerState;

pub const METRICS_PATH: &str = "/metrics";

#[derive(Clone, Debug, Hash, PartialEq, Eq, EncodeLabelSet)]
struct HttpLabels {
    method: String,
    route: String,
    status: String,
}

#[derive(Clone, Debug, Hash, PartialEq, Eq, EncodeLabelSet)]
struct RouteLabels {
    method: String,
    route: String,
}

#[derive(Clone, Debug, Hash, PartialEq, Eq, EncodeLabelSet)]
struct BytesLabels {
    kind: String,
    via_relay: String,
}

#[derive(Clone, Debug, Hash, PartialEq, Eq, EncodeLabelSet)]
struct JobLabels {
    job_type: String,
    result: String,
}

#[derive(Clone, Debug, Hash, PartialEq, Eq, EncodeLabelSet)]
struct JobStateLabels {
    job_type: String,
    state: String,
}

#[derive(Clone, Debug, Hash, PartialEq, Eq, EncodeLabelSet)]
struct LibraryLabels {
    library: String,
    library_id: String,
}

#[derive(Clone, Debug, Hash, PartialEq, Eq, EncodeLabelSet)]
struct BuildLabels {
    version: String,
}

/// 5 ms … ~10 s.
fn latency_histogram() -> Histogram {
    Histogram::new(exponential_buckets(0.005, 2.0, 12))
}

type StorageRow = (String, String, i64, i64);

/// The worker's counters. One per worker state, so two workers in one process count apart.
pub struct Metrics {
    requests: Family<HttpLabels, Counter>,
    latency: Family<RouteLabels, Histogram, fn() -> Histogram>,
    bytes: Family<BytesLabels, Counter>,
    jobs_finished: Family<JobLabels, Counter>,
    storage: Mutex<Option<(Instant, Vec<StorageRow>)>>,
}

impl Metrics {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            requests: Family::default(),
            latency: Family::new_with_constructor(latency_histogram),
            bytes: Family::default(),
            jobs_finished: Family::default(),
            storage: Mutex::new(None),
        })
    }

    /// Bytes sent to a client (the traffic meter calls this as bodies go out).
    pub fn record_bytes(&self, kind: &str, via_relay: bool, bytes: u64) {
        if bytes == 0 {
            return;
        }
        self.bytes
            .get_or_create(&BytesLabels {
                kind: kind.to_string(),
                via_relay: via_relay.to_string(),
            })
            .inc_by(bytes);
    }

    /// A background job's outcome: `succeeded`, `failed`, `retry`, `requeued` or `cloud`.
    pub fn record_job(&self, job_type: &str, result: &str) {
        self.jobs_finished
            .get_or_create(&JobLabels {
                job_type: job_type.to_string(),
                result: result.to_string(),
            })
            .inc();
    }

    fn record_request(&self, method: String, route: String, status: u16, secs: f64) {
        self.latency
            .get_or_create(&RouteLabels {
                method: method.clone(),
                route: route.clone(),
            })
            .observe(secs);
        self.requests
            .get_or_create(&HttpLabels {
                method,
                route,
                status: status.to_string(),
            })
            .inc();
    }
}

/// Route layer: request count and latency per route template (`/api/v1/items/{id}`, never the
/// raw path, so ids don't multiply the series).
pub async fn track(State(state): State<WorkerState>, req: Request, next: Next) -> Response {
    let route = req
        .extensions()
        .get::<MatchedPath>()
        .map(|p| p.as_str().to_string())
        .unwrap_or_else(|| "unmatched".into());
    let method = req.method().as_str().to_string();
    let started = Instant::now();
    let resp = next.run(req).await;
    state.metrics.record_request(
        method,
        route,
        resp.status().as_u16(),
        started.elapsed().as_secs_f64(),
    );
    resp
}

fn bearer(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(header::AUTHORIZATION)?
        .to_str()
        .ok()?
        .strip_prefix("Bearer ")
        .map(str::trim)
}

async fn stored_token_hash(state: &WorkerState) -> Result<Option<Vec<u8>>, sqlx::Error> {
    sqlx::query_scalar::<_, Option<Vec<u8>>>("SELECT metrics_token_hash FROM worker_config LIMIT 1")
        .fetch_optional(state.db.pool())
        .await
        .map(Option::flatten)
}

/// `GET /metrics`.
pub async fn scrape(State(state): State<WorkerState>, headers: HeaderMap) -> Response {
    let stored = match stored_token_hash(&state).await {
        Ok(v) => v,
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    };
    let Some(stored) = stored else {
        return (
            StatusCode::NOT_FOUND,
            "Metrics are off. An admin can turn them on in Settings > Server.\n",
        )
            .into_response();
    };
    let ok = bearer(&headers).is_some_and(|t| {
        use subtle::ConstantTimeEq;
        prism_crypto::hash_token(t).ct_eq(&stored).into()
    });
    if !ok {
        return (
            StatusCode::UNAUTHORIZED,
            [(header::WWW_AUTHENTICATE, "Bearer")],
            "A valid scrape token is required.\n",
        )
            .into_response();
    }
    match render(&state).await {
        Ok(body) => (
            [(
                header::CONTENT_TYPE,
                "application/openmetrics-text; version=1.0.0; charset=utf-8",
            )],
            body,
        )
            .into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e).into_response(),
    }
}

async fn render(state: &WorkerState) -> Result<String, String> {
    let m = &state.metrics;
    let mut reg = Registry::with_prefix("prism");
    reg.register(
        "http_requests",
        "HTTP requests by route template and status",
        m.requests.clone(),
    );
    reg.register(
        "http_request_duration_seconds",
        "HTTP request latency by route template",
        m.latency.clone(),
    );
    reg.register(
        "bytes_served",
        "Bytes sent to clients by kind (stream, download, transcode, artwork) and whether they went through the relay",
        m.bytes.clone(),
    );
    reg.register(
        "jobs_finished",
        "Background jobs finished, by type and result",
        m.jobs_finished.clone(),
    );

    let build = Family::<BuildLabels, Gauge>::default();
    build
        .get_or_create(&BuildLabels {
            version: env!("CARGO_PKG_VERSION").to_string(),
        })
        .set(1);
    reg.register("build_info", "Worker build", build);

    let pool = state.db.pool();
    let jobs = Family::<JobStateLabels, Gauge>::default();
    let queued = Gauge::<i64>::default();
    let rows: Vec<(String, String, i64)> = sqlx::query_as(
        "SELECT job_type, state, count(*) FROM jobs \
         WHERE state IN ('queued', 'running', 'failed') GROUP BY 1, 2",
    )
    .fetch_all(pool)
    .await
    .map_err(|e| e.to_string())?;
    for (job_type, st, n) in rows {
        if st == "queued" {
            queued.inc_by(n);
        }
        jobs.get_or_create(&JobStateLabels {
            job_type,
            state: st,
        })
        .set(n);
    }
    reg.register(
        "jobs",
        "Background jobs queued, running or failed, by type",
        jobs,
    );
    reg.register("job_queue_depth", "Jobs waiting to run", queued);

    let transcodes = Gauge::<i64>::default();
    transcodes.set(state.transcoder.active_sessions().await.len() as i64);
    reg.register("transcodes_active", "Live transcode sessions", transcodes);

    let rooms = Gauge::<i64>::default();
    rooms.set(state.watch_parties.loaded_rooms().await.len() as i64);
    reg.register(
        "watch_party_rooms",
        "Watch Together rooms open on this worker",
        rooms,
    );

    let pool_size = Gauge::<i64>::default();
    pool_size.set(pool.size() as i64);
    let pool_idle = Gauge::<i64>::default();
    pool_idle.set(pool.num_idle() as i64);
    reg.register(
        "db_pool_connections",
        "Open database connections",
        pool_size,
    );
    reg.register(
        "db_pool_idle_connections",
        "Idle database connections",
        pool_idle,
    );

    let bytes = Family::<LibraryLabels, Gauge>::default();
    let files = Family::<LibraryLabels, Gauge>::default();
    for (name, id, total, count) in library_storage(state).await? {
        let l = LibraryLabels {
            library: name,
            library_id: id,
        };
        bytes.get_or_create(&l).set(total);
        files.get_or_create(&l).set(count);
    }
    reg.register("library_bytes", "Bytes stored per library", bytes);
    reg.register("library_files", "Files per library", files);

    let mut out = String::new();
    encode(&mut out, &reg).map_err(|e| e.to_string())?;
    Ok(out)
}

async fn library_storage(state: &WorkerState) -> Result<Vec<StorageRow>, String> {
    let cache = &state.metrics.storage;
    if let Some((at, rows)) = cache.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        if at.elapsed() < Duration::from_secs(60) {
            return Ok(rows.clone());
        }
    }
    let pool = state.db.pool();
    let libs = prism_db::repos::storage::list_all_libraries(pool)
        .await
        .map_err(|e| e.to_string())?;
    let sources = prism_db::repos::storage::library_source_stats(pool)
        .await
        .map_err(|e| e.to_string())?;
    let rows: Vec<StorageRow> = libs
        .iter()
        .map(|l| {
            let (bytes, files) = sources
                .iter()
                .filter(|s| s.library_id == l.id)
                .fold((0i64, 0i64), |(b, f), s| {
                    (b + s.total_bytes, f + s.file_count)
                });
            (l.name.clone(), l.id.to_string(), bytes, files)
        })
        .collect();
    *cache.lock().unwrap_or_else(|e| e.into_inner()) = Some((Instant::now(), rows.clone()));
    Ok(rows)
}

// ---- Admin settings ----------------------------------------------------------------------------

async fn set_token_hash(state: &WorkerState, hash: Option<Vec<u8>>) -> AppResult<()> {
    sqlx::query("UPDATE worker_config SET metrics_token_hash = $1")
        .bind(hash)
        .execute(state.db.pool())
        .await
        .map_err(|e| PrismError::Database(e.to_string()))?;
    Ok(())
}

async fn enabled(state: &WorkerState) -> AppResult<bool> {
    Ok(stored_token_hash(state)
        .await
        .map_err(|e| PrismError::Database(e.to_string()))?
        .is_some())
}

/// Mints a token and stores its hash; the token itself is only ever in this response.
async fn mint(state: &WorkerState) -> AppResult<Json<MetricsTokenResponse>> {
    let token = prism_crypto::generate_opaque_token();
    set_token_hash(state, Some(prism_crypto::hash_token(&token))).await?;
    Ok(Json(MetricsTokenResponse {
        enabled: true,
        path: METRICS_PATH.into(),
        token: Some(token),
    }))
}

/// `GET /api/v1/admin/settings/metrics`.
pub async fn get_settings(
    State(state): State<WorkerState>,
    _admin: AdminUser,
) -> AppResult<Json<MetricsSettingsDto>> {
    Ok(Json(MetricsSettingsDto {
        enabled: enabled(&state).await?,
        path: METRICS_PATH.into(),
    }))
}

/// `PUT /api/v1/admin/settings/metrics`: turning on mints a token (shown once); turning on
/// again keeps the current one; turning off forgets it.
pub async fn update_settings(
    State(state): State<WorkerState>,
    _admin: AdminUser,
    Json(req): Json<UpdateMetricsSettingsRequest>,
) -> AppResult<Json<MetricsTokenResponse>> {
    let on = enabled(&state).await?;
    match (req.enabled, on) {
        (true, false) => mint(&state).await,
        (false, true) => {
            set_token_hash(&state, None).await?;
            Ok(Json(MetricsTokenResponse {
                enabled: false,
                path: METRICS_PATH.into(),
                token: None,
            }))
        }
        (want, _) => Ok(Json(MetricsTokenResponse {
            enabled: want,
            path: METRICS_PATH.into(),
            token: None,
        })),
    }
}

/// `POST /api/v1/admin/settings/metrics/token`: a new token; the old one stops working.
pub async fn rotate_token(
    State(state): State<WorkerState>,
    _admin: AdminUser,
) -> AppResult<Json<MetricsTokenResponse>> {
    mint(&state).await
}
