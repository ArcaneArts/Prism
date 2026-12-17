//! Accounts beyond the basics: signed-in devices, password changes, sub-profiles, presence and
//! activity. Users manage their own under `/api/v1/me/...`; admins manage anyone's under
//! `/api/v1/admin/users/{id}/...` (every admin route takes `AdminUser`, so non-admins get 403).

use std::collections::HashMap;

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use chrono::{DateTime, Duration, Utc};
use prism_core::PrismError;
use prism_db::repos::playlists as pl_repo;
use prism_db::repos::sessions::{self as sessions_repo, DeviceSessionRow};
use prism_db::repos::users as users_repo;
use prism_protocol::{
    ChangePasswordRequest, ProfileDto, SessionDto, UpsertProfileRequest, UserActivityResponse,
    UserDto, UserStatsDto, UserWatchingDto,
};
use uuid::Uuid;

use crate::auth::{AdminUser, AuthUser};
use crate::error::AppResult;
use crate::routes::info_auth::user_row_to_dto;
use crate::routes::playlists::{history_entries, Viewer};
use crate::routes::profiles;
use crate::state::WorkerState;

/// Stats cover this many days.
const ACTIVITY_DAYS: i64 = 30;
/// Plays an activity page lists.
const ACTIVITY_PLAYS: i64 = 50;
/// A progress heartbeat this recent means the title is still playing.
const WATCHING_WINDOW_SECS: f64 = 120.0;
/// New passwords are at least this long.
pub(crate) const MIN_PASSWORD_LEN: usize = 8;

pub(crate) fn check_new_password(p: &str) -> AppResult<()> {
    if p.chars().count() < MIN_PASSWORD_LEN {
        return Err(PrismError::BadRequest(format!(
            "passwords need at least {MIN_PASSWORD_LEN} characters"
        ))
        .into());
    }
    Ok(())
}

// ---- Presence ---------------------------------------------------------------------------------

/// When each user was last seen and what each is playing right now.
pub(crate) struct Presence {
    seen: HashMap<Uuid, DateTime<Utc>>,
    watching: HashMap<Uuid, UserWatchingDto>,
}

impl Presence {
    pub(crate) async fn load(state: &WorkerState) -> AppResult<Self> {
        let pool = state.db.pool();
        let seen = sessions_repo::last_seen_by_user(pool)
            .await?
            .into_iter()
            .collect();
        let rows: Vec<(Uuid, Uuid, String, String, DateTime<Utc>)> = sqlx::query_as(
            "SELECT DISTINCT ON (pp.user_id) pp.user_id, pp.item_id, mi.title, mi.item_kind, pp.last_played_at
             FROM playback_progress pp JOIN media_items mi ON mi.id = pp.item_id
             WHERE pp.last_played_at > NOW() - make_interval(secs => $1) AND NOT pp.completed
             ORDER BY pp.user_id, pp.last_played_at DESC",
        )
        .bind(WATCHING_WINDOW_SECS)
        .fetch_all(pool)
        .await
        .map_err(|e| PrismError::Database(format!("watching now: {e}")))?;
        let watching = rows
            .into_iter()
            .map(|(user, item_id, title, item_kind, at)| {
                (
                    user,
                    UserWatchingDto {
                        item_id,
                        title,
                        item_kind,
                        at,
                    },
                )
            })
            .collect();
        Ok(Self { seen, watching })
    }

    pub(crate) fn dto(&self, u: &users_repo::UserRow) -> UserDto {
        let mut dto = user_row_to_dto(u);
        dto.last_seen_at = self.seen.get(&u.id).copied();
        dto.watching = self.watching.get(&u.id).cloned();
        dto
    }
}

async fn target_user(state: &WorkerState, id: Uuid) -> AppResult<users_repo::UserRow> {
    users_repo::get_user_by_id(state.db.pool(), id)
        .await?
        .ok_or_else(|| PrismError::NotFound("user not found".into()).into())
}

/// `GET /api/v1/admin/users/{id}`.
pub async fn get_user(
    State(state): State<WorkerState>,
    _admin: AdminUser,
    Path(user_id): Path<Uuid>,
) -> AppResult<Json<UserDto>> {
    let user = target_user(&state, user_id).await?;
    Ok(Json(Presence::load(&state).await?.dto(&user)))
}

// ---- Devices ----------------------------------------------------------------------------------

fn device_dto(r: DeviceSessionRow, current: Option<Uuid>) -> SessionDto {
    SessionDto {
        current: Some(r.family_id) == current,
        id: r.family_id,
        device_id: r.device_id,
        device_name: r.device_name,
        platform: r.platform,
        ip_addr: r.ip_addr,
        signed_in_at: r.signed_in_at,
        last_seen_at: r.last_seen_at,
        profile_name: r.profile_name,
    }
}

async fn devices(
    state: &WorkerState,
    user_id: Uuid,
    current_session: Option<Uuid>,
) -> AppResult<Vec<SessionDto>> {
    let pool = state.db.pool();
    let current = match current_session {
        Some(s) => sessions_repo::family_of(pool, s).await?,
        None => None,
    };
    Ok(sessions_repo::list_devices(pool, user_id)
        .await?
        .into_iter()
        .map(|r| device_dto(r, current))
        .collect())
}

async fn revoke_device(state: &WorkerState, user_id: Uuid, family_id: Uuid) -> AppResult<()> {
    if !sessions_repo::revoke_user_family(state.db.pool(), user_id, family_id).await? {
        return Err(PrismError::NotFound("session not found".into()).into());
    }
    Ok(())
}

/// `GET /api/v1/me/sessions`: the devices you're signed in on.
pub async fn my_sessions(
    State(state): State<WorkerState>,
    auth: AuthUser,
) -> AppResult<Json<Vec<SessionDto>>> {
    Ok(Json(
        devices(&state, auth.user.id, Some(auth.session_id)).await?,
    ))
}

/// `DELETE /api/v1/me/sessions/{session_id}`: signs one of your devices out.
pub async fn revoke_my_session(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path(family_id): Path<Uuid>,
) -> AppResult<StatusCode> {
    require_main_profile(&state, &auth).await?;
    revoke_device(&state, auth.user.id, family_id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `GET /api/v1/admin/users/{id}/sessions`.
pub async fn user_sessions(
    State(state): State<WorkerState>,
    admin: AdminUser,
    Path(user_id): Path<Uuid>,
) -> AppResult<Json<Vec<SessionDto>>> {
    target_user(&state, user_id).await?;
    let current = (user_id == admin.0.user.id).then_some(admin.0.session_id);
    Ok(Json(devices(&state, user_id, current).await?))
}

/// `DELETE /api/v1/admin/users/{id}/sessions/{session_id}`.
pub async fn revoke_user_session(
    State(state): State<WorkerState>,
    _admin: AdminUser,
    Path((user_id, family_id)): Path<(Uuid, Uuid)>,
) -> AppResult<StatusCode> {
    revoke_device(&state, user_id, family_id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `DELETE /api/v1/admin/users/{id}/sessions`: signs the user out everywhere (except the
/// admin's own device, when they sign themselves out).
pub async fn revoke_all_user_sessions(
    State(state): State<WorkerState>,
    admin: AdminUser,
    Path(user_id): Path<Uuid>,
) -> AppResult<StatusCode> {
    target_user(&state, user_id).await?;
    sign_out_everywhere(&state, user_id, &admin.0).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Signs `user_id` out of every device, keeping the acting user's own device signed in.
pub(crate) async fn sign_out_everywhere(
    state: &WorkerState,
    user_id: Uuid,
    acting: &AuthUser,
) -> AppResult<()> {
    let pool = state.db.pool();
    let keep = if user_id == acting.user.id {
        sessions_repo::family_of(pool, acting.session_id).await?
    } else {
        None
    };
    sessions_repo::revoke_user_sessions(pool, user_id, keep).await?;
    Ok(())
}

// ---- Password ---------------------------------------------------------------------------------

async fn require_main_profile(state: &WorkerState, auth: &AuthUser) -> AppResult<()> {
    if auth.active_profile_id(state).await?.is_some() {
        return Err(PrismError::Forbidden(
            "switch to the account's main profile to manage the account".into(),
        )
        .into());
    }
    Ok(())
}

/// `POST /api/v1/me/password`: changes your password and signs out your other devices.
pub async fn change_my_password(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Json(req): Json<ChangePasswordRequest>,
) -> AppResult<StatusCode> {
    require_main_profile(&state, &auth).await?;
    if !prism_crypto::password::verify_password(&req.current_password, &auth.user.password_hash)? {
        return Err(PrismError::Forbidden("current password is wrong".into()).into());
    }
    check_new_password(&req.new_password)?;
    let hash = prism_crypto::password::hash_password(&req.new_password)?;
    users_repo::update_user(
        state.db.pool(),
        auth.user.id,
        None,
        Some(&hash),
        None,
        None,
        None,
        None,
    )
    .await?;
    sign_out_everywhere(&state, auth.user.id, &auth).await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---- Sub-profiles, managed by an admin ----------------------------------------------------------

/// `GET /api/v1/admin/users/{id}/profiles`.
pub async fn user_profiles(
    State(state): State<WorkerState>,
    _admin: AdminUser,
    Path(user_id): Path<Uuid>,
) -> AppResult<Json<Vec<ProfileDto>>> {
    target_user(&state, user_id).await?;
    Ok(Json(profiles::list_for(&state, user_id).await?))
}

/// `POST /api/v1/admin/users/{id}/profiles`.
pub async fn create_user_profile(
    State(state): State<WorkerState>,
    _admin: AdminUser,
    Path(user_id): Path<Uuid>,
    Json(req): Json<UpsertProfileRequest>,
) -> AppResult<(StatusCode, Json<ProfileDto>)> {
    target_user(&state, user_id).await?;
    Ok((
        StatusCode::CREATED,
        Json(profiles::create_for(&state, user_id, &req).await?),
    ))
}

/// `PUT /api/v1/admin/users/{id}/profiles/{profile_id}`.
pub async fn update_user_profile(
    State(state): State<WorkerState>,
    _admin: AdminUser,
    Path((user_id, profile_id)): Path<(Uuid, Uuid)>,
    Json(req): Json<UpsertProfileRequest>,
) -> AppResult<Json<ProfileDto>> {
    Ok(Json(
        profiles::update_for(&state, user_id, profile_id, &req).await?,
    ))
}

/// `DELETE /api/v1/admin/users/{id}/profiles/{profile_id}`.
pub async fn delete_user_profile(
    State(state): State<WorkerState>,
    _admin: AdminUser,
    Path((user_id, profile_id)): Path<(Uuid, Uuid)>,
) -> AppResult<StatusCode> {
    profiles::delete_for(&state, user_id, profile_id).await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---- Activity ---------------------------------------------------------------------------------

async fn stats(
    state: &WorkerState,
    user_id: Uuid,
    profile: Option<Uuid>,
) -> AppResult<UserStatsDto> {
    let since = Utc::now() - Duration::days(ACTIVITY_DAYS);
    let (plays, watch_ms, listen_ms, pages_read, finished, last_played_at) =
        pl_repo::usage_since(state.db.pool(), user_id, profile, since).await?;
    Ok(UserStatsDto {
        since,
        plays,
        watch_ms,
        listen_ms,
        pages_read,
        finished,
        last_played_at,
    })
}

/// `GET /api/v1/me/activity`: your last 30 days and recent plays. A sub-profile sees its own.
pub async fn my_activity(
    State(state): State<WorkerState>,
    auth: AuthUser,
) -> AppResult<Json<UserActivityResponse>> {
    let profile = auth.active_profile_id(&state).await?;
    let rows =
        pl_repo::list_history(state.db.pool(), auth.user.id, profile, &[], ACTIVITY_PLAYS).await?;
    let viewer = Viewer::load(&state, &auth).await?;
    Ok(Json(UserActivityResponse {
        stats: stats(&state, auth.user.id, profile).await?,
        history: history_entries(&state, viewer.scope, rows, Some(&viewer)).await?,
    }))
}

/// `GET /api/v1/admin/users/{id}/activity`: the whole account's, every profile included.
pub async fn user_activity(
    State(state): State<WorkerState>,
    _admin: AdminUser,
    Path(user_id): Path<Uuid>,
) -> AppResult<Json<UserActivityResponse>> {
    target_user(&state, user_id).await?;
    let rows = pl_repo::list_history(state.db.pool(), user_id, None, &[], ACTIVITY_PLAYS).await?;
    Ok(Json(UserActivityResponse {
        stats: stats(&state, user_id, None).await?,
        history: history_entries(
            &state,
            prism_db::repos::profiles::ProfileScope::main(user_id),
            rows,
            None,
        )
        .await?,
    }))
}
