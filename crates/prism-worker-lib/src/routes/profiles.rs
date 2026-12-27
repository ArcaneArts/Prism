//! Parental / kids profiles: CRUD, PIN-protected switching, and the restrictions in force.
//!
//! A session acts as the account's main profile (unrestricted beyond account limits) or as one
//! of its sub-profiles. Restrictions are enforced server-side on every catalog, search, home,
//! playback, stream and Watch Party path; this module only manages which profile is active.
//! Sub-profiles cannot manage profiles or use admin endpoints, and leaving a restricted profile
//! needs the account password or the target profile's PIN if it has one.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use prism_core::PrismError;
use prism_db::repos::profiles::{self as profiles_repo, ProfileInput, UserProfileRow};
use prism_protocol::{
    EffectiveRestrictionsDto, ProfileDto, ProfileListResponse, SelectProfileRequest,
    UpsertProfileRequest,
};
use uuid::Uuid;

use crate::auth::AuthUser;
use crate::error::AppResult;
use crate::state::WorkerState;

fn to_dto(p: &UserProfileRow) -> ProfileDto {
    let pref = |k: &str| {
        p.preferences
            .get(k)
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
    };
    ProfileDto {
        id: p.id,
        name: p.name.clone(),
        avatar: p.avatar.clone(),
        is_kids: p.is_kids,
        max_content_rating: p.max_content_rating.clone(),
        allow_unrated: p.allow_unrated,
        max_bitrate_bps: p.max_bitrate_bps,
        has_pin: p.pin_hash.is_some(),
        auto_skip_intro: pref("auto_skip_intro"),
        auto_skip_credits: pref("auto_skip_credits"),
        created_at: p.created_at,
    }
}

fn is_restricted(p: &UserProfileRow) -> bool {
    p.is_kids
        || p.max_content_rating
            .as_deref()
            .is_some_and(|r| !r.trim().is_empty())
        || p.max_bitrate_bps.is_some()
}

/// Profile management happens from the main profile only.
async fn require_main_profile(state: &WorkerState, auth: &AuthUser) -> AppResult<()> {
    if auth.active_profile_id(state).await?.is_some() {
        return Err(PrismError::Forbidden(
            "switch to the account's main profile to manage profiles".into(),
        )
        .into());
    }
    Ok(())
}

async fn owned_profile(
    state: &WorkerState,
    auth: &AuthUser,
    id: Uuid,
) -> AppResult<UserProfileRow> {
    profile_of(state, auth.user.id, id).await
}

fn validate(req: &UpsertProfileRequest) -> AppResult<()> {
    let name = req.name.trim();
    if name.is_empty() || name.chars().count() > 40 {
        return Err(PrismError::BadRequest("profile name must be 1–40 characters".into()).into());
    }
    if let Some(r) = req
        .max_content_rating
        .as_deref()
        .map(str::trim)
        .filter(|r| !r.is_empty())
    {
        if prism_core::rating::rating_rank(Some(r)) >= 1000 {
            return Err(PrismError::BadRequest(format!("unknown content rating `{r}`")).into());
        }
    }
    if req.max_bitrate_bps.is_some_and(|b| b < 64_000) {
        return Err(PrismError::BadRequest("bitrate cap must be at least 64 kbps".into()).into());
    }
    if let Some(pin) = req.pin.as_deref().filter(|p| !p.is_empty()) {
        if !(4..=8).contains(&pin.len()) || !pin.chars().all(|c| c.is_ascii_digit()) {
            return Err(PrismError::BadRequest("PIN must be 4–8 digits".into()).into());
        }
    }
    if req.is_kids
        && req
            .max_content_rating
            .as_deref()
            .map(str::trim)
            .unwrap_or("")
            .is_empty()
    {
        return Err(
            PrismError::BadRequest("a kids profile needs a maximum content rating".into()).into(),
        );
    }
    Ok(())
}

fn input(req: &UpsertProfileRequest) -> ProfileInput<'_> {
    ProfileInput {
        name: req.name.trim(),
        avatar: req.avatar.as_deref(),
        is_kids: req.is_kids,
        max_content_rating: req
            .max_content_rating
            .as_deref()
            .map(str::trim)
            .filter(|r| !r.is_empty()),
        // Kids profiles hide unrated media unless explicitly allowed.
        allow_unrated: req.allow_unrated.unwrap_or(!req.is_kids),
        max_bitrate_bps: req.max_bitrate_bps,
    }
}

fn hash_pin(pin: &str) -> AppResult<String> {
    Ok(prism_crypto::password::hash_secret(pin)?)
}

fn map_conflict(e: PrismError) -> crate::error::AppError {
    match e {
        PrismError::Database(m) if m.contains("user_profiles_user_name_idx") => {
            PrismError::Conflict("a profile with that name already exists".into()).into()
        }
        other => other.into(),
    }
}

pub async fn list_profiles(
    State(state): State<WorkerState>,
    auth: AuthUser,
) -> AppResult<Json<ProfileListResponse>> {
    let active = auth.active_profile_id(&state).await?;
    Ok(Json(ProfileListResponse {
        active_profile_id: active,
        profiles: list_for(&state, auth.user.id).await?,
    }))
}

pub async fn create_profile(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Json(req): Json<UpsertProfileRequest>,
) -> AppResult<(StatusCode, Json<ProfileDto>)> {
    require_main_profile(&state, &auth).await?;
    Ok((
        StatusCode::CREATED,
        Json(create_for(&state, auth.user.id, &req).await?),
    ))
}

pub async fn update_profile(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path(profile_id): Path<Uuid>,
    Json(req): Json<UpsertProfileRequest>,
) -> AppResult<Json<ProfileDto>> {
    require_main_profile(&state, &auth).await?;
    Ok(Json(
        update_for(&state, auth.user.id, profile_id, &req).await?,
    ))
}

pub async fn delete_profile(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path(profile_id): Path<Uuid>,
) -> AppResult<StatusCode> {
    require_main_profile(&state, &auth).await?;
    delete_for(&state, auth.user.id, profile_id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// A profile of `user_id`'s, or 404 (never another account's).
async fn profile_of(state: &WorkerState, user_id: Uuid, id: Uuid) -> AppResult<UserProfileRow> {
    profiles_repo::get_profile(state.db.pool(), id)
        .await?
        .filter(|p| p.user_id == user_id)
        .ok_or_else(|| PrismError::NotFound("profile not found".into()).into())
}

/// `user_id`'s sub-profiles (for the account itself, or an admin managing it).
pub(crate) async fn list_for(state: &WorkerState, user_id: Uuid) -> AppResult<Vec<ProfileDto>> {
    let rows = profiles_repo::list_profiles(state.db.pool(), user_id).await?;
    Ok(rows.iter().map(to_dto).collect())
}

pub(crate) async fn create_for(
    state: &WorkerState,
    user_id: Uuid,
    req: &UpsertProfileRequest,
) -> AppResult<ProfileDto> {
    validate(req)?;
    let pin_hash = match req.pin.as_deref().filter(|p| !p.is_empty()) {
        Some(pin) => Some(hash_pin(pin)?),
        None => None,
    };
    let row =
        profiles_repo::create_profile(state.db.pool(), user_id, &input(req), pin_hash.as_deref())
            .await
            .map_err(map_conflict)?;
    Ok(to_dto(&row))
}

pub(crate) async fn update_for(
    state: &WorkerState,
    user_id: Uuid,
    profile_id: Uuid,
    req: &UpsertProfileRequest,
) -> AppResult<ProfileDto> {
    profile_of(state, user_id, profile_id).await?;
    validate(req)?;
    let pool = state.db.pool();
    profiles_repo::update_profile(pool, profile_id, &input(req))
        .await
        .map_err(map_conflict)?;
    match req.pin.as_deref() {
        Some("") => profiles_repo::set_profile_pin(pool, profile_id, None).await?,
        Some(pin) => {
            profiles_repo::set_profile_pin(pool, profile_id, Some(&hash_pin(pin)?)).await?
        }
        None => {}
    }
    Ok(to_dto(&profile_of(state, user_id, profile_id).await?))
}

pub(crate) async fn delete_for(
    state: &WorkerState,
    user_id: Uuid,
    profile_id: Uuid,
) -> AppResult<()> {
    let deleted = profiles_repo::delete_profile(state.db.pool(), user_id, profile_id).await?;
    let streams = state.live.remove_profile(profile_id);
    for session_id in deleted.casts.into_iter().chain(streams) {
        state.transcoder.stop_session(session_id).await;
    }
    for room_id in deleted.rooms {
        if let Some(room) = state.watch_parties.get_loaded(room_id).await {
            let _change = room.membership_change.lock().await;
            let members =
                prism_db::repos::watch_party::list_members(state.db.pool(), room_id, true).await?;
            if !members.iter().any(|member| member.user_id == user_id) {
                state
                    .watch_parties
                    .run(state, &room, |engine, now| {
                        Ok(engine.remove_member(user_id, now))
                    })
                    .await?;
            }
        }
    }
    Ok(())
}

/// Switches this session family (all its refreshed tokens) to a profile.
pub async fn select_profile(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Json(req): Json<SelectProfileRequest>,
) -> AppResult<Json<ProfileListResponse>> {
    let pool = state.db.pool();
    let current = match auth.active_profile_id(&state).await? {
        Some(id) => Some(owned_profile(&state, &auth, id).await?),
        None => None,
    };
    let target = match req.profile_id {
        Some(id) => Some(owned_profile(&state, &auth, id).await?),
        None => None,
    };
    if current.as_ref().map(|p| p.id) != target.as_ref().map(|p| p.id) {
        let leaving_restricted = current.as_ref().is_some_and(is_restricted);
        let pin_ok = match (&target, req.pin.as_deref()) {
            (Some(t), Some(pin)) if t.pin_hash.is_some() => {
                prism_crypto::password::verify_password(
                    pin,
                    t.pin_hash.as_deref().unwrap_or_default(),
                )?
            }
            _ => false,
        };
        let password_ok = match req.password.as_deref() {
            Some(pw) => prism_crypto::password::verify_password(pw, &auth.user.password_hash)?,
            None => false,
        };
        let target_has_pin = target.as_ref().is_some_and(|t| t.pin_hash.is_some());
        let allowed = if target_has_pin {
            pin_ok || password_ok
        } else if leaving_restricted {
            password_ok
        } else {
            true
        };
        if !allowed {
            let what = if target_has_pin {
                "the profile PIN or account password"
            } else {
                "the account password"
            };
            return Err(
                PrismError::Forbidden(format!("{what} is required to switch profiles")).into(),
            );
        }
    }
    let switched = profiles_repo::set_session_family_profile(
        pool,
        auth.session_id,
        current.map(|profile| profile.id),
        req.profile_id,
    )
    .await?;
    let streams = state
        .live
        .revoke_previous_profile_streams(&switched.sessions, req.profile_id);
    for link_id in switched.revoked_casts.into_iter().chain(streams) {
        state.transcoder.stop_session(link_id).await;
    }
    let rows = profiles_repo::list_profiles(pool, auth.user.id).await?;
    Ok(Json(ProfileListResponse {
        active_profile_id: target.map(|t| t.id),
        profiles: rows.iter().map(to_dto).collect(),
    }))
}

/// The restrictions in force for this session (UI hints; enforcement is server-side).
pub async fn get_restrictions(
    State(state): State<WorkerState>,
    auth: AuthUser,
) -> AppResult<Json<EffectiveRestrictionsDto>> {
    let r = auth.restrictions(&state).await?;
    Ok(Json(EffectiveRestrictionsDto {
        profile_id: r.profile_id,
        max_content_rating: r.max_content_rating,
        allow_unrated: r.allow_unrated,
        max_bitrate_bps: r.max_bitrate_bps,
    }))
}
