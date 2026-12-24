use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use prism_core::{Platform, PrismError};
use prism_crypto::{hash_password, sign_access_jwt, verify_password};
use prism_db::repos::{
    profiles::ProfileScope, sessions as sessions_repo, users as users_repo, worker as worker_repo,
};
use prism_protocol::{
    AuthResponse, BootstrapRequest, CompanionSessionRequest, LoginRequest, RefreshRequest,
    RelayLinkageBundle, ServerInfoResponse, UserDto,
};

use crate::auth::AuthUser;
use crate::error::AppResult;
use crate::state::WorkerState;

/// How long an access token lasts: 15 minutes, or `PRISM_ACCESS_TOKEN_TTL_SECS` (at least 10 s;
/// tests use a short one to watch clients refresh during playback).
pub(crate) fn access_token_ttl_secs() -> i64 {
    std::env::var("PRISM_ACCESS_TOKEN_TTL_SECS")
        .ok()
        .and_then(|value| value.trim().parse::<i64>().ok())
        .filter(|seconds| (10..=15 * 60).contains(seconds))
        .unwrap_or(15 * 60)
}
pub(crate) const REFRESH_TOKEN_TTL_DAYS: i64 = 30;

pub fn user_row_to_dto(u: &users_repo::UserRow) -> UserDto {
    UserDto {
        id: u.id,
        username: u.username.clone(),
        display_name: u.display_name.clone(),
        is_admin: u.is_admin,
        is_owner: u.is_owner,
        is_disabled: u.is_disabled,
        max_bitrate_bps: u.max_bitrate_bps,
        content_rating_limit: u.content_rating_limit.clone(),
        avatar_artifact_id: u.avatar_artifact_id,
        color: u.color.clone(),
        created_at: u.created_at,
        last_seen_at: None,
        watching: None,
    }
}

pub async fn get_info(State(state): State<WorkerState>) -> AppResult<Json<ServerInfoResponse>> {
    let cfg = worker_repo::get_worker_config(state.db.pool())
        .await?
        .ok_or_else(|| PrismError::Internal("worker_config missing".into()))?;
    let user_count = users_repo::count_users(state.db.pool()).await?;
    let secrets = state.load_provider_secrets().await.unwrap_or_default();

    let (relay_enabled, relay_url) = cfg
        .relay_config
        .as_ref()
        .map(|v| {
            let enabled = v.get("enabled").and_then(|b| b.as_bool()).unwrap_or(false);
            let url = v
                .get("relay_url")
                .and_then(|s| s.as_str())
                .map(ToString::to_string);
            (enabled, url)
        })
        .unwrap_or((false, None));

    Ok(Json(ServerInfoResponse {
        worker_id: cfg.worker_id,
        display_name: cfg.display_name,
        version: env!("CARGO_PKG_VERSION").to_string(),
        initialized: user_count > 0,
        supports_audio_channel_limit: true,
        supports_hdr_tone_mapping: true,
        relay_enabled,
        relay_url,
        tmdb_configured: secrets
            .tmdb_api_key
            .as_deref()
            .is_some_and(|k| !k.is_empty()),
    }))
}

pub async fn bootstrap(
    State(state): State<WorkerState>,
    Json(req): Json<BootstrapRequest>,
) -> AppResult<(StatusCode, Json<AuthResponse>)> {
    if users_repo::count_users(state.db.pool()).await? > 0 {
        return Err(PrismError::Conflict("worker is already initialized".into()).into());
    }
    if let Some(expected_tok) = &state.setup_token {
        if req.setup_token.as_deref() != Some(expected_tok.as_str()) {
            return Err(PrismError::Forbidden("invalid setup_token".into()).into());
        }
    }
    if let Some(name) = req.worker_display_name.as_deref() {
        if !name.trim().is_empty() {
            worker_repo::update_display_name(state.db.pool(), name.trim()).await?;
        }
    }

    let pw_hash = hash_password(&req.password)?;
    let user = users_repo::create_user(
        state.db.pool(),
        &req.username,
        &req.display_name,
        &pw_hash,
        true,
        true,
        None,
        None,
    )
    .await?;

    let created = sessions_repo::create_session(
        state.db.pool(),
        ProfileScope::main(user.id),
        "bootstrap",
        "Bootstrap Client",
        Platform::Web,
        None,
        REFRESH_TOKEN_TTL_DAYS,
    )
    .await?;

    let access_token = sign_access_jwt(
        &state.identity,
        user.id,
        created.session.id,
        user.is_admin,
        user.is_owner,
        access_token_ttl_secs(),
    )?;

    let relay_linkage = build_relay_linkage(
        &state,
        &created.relay_linkage.key_id,
        &created.relay_linkage.linkage_key,
    )
    .await;

    Ok((
        StatusCode::CREATED,
        Json(AuthResponse {
            access_token,
            refresh_token: created.refresh_token,
            expires_in_secs: access_token_ttl_secs() as u64,
            user: user_row_to_dto(&user),
            relay_linkage,
        }),
    ))
}

pub async fn login(
    State(state): State<WorkerState>,
    Json(req): Json<LoginRequest>,
) -> AppResult<Json<AuthResponse>> {
    let user = users_repo::get_user_by_username(state.db.pool(), &req.username)
        .await?
        .ok_or_else(|| PrismError::Unauthorized("invalid username or password".into()))?;
    if user.is_disabled {
        return Err(PrismError::Forbidden("account is disabled".into()).into());
    }
    if !verify_password(&req.password, &user.password_hash)? {
        return Err(PrismError::Unauthorized("invalid username or password".into()).into());
    }

    let created = sessions_repo::create_session(
        state.db.pool(),
        ProfileScope::main(user.id),
        &req.device_id,
        &req.device_name,
        req.platform,
        None,
        REFRESH_TOKEN_TTL_DAYS,
    )
    .await?;

    let access_token = sign_access_jwt(
        &state.identity,
        user.id,
        created.session.id,
        user.is_admin,
        user.is_owner,
        access_token_ttl_secs(),
    )?;

    let relay_linkage = build_relay_linkage(
        &state,
        &created.relay_linkage.key_id,
        &created.relay_linkage.linkage_key,
    )
    .await;

    Ok(Json(AuthResponse {
        access_token,
        refresh_token: created.refresh_token,
        expires_in_secs: access_token_ttl_secs() as u64,
        user: user_row_to_dto(&user),
        relay_linkage,
    }))
}

pub async fn refresh(
    State(state): State<WorkerState>,
    Json(req): Json<RefreshRequest>,
) -> AppResult<Json<AuthResponse>> {
    let (new_session, new_refresh_token) = sessions_repo::rotate_refresh_token(
        state.db.pool(),
        &req.refresh_token,
        REFRESH_TOKEN_TTL_DAYS,
    )
    .await?;

    let user = users_repo::get_user_by_id(state.db.pool(), new_session.user_id)
        .await?
        .ok_or_else(|| PrismError::Unauthorized("user not found".into()))?;
    if user.is_disabled {
        return Err(PrismError::Forbidden("account is disabled".into()).into());
    }

    let access_token = sign_access_jwt(
        &state.identity,
        user.id,
        new_session.id,
        user.is_admin,
        user.is_owner,
        access_token_ttl_secs(),
    )?;

    Ok(Json(AuthResponse {
        access_token,
        refresh_token: new_refresh_token,
        expires_in_secs: access_token_ttl_secs() as u64,
        user: user_row_to_dto(&user),
        relay_linkage: None,
    }))
}

/// `POST /api/v1/auth/companion`: a new session family for the caller's user and active profile.
/// Refresh tokens rotate and a replayed one revokes its family, so a native component that runs
/// without the app (car playback) can't share the app's token; it gets its own, which signs out
/// on its own and shows up in the session list under its device name.
pub async fn companion(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Json(req): Json<CompanionSessionRequest>,
) -> AppResult<Json<AuthResponse>> {
    let device_id = req.device_id.trim();
    let device_name = req.device_name.trim();
    if device_id.is_empty() || device_id.len() > 128 {
        return Err(PrismError::BadRequest("device_id must be 1–128 characters".into()).into());
    }
    if device_name.is_empty() || device_name.len() > 128 {
        return Err(PrismError::BadRequest("device_name must be 1–128 characters".into()).into());
    }
    let created = sessions_repo::create_session(
        state.db.pool(),
        auth.scope(&state).await?,
        device_id,
        device_name,
        req.platform,
        None,
        REFRESH_TOKEN_TTL_DAYS,
    )
    .await?;
    let access_token = sign_access_jwt(
        &state.identity,
        auth.user.id,
        created.session.id,
        auth.user.is_admin,
        auth.user.is_owner,
        access_token_ttl_secs(),
    )?;
    Ok(Json(AuthResponse {
        access_token,
        refresh_token: created.refresh_token,
        expires_in_secs: access_token_ttl_secs() as u64,
        user: user_row_to_dto(&auth.user),
        relay_linkage: None,
    }))
}

pub async fn logout(State(state): State<WorkerState>, auth: AuthUser) -> AppResult<StatusCode> {
    sessions_repo::revoke_session_by_id(state.db.pool(), auth.session_id).await?;
    state.relay_changed.notify_one();
    Ok(StatusCode::NO_CONTENT)
}

pub async fn me(auth: AuthUser) -> Json<UserDto> {
    Json(user_row_to_dto(&auth.user))
}

pub(crate) async fn build_relay_linkage(
    state: &WorkerState,
    key_id: &str,
    linkage_key: &str,
) -> Option<RelayLinkageBundle> {
    let cfg = worker_repo::get_worker_config(state.db.pool())
        .await
        .ok()??;
    let relay_val = cfg.relay_config?;
    let enabled = relay_val
        .get("enabled")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let relay_url = relay_val.get("relay_url").and_then(|v| v.as_str())?;
    if !enabled || relay_url.is_empty() {
        return None;
    }
    state.relay_changed.notify_one();
    Some(RelayLinkageBundle {
        key_id: key_id.to_string(),
        linkage_key: linkage_key.to_string(),
        relay_url: relay_url.to_string(),
        worker_id: cfg.worker_id,
    })
}
