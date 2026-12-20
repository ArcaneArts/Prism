//! RFC 8628-style device-code sign-in for TVs and other keyboard-less clients.
//!
//! 1. TV calls `POST /api/v1/auth/device/start` -> receives `device_code` (kept secret on the TV;
//!    only its BLAKE3 hash is stored), `user_code` (`KJ4M-T7QX`), `verification_url` and
//!    `verification_url_complete` (for QR codes, rendered via `GET /api/v1/auth/device/qr?data=...`).
//!    Starts are rate-limited per IP (`MAX_STARTS_PER_MINUTE`).
//! 2. Signed-in user inspects the code via `GET /api/v1/auth/device/lookup?code=...` and approves
//!    or denies via `POST /api/v1/auth/device/approve` (optionally pinning the TV session to a
//!    kids/sub-profile).
//! 3. TV polls `POST /api/v1/auth/device/token`: answers `pending`, `slow_down` (when polling
//!    faster than `MIN_POLL_GAP_MS`), `denied`, `expired`, or `approved` (with `AuthResponse` once,
//!    marking the code consumed).

use axum::Json;
use axum::body::Body;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::Response;
use chrono::{Duration as ChronoDuration, Utc};
use prism_core::{Platform, PrismError};
use prism_crypto::sign_access_jwt;
use prism_db::repos::{
    device_auth as repo, profiles as profiles_repo, sessions as sessions_repo, users as users_repo,
};
use prism_protocol::{
    AuthResponse, DeviceCodeApproveRequest, DeviceCodeLookupResponse, DeviceCodePollRequest,
    DeviceCodePollResponse, DeviceCodeStartRequest, DeviceCodeStartResponse, DeviceCodeStatus,
};
use qrcode::QrCode;
use qrcode::render::svg;
use serde::Deserialize;
use uuid::Uuid;

use crate::auth::AuthUser;
use crate::error::AppResult;
use crate::routes::info_auth::{
    ACCESS_TOKEN_TTL_SECS, REFRESH_TOKEN_TTL_DAYS, build_relay_linkage, user_row_to_dto,
};
use crate::state::WorkerState;

const CODE_TTL_SECS: i64 = 10 * 60;
const POLL_INTERVAL_SECS: u64 = 2;
const MIN_POLL_GAP_MS: i64 = 800;
const MAX_STARTS_PER_MINUTE: i64 = 15;
const ALPHABET: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";

fn request_origin(headers: &HeaderMap, state: &WorkerState) -> String {
    let proto = headers
        .get("x-forwarded-proto")
        .and_then(|v| v.to_str().ok())
        .filter(|s| *s == "http" || *s == "https")
        .unwrap_or("http");
    let host = headers
        .get("x-forwarded-host")
        .or_else(|| headers.get(header::HOST))
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    match host {
        Some(h) => format!("{proto}://{h}"),
        None => format!("http://{}", state.config.bind_addr),
    }
}

fn extract_client_ip(headers: &HeaderMap) -> String {
    headers
        .get("x-forwarded-for")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.split(',').next())
        .or_else(|| headers.get("x-real-ip").and_then(|v| v.to_str().ok()))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("local")
        .to_string()
}

fn generate_user_code() -> String {
    let seed = prism_crypto::generate_opaque_token();
    let hash = blake3::hash(seed.as_bytes());
    let b = hash.as_bytes();
    let mut out = String::with_capacity(9);
    for (idx, byte) in b.iter().take(8).enumerate() {
        if idx == 4 {
            out.push('-');
        }
        out.push(ALPHABET[(byte & 31) as usize] as char);
    }
    out
}

/// Normalizes user input (`kj4m t7qx` / `KJ4MT7QX`) to `KJ4M-T7QX`.
pub fn normalize_user_code(raw: &str) -> Result<String, PrismError> {
    let cleaned: String = raw
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_uppercase())
        .collect();
    if cleaned.len() != 8 {
        return Err(PrismError::BadRequest(
            "code must be 8 letters and numbers".into(),
        ));
    }
    Ok(format!("{}-{}", &cleaned[..4], &cleaned[4..]))
}

fn map_platform(raw: &str) -> Platform {
    match raw.trim().to_ascii_lowercase().as_str() {
        "desktop" => Platform::Desktop,
        "ios" => Platform::Ios,
        "android" => Platform::Android,
        "web" => Platform::Web,
        _ => Platform::Tv,
    }
}

/// `POST /api/v1/auth/device/start`.
pub async fn start(
    State(state): State<WorkerState>,
    headers: HeaderMap,
    Json(req): Json<DeviceCodeStartRequest>,
) -> AppResult<(StatusCode, Json<DeviceCodeStartResponse>)> {
    if req.device_id.trim().is_empty() || req.device_id.len() > 128 {
        return Err(PrismError::BadRequest("device_id must be 1–128 chars".into()).into());
    }
    let device_name = if req.device_name.trim().is_empty() {
        "Prism TV"
    } else {
        req.device_name.trim()
    };
    let platform = if req.platform.trim().is_empty() {
        "tv"
    } else {
        req.platform.trim()
    };
    let ip = extract_client_ip(&headers);
    let pool = state.db.pool();

    let recent = repo::count_recent_starts_by_ip(pool, &ip, 60).await?;
    if recent >= MAX_STARTS_PER_MINUTE {
        return Err(PrismError::RateLimited(
            "too many device sign-in attempts; wait a minute and try again".into(),
        )
        .into());
    }

    let device_code = prism_crypto::generate_opaque_token();
    let device_code_hash = prism_crypto::hash_token(&device_code);
    let expires_at = Utc::now() + ChronoDuration::seconds(CODE_TTL_SECS);

    let mut user_code = String::new();
    for attempt in 0..5 {
        let candidate = generate_user_code();
        let res = repo::insert_device_code(
            pool,
            Uuid::now_v7(),
            &device_code_hash,
            &candidate,
            req.device_id.trim(),
            device_name,
            platform,
            Some(&ip),
            expires_at,
        )
        .await;
        match res {
            Ok(()) => {
                user_code = candidate;
                break;
            }
            Err(e) if attempt == 4 => return Err(e.into()),
            Err(_) => continue,
        }
    }

    let origin = request_origin(&headers, &state);
    Ok((
        StatusCode::CREATED,
        Json(DeviceCodeStartResponse {
            device_code,
            verification_url: format!("{origin}/?link=1"),
            verification_url_complete: format!("{origin}/?link_code={user_code}"),
            user_code,
            expires_in_secs: CODE_TTL_SECS as u64,
            interval_secs: POLL_INTERVAL_SECS,
        }),
    ))
}

/// `POST /api/v1/auth/device/token`: polled by the TV with its secret `device_code`.
pub async fn poll_token(
    State(state): State<WorkerState>,
    Json(req): Json<DeviceCodePollRequest>,
) -> AppResult<Json<DeviceCodePollResponse>> {
    let pool = state.db.pool();
    let hash = prism_crypto::hash_token(req.device_code.trim());
    let Some(row) = repo::get_by_device_code_hash(pool, &hash).await? else {
        return Ok(Json(DeviceCodePollResponse {
            status: DeviceCodeStatus::Expired,
            auth: None,
        }));
    };

    let now = Utc::now();
    if row.consumed_at.is_some() || row.expires_at <= now {
        return Ok(Json(DeviceCodePollResponse {
            status: DeviceCodeStatus::Expired,
            auth: None,
        }));
    }

    if let Some(last) = row.last_polled_at {
        if (now - last).num_milliseconds() < MIN_POLL_GAP_MS {
            repo::touch_polled_at(pool, row.id).await?;
            return Ok(Json(DeviceCodePollResponse {
                status: DeviceCodeStatus::SlowDown,
                auth: None,
            }));
        }
    }

    if row.denied_at.is_some() {
        let _ = repo::mark_consumed(pool, row.id).await?;
        return Ok(Json(DeviceCodePollResponse {
            status: DeviceCodeStatus::Denied,
            auth: None,
        }));
    }

    let Some(user_id) = row.approved_by else {
        repo::touch_polled_at(pool, row.id).await?;
        return Ok(Json(DeviceCodePollResponse {
            status: DeviceCodeStatus::Pending,
            auth: None,
        }));
    };

    if !repo::mark_consumed(pool, row.id).await? {
        return Ok(Json(DeviceCodePollResponse {
            status: DeviceCodeStatus::Expired,
            auth: None,
        }));
    }

    let user = users_repo::get_user_by_id(pool, user_id)
        .await?
        .ok_or_else(|| PrismError::Unauthorized("approving user not found".into()))?;
    if user.is_disabled {
        return Err(PrismError::Forbidden("account is disabled".into()).into());
    }

    let created = sessions_repo::create_session(
        pool,
        user.id,
        &row.device_id,
        &row.device_name,
        map_platform(&row.platform),
        row.client_ip.as_deref(),
        REFRESH_TOKEN_TTL_DAYS,
    )
    .await?;

    if let Some(profile_id) = row.approved_profile_id {
        if let Some(p) = profiles_repo::get_profile(pool, profile_id).await? {
            if p.user_id == user.id {
                profiles_repo::set_session_family_profile(
                    pool,
                    created.session.id,
                    None,
                    Some(profile_id),
                )
                .await?;
            }
        }
    }

    let access_token = sign_access_jwt(
        &state.identity,
        user.id,
        created.session.id,
        user.is_admin,
        user.is_owner,
        ACCESS_TOKEN_TTL_SECS,
    )?;
    let relay_linkage = build_relay_linkage(
        &state,
        &created.relay_linkage.key_id,
        &created.relay_linkage.linkage_key,
    )
    .await;

    Ok(Json(DeviceCodePollResponse {
        status: DeviceCodeStatus::Approved,
        auth: Some(AuthResponse {
            access_token,
            refresh_token: created.refresh_token,
            expires_in_secs: ACCESS_TOKEN_TTL_SECS as u64,
            user: user_row_to_dto(&user),
            relay_linkage,
        }),
    }))
}

#[derive(Debug, Deserialize)]
pub struct LookupQuery {
    pub code: String,
}

/// `GET /api/v1/auth/device/lookup?code=...`: details of a pending code before approving.
pub async fn lookup(
    State(state): State<WorkerState>,
    _auth: AuthUser,
    Query(q): Query<LookupQuery>,
) -> AppResult<Json<DeviceCodeLookupResponse>> {
    let code = normalize_user_code(&q.code)?;
    let row = repo::lookup_pending_by_user_code(state.db.pool(), &code)
        .await?
        .ok_or_else(|| PrismError::NotFound("code is invalid, expired or already used".into()))?;
    Ok(Json(DeviceCodeLookupResponse {
        user_code: row.user_code,
        device_name: row.device_name,
        platform: row.platform,
        created_at: row.created_at,
        expires_at: row.expires_at,
    }))
}

/// `POST /api/v1/auth/device/approve`: approves or declines a pending TV sign-in code.
pub async fn approve(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Json(req): Json<DeviceCodeApproveRequest>,
) -> AppResult<StatusCode> {
    let code = normalize_user_code(&req.user_code)?;
    let pool = state.db.pool();

    if !req.approve {
        if !repo::deny_by_user_code(pool, &code).await? {
            return Err(
                PrismError::NotFound("code is invalid, expired or already used".into()).into(),
            );
        }
        return Ok(StatusCode::NO_CONTENT);
    }

    let caller_profile = auth.active_profile_id(&state).await?;
    let effective_profile = if let Some(active_pid) = caller_profile {
        if req.profile_id.is_some() && req.profile_id != Some(active_pid) {
            return Err(PrismError::Forbidden(
                "a sub-profile can only sign a device into its own profile".into(),
            )
            .into());
        }
        Some(active_pid)
    } else if let Some(pid) = req.profile_id {
        let p = profiles_repo::get_profile(pool, pid)
            .await?
            .filter(|p| p.user_id == auth.user.id)
            .ok_or_else(|| PrismError::NotFound("profile not found".into()))?;
        Some(p.id)
    } else {
        None
    };

    if !repo::approve_by_user_code(pool, &code, auth.user.id, effective_profile).await? {
        return Err(PrismError::NotFound("code is invalid, expired or already used".into()).into());
    }
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Deserialize)]
pub struct QrQuery {
    pub data: String,
}

/// `GET /api/v1/auth/device/qr?data=...`: SVG QR code for the TV sign-in screen.
pub async fn qr_svg(Query(q): Query<QrQuery>) -> AppResult<Response> {
    if q.data.is_empty() || q.data.len() > 512 {
        return Err(PrismError::BadRequest("qr data must be 1–512 bytes".into()).into());
    }
    let code = QrCode::new(q.data.as_bytes())
        .map_err(|e| PrismError::BadRequest(format!("qr encode failed: {e}")))?;
    let image = code
        .render::<svg::Color<'_>>()
        .min_dimensions(220, 220)
        .dark_color(svg::Color("#111111"))
        .light_color(svg::Color("#ffffff"))
        .build();
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "image/svg+xml; charset=utf-8")
        .header(header::CACHE_CONTROL, "no-store")
        .body(Body::from(image))
        .map_err(|e| PrismError::Internal(format!("qr response failed: {e}")).into())
}
