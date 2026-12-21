use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use prism_core::PrismError;
use prism_crypto::verify_access_jwt;
use prism_db::repos::{sessions as sessions_repo, users as users_repo};
use uuid::Uuid;

use crate::error::AppError;
use crate::state::WorkerState;

#[derive(Debug, Clone)]
pub struct AuthUser {
    pub user: users_repo::UserRow,
    pub session_id: Uuid,
    /// The request came through the relay tunnel.
    pub via_relay: bool,
}

#[derive(Debug, Clone)]
pub struct AdminUser(pub AuthUser);

pub fn extract_bearer_or_query_token(parts: &Parts) -> Option<String> {
    if let Some(auth_val) = parts.headers.get(axum::http::header::AUTHORIZATION) {
        if let Ok(auth_str) = auth_val.to_str() {
            if let Some(tok) = auth_str
                .strip_prefix("Bearer ")
                .or_else(|| auth_str.strip_prefix("bearer "))
            {
                let trimmed = tok.trim();
                if !trimmed.is_empty() {
                    return Some(trimmed.to_string());
                }
            }
        }
    }
    if let Some(query) = parts.uri.query() {
        for pair in query.split('&') {
            if let Some((k, v)) = pair.split_once('=') {
                if k == "token" && !v.is_empty() {
                    return Some(v.to_string());
                }
            }
        }
    }
    None
}

impl FromRequestParts<WorkerState> for AuthUser {
    type Rejection = AppError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &WorkerState,
    ) -> std::result::Result<Self, Self::Rejection> {
        let token = extract_bearer_or_query_token(parts).ok_or_else(|| {
            AppError(PrismError::Unauthorized(
                "missing authentication token".into(),
            ))
        })?;
        let claims = verify_access_jwt(&state.identity, &token)?;
        let via_relay = parts
            .extensions
            .get::<crate::dashboard::ViaRelay>()
            .is_some();
        Self::from_session(state, claims.sub, claims.sid, via_relay).await
    }
}

impl AuthUser {
    pub(crate) async fn from_session(
        state: &WorkerState,
        user_id: Uuid,
        session_id: Uuid,
        via_relay: bool,
    ) -> crate::error::AppResult<Self> {
        let active =
            sessions_repo::check_and_touch_session(state.db.pool(), session_id, user_id).await?;
        if !active {
            return Err(AppError(PrismError::Unauthorized(
                "session has expired or been revoked".into(),
            )));
        }
        let user = users_repo::get_user_by_id(state.db.pool(), user_id)
            .await?
            .ok_or_else(|| AppError(PrismError::Unauthorized("user not found".into())))?;
        if user.is_disabled {
            return Err(AppError(PrismError::Forbidden(
                "user account is disabled".into(),
            )));
        }
        Ok(AuthUser {
            user,
            session_id,
            via_relay,
        })
    }
}

impl FromRequestParts<WorkerState> for AdminUser {
    type Rejection = AppError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &WorkerState,
    ) -> std::result::Result<Self, Self::Rejection> {
        let auth = AuthUser::from_request_parts(parts, state).await?;
        if !auth.user.is_admin && !auth.user.is_owner {
            return Err(AppError(PrismError::Forbidden(
                "admin privileges required".into(),
            )));
        }
        // Sub-profiles (e.g. a kids profile on an admin's account) never act as admin.
        if auth
            .active_profile_id(state)
            .await
            .map_err(AppError)?
            .is_some()
        {
            return Err(AppError(PrismError::Forbidden(
                "switch to the account's main profile for admin actions".into(),
            )));
        }
        Ok(AdminUser(auth))
    }
}

impl AuthUser {
    /// The profile this session is acting as (`None` = the account's main profile).
    pub async fn active_profile_id(&self, state: &WorkerState) -> prism_core::Result<Option<Uuid>> {
        prism_db::repos::profiles::get_session_profile(state.db.pool(), self.session_id).await
    }

    /// Whose progress, ratings and per-item preferences this request reads and writes: the
    /// session's active profile.
    pub async fn scope(
        &self,
        state: &WorkerState,
    ) -> prism_core::Result<prism_db::repos::profiles::ProfileScope> {
        Ok(prism_db::repos::profiles::ProfileScope::new(
            self.user.id,
            self.active_profile_id(state).await?,
        ))
    }

    /// Effective server-side content restrictions (user-level limits combined with the active
    /// kids/parental profile).
    pub async fn restrictions(
        &self,
        state: &WorkerState,
    ) -> prism_core::Result<prism_db::repos::profiles::ContentRestrictions> {
        let profile = self.active_profile_id(state).await?;
        prism_db::repos::profiles::resolve_restrictions(state.db.pool(), self.user.id, profile)
            .await
    }
}
