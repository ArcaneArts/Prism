//! Offline auto-sync: each signed-in device keeps rules for what to hold offline, and the worker
//! turns them into a plan (`GET /api/v1/offline/plan?device_id=`): the files to hold, in rule
//! order, cut to the device's budget and to what both the device's profile and the asking
//! session may play. The client diffs the plan against its vault (`reconcile` in
//! `@prism/player`) and reports back what it holds.
//!
//! Plans carry no keys. The offline download endpoint authorizes one original file at a time.

use std::collections::HashSet;

use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::Json;
use chrono::Utc;
use prism_core::{DeliveryMode, PrismError, Result};
use prism_db::repos::offline::{self as repo, CandidateRow, OfflineDeviceRow, PlanFileRow};
use prism_db::repos::playback::{lock_playback, PlaybackPurpose};
use prism_db::repos::profiles::{self as profiles_repo, ProfileScope};
use prism_db::repos::{catalog, playlists as pl_repo, reading as reading_repo, storage};
use prism_protocol::{
    OfflineDeviceDto, OfflineDeviceListResponse, OfflineDownloadDto, OfflineDownloadRequest,
    OfflinePlanFileDto, OfflinePlanResponse, OfflinePlanSkipDto, OfflineReportRequest,
    OfflineRuleDto, OfflineRuleKind, UpsertOfflineDeviceRequest, UpsertOfflineRuleRequest,
};
use prism_transcode::BitrateLimit;
use serde::Deserialize;
use uuid::Uuid;

use crate::auth::AuthUser;
use crate::cast::request_origin;
use crate::error::AppResult;
use crate::routes::catalog::parse_item_kind;
use crate::routes::playback::{
    check_delivery, check_original_bitrate, is_playable_role, sign_s3_link,
};
use crate::routes::playlists::{smart_item_ids, Viewer};
use crate::sealed::SealedFile;
use crate::state::{ResolvedDriver, WorkerState};

/// The original wire value for per-file key delivery at download time.
pub const KEYS_POLICY: &str = "playback_session_per_file";
const MAX_ITEM_COUNT: i32 = 200;

fn kind_str(k: OfflineRuleKind) -> &'static str {
    match k {
        OfflineRuleKind::NextEpisodes => "next_episodes",
        OfflineRuleKind::AudiobookInProgress => "audiobook_in_progress",
        OfflineRuleKind::Playlist => "playlist",
        OfflineRuleKind::PodcastLatest => "podcast_latest",
        OfflineRuleKind::Bookshelf => "bookshelf",
    }
}

fn parse_kind(s: &str) -> Option<OfflineRuleKind> {
    Some(match s {
        "next_episodes" => OfflineRuleKind::NextEpisodes,
        "audiobook_in_progress" => OfflineRuleKind::AudiobookInProgress,
        "playlist" => OfflineRuleKind::Playlist,
        "podcast_latest" => OfflineRuleKind::PodcastLatest,
        "bookshelf" => OfflineRuleKind::Bookshelf,
        _ => return None,
    })
}

fn valid_device_id(id: &str) -> Result<()> {
    if id.is_empty() || id.len() > 128 || id.chars().any(|c| c.is_control()) {
        return Err(PrismError::BadRequest(
            "device id must be 1–128 printable characters".into(),
        ));
    }
    Ok(())
}

async fn device_or_404(
    state: &WorkerState,
    auth: &AuthUser,
    device_id: &str,
) -> Result<OfflineDeviceRow> {
    repo::get_device(state.db.pool(), auth.user.id, device_id)
        .await?
        .ok_or_else(|| PrismError::NotFound("no such offline device".into()))
}

async fn device_viewer(
    state: &WorkerState,
    auth: &AuthUser,
    device: &OfflineDeviceRow,
) -> Result<Viewer> {
    Ok(Viewer {
        user_id: device.user_id,
        scope: ProfileScope::new(device.user_id, device.profile_id),
        libraries: state.downloadable_library_ids(&auth.user).await?,
        restrictions: profiles_repo::resolve_restrictions(
            state.db.pool(),
            device.user_id,
            device.profile_id,
        )
        .await?,
    })
}

enum RuleTarget {
    Untargeted,
    Named(String),
    Playlist(Box<pl_repo::PlaylistRow>),
    Unavailable,
}

async fn resolve_target(
    state: &WorkerState,
    viewer: &Viewer,
    active: Option<Uuid>,
    kind: OfflineRuleKind,
    target_id: Option<Uuid>,
) -> Result<RuleTarget> {
    let Some(id) = target_id else {
        return Ok(match kind {
            OfflineRuleKind::Playlist | OfflineRuleKind::Bookshelf => RuleTarget::Unavailable,
            _ => RuleTarget::Untargeted,
        });
    };
    let pool = state.db.pool();
    Ok(match kind {
        OfflineRuleKind::Playlist => pl_repo::visible_playlist(pool, viewer.user_id, id)
            .await?
            .map_or(RuleTarget::Unavailable, |row| {
                RuleTarget::Playlist(Box::new(row))
            }),
        // Main can manage a child's device, but only the shelf owner can
        // see its name or use its membership to build a download plan.
        OfflineRuleKind::Bookshelf if active != viewer.scope.profile_id => RuleTarget::Unavailable,
        OfflineRuleKind::Bookshelf => reading_repo::bookshelf_name(pool, viewer.scope, id)
            .await?
            .map_or(RuleTarget::Unavailable, RuleTarget::Named),
        _ => {
            let Some(item) = prism_db::repos::catalog::get_media_item(pool, id).await? else {
                return Ok(RuleTarget::Unavailable);
            };
            if viewer.can_see(state, &item).await.map_err(|err| err.0)? {
                RuleTarget::Named(item.title)
            } else {
                RuleTarget::Unavailable
            }
        }
    })
}

async fn device_dto(
    state: &WorkerState,
    auth: &AuthUser,
    active: Option<Uuid>,
    d: OfflineDeviceRow,
) -> Result<OfflineDeviceDto> {
    let viewer = device_viewer(state, auth, &d).await?;
    let mut rules = Vec::new();
    for r in repo::list_rules(state.db.pool(), d.user_id, &d.device_id).await? {
        let Some(kind) = parse_kind(&r.kind) else {
            continue;
        };
        let target = resolve_target(state, &viewer, active, kind, r.target_id).await?;
        let target_unavailable = matches!(target, RuleTarget::Unavailable);
        let target_name = match target {
            RuleTarget::Playlist(row) => Some(row.name),
            RuleTarget::Named(name) => Some(name),
            RuleTarget::Untargeted | RuleTarget::Unavailable => None,
        };
        rules.push(OfflineRuleDto {
            id: r.id,
            kind,
            target_id: r.target_id.filter(|_| !target_unavailable),
            target_name,
            target_unavailable,
            item_count: r.item_count,
            enabled: r.enabled,
            position: r.position,
        });
    }
    Ok(OfflineDeviceDto {
        device_id: d.device_id,
        device_name: d.device_name,
        platform: d.platform,
        profile_id: d.profile_id,
        budget_bytes: d.budget_bytes,
        rules,
        held_files: d.held_files,
        held_bytes: d.held_bytes,
        reported_at: d.reported_at,
    })
}

/// `GET /api/v1/offline/devices`: this account's devices and their rules.
pub async fn list_devices(
    State(state): State<WorkerState>,
    auth: AuthUser,
) -> AppResult<Json<OfflineDeviceListResponse>> {
    let profile = auth.active_profile_id(&state).await?;
    let mut devices = Vec::new();
    for d in repo::list_devices(state.db.pool(), auth.user.id).await? {
        // A sub-profile sees only its own devices.
        if profile.is_some() && d.profile_id != profile {
            continue;
        }
        devices.push(device_dto(&state, &auth, profile, d).await?);
    }
    Ok(Json(OfflineDeviceListResponse { devices }))
}

/// `PUT /api/v1/offline/devices/{device_id}`: registers this device (with the active profile)
/// or renames it and changes its budget.
pub async fn upsert_device(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path(device_id): Path<String>,
    Json(req): Json<UpsertOfflineDeviceRequest>,
) -> AppResult<Json<OfflineDeviceDto>> {
    valid_device_id(&device_id)?;
    if req.budget_bytes.is_some_and(|b| b < 0) {
        return Err(PrismError::BadRequest("budget can't be negative".into()).into());
    }
    let profile = auth.active_profile_id(&state).await?;
    if let Some(existing) = repo::get_device(state.db.pool(), auth.user.id, &device_id).await? {
        guard_profile(profile, &existing)?;
    }
    repo::upsert_device(
        state.db.pool(),
        auth.user.id,
        &device_id,
        profile,
        req.device_name.trim(),
        req.platform.trim(),
        req.budget_bytes,
    )
    .await?;
    let d = device_or_404(&state, &auth, &device_id).await?;
    Ok(Json(device_dto(&state, &auth, profile, d).await?))
}

/// A sub-profile may only touch devices registered under it.
fn guard_profile(active: Option<Uuid>, device: &OfflineDeviceRow) -> Result<()> {
    if active.is_some() && device.profile_id != active {
        return Err(PrismError::NotFound("no such offline device".into()));
    }
    Ok(())
}

/// A preview for a parent can omit a child's private books. Only a device's
/// registered profile can reconcile the vault, download files or report holdings.
fn guard_sync(active: Option<Uuid>, device: &OfflineDeviceRow) -> Result<()> {
    if active != device.profile_id {
        return Err(PrismError::NotFound("no such offline device".into()));
    }
    Ok(())
}

/// `DELETE /api/v1/offline/devices/{device_id}`.
pub async fn delete_device(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path(device_id): Path<String>,
) -> AppResult<StatusCode> {
    let d = device_or_404(&state, &auth, &device_id).await?;
    guard_profile(auth.active_profile_id(&state).await?, &d)?;
    repo::delete_device(state.db.pool(), auth.user.id, &device_id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn check_rule(
    state: &WorkerState,
    viewer: &Viewer,
    active: Option<Uuid>,
    req: &UpsertOfflineRuleRequest,
) -> Result<i32> {
    let count = req.item_count.unwrap_or(3);
    if !(1..=MAX_ITEM_COUNT).contains(&count) {
        return Err(PrismError::BadRequest(format!(
            "item count must be 1–{MAX_ITEM_COUNT}"
        )));
    }
    if matches!(
        resolve_target(state, viewer, active, req.kind, req.target_id).await?,
        RuleTarget::Unavailable
    ) {
        return Err(match (req.kind, req.target_id) {
            (OfflineRuleKind::Playlist, None) => PrismError::BadRequest("pick a playlist".into()),
            (OfflineRuleKind::Bookshelf, None) => PrismError::BadRequest("pick a bookshelf".into()),
            _ => PrismError::NotFound("rule target not found".into()),
        });
    }
    Ok(count)
}

/// `POST /api/v1/offline/devices/{device_id}/rules`.
pub async fn create_rule(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path(device_id): Path<String>,
    Json(req): Json<UpsertOfflineRuleRequest>,
) -> AppResult<(StatusCode, Json<OfflineDeviceDto>)> {
    let d = device_or_404(&state, &auth, &device_id).await?;
    let active = auth.active_profile_id(&state).await?;
    guard_profile(active, &d)?;
    let viewer = device_viewer(&state, &auth, &d).await?;
    let count = check_rule(&state, &viewer, active, &req).await?;
    repo::create_rule(
        state.db.pool(),
        auth.user.id,
        &device_id,
        kind_str(req.kind),
        req.target_id,
        count,
        req.enabled.unwrap_or(true),
    )
    .await?;
    let d = device_or_404(&state, &auth, &device_id).await?;
    Ok((
        StatusCode::CREATED,
        Json(device_dto(&state, &auth, active, d).await?),
    ))
}

/// `PUT /api/v1/offline/devices/{device_id}/rules/{rule_id}`.
pub async fn update_rule(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path((device_id, rule_id)): Path<(String, Uuid)>,
    Json(req): Json<UpsertOfflineRuleRequest>,
) -> AppResult<Json<OfflineDeviceDto>> {
    let d = device_or_404(&state, &auth, &device_id).await?;
    let active = auth.active_profile_id(&state).await?;
    guard_profile(active, &d)?;
    let rule = repo::get_rule(state.db.pool(), auth.user.id, rule_id)
        .await?
        .filter(|r| r.device_id == device_id)
        .ok_or_else(|| PrismError::NotFound("rule not found".into()))?;
    let req = UpsertOfflineRuleRequest {
        item_count: req.item_count.or(Some(rule.item_count)),
        enabled: req.enabled.or(Some(rule.enabled)),
        ..req
    };
    let viewer = device_viewer(&state, &auth, &d).await?;
    if rule.target_id.is_some()
        && req.target_id.is_none()
        && rule.kind == kind_str(req.kind)
        && matches!(
            resolve_target(&state, &viewer, active, req.kind, rule.target_id).await?,
            RuleTarget::Unavailable
        )
    {
        return Err(PrismError::NotFound("rule target not found".into()).into());
    }
    let count = check_rule(&state, &viewer, active, &req).await?;
    repo::update_rule(
        state.db.pool(),
        auth.user.id,
        rule_id,
        kind_str(req.kind),
        req.target_id,
        count,
        req.enabled.unwrap_or(true),
    )
    .await?;
    let d = device_or_404(&state, &auth, &device_id).await?;
    Ok(Json(device_dto(&state, &auth, active, d).await?))
}

/// `DELETE /api/v1/offline/devices/{device_id}/rules/{rule_id}`.
pub async fn delete_rule(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path((device_id, rule_id)): Path<(String, Uuid)>,
) -> AppResult<Json<OfflineDeviceDto>> {
    let d = device_or_404(&state, &auth, &device_id).await?;
    let active = auth.active_profile_id(&state).await?;
    guard_profile(active, &d)?;
    let rule = repo::get_rule(state.db.pool(), auth.user.id, rule_id).await?;
    if rule.is_none_or(|r| r.device_id != device_id) {
        return Err(PrismError::NotFound("rule not found".into()).into());
    }
    repo::delete_rule(state.db.pool(), auth.user.id, rule_id).await?;
    let d = device_or_404(&state, &auth, &device_id).await?;
    Ok(Json(device_dto(&state, &auth, active, d).await?))
}

pub async fn download(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path(device_id): Path<String>,
    headers: HeaderMap,
    Json(request): Json<OfflineDownloadRequest>,
) -> AppResult<impl IntoResponse> {
    let pool = state.db.pool();
    let device = device_or_404(&state, &auth, &device_id).await?;
    guard_sync(auth.active_profile_id(&state).await?, &device)?;
    let viewer = device_viewer(&state, &auth, &device).await?;
    let item = catalog::get_media_item(pool, request.item_id)
        .await?
        .ok_or_else(|| PrismError::NotFound("media item not found".into()))?;
    if !viewer.libraries.contains(&item.library_id) {
        return Err(PrismError::Forbidden("no download access to library".into()).into());
    }
    if !profiles_repo::item_allowed(pool, item.id, &viewer.restrictions).await? {
        return Err(PrismError::NotFound("media item not found".into()).into());
    }
    let file = catalog::get_media_file_joined(pool, request.media_file_id)
        .await?
        .filter(|file| file.item_id == item.id && is_playable_role(&file.role))
        .ok_or_else(|| PrismError::NotFound("offline file unavailable".into()))?;
    let limit = viewer
        .restrictions
        .max_bitrate_bps
        .map(BitrateLimit::new)
        .transpose()?;
    check_original_bitrate(&file, limit)?;
    let purpose = PlaybackPurpose::Offline {
        device_id: &device_id,
    };
    if !file.is_encrypted_s3 || crate::comics::needs_zip(file.container.as_deref()) {
        // The relay carries one request at a time, so a film would block everything else.
        if auth.via_relay {
            return Err(PrismError::BadRequest(format!(
                "Connect to your worker's network to download \"{}\".",
                item.title
            ))
            .into());
        }
        let sealed = SealedFile::open(&state, &file).await?;
        let (link, token) = (Uuid::now_v7(), prism_crypto::generate_opaque_token());
        let lifetime = chrono::Duration::hours(crate::dashboard::FORGET_AFTER_HOURS);
        let grant = lock_playback(
            pool,
            auth.session_id,
            viewer.scope,
            item.library_id,
            &file,
            purpose,
        )
        .await?;
        let mut grant = check_delivery(grant, &file, None)?;
        grant
            .save_file_link(
                link,
                item.library_id,
                &prism_crypto::hash_token(&token),
                lifetime,
            )
            .await?;
        grant.commit().await?;
        let origin = request_origin(&headers, &state);
        return Ok((
            [(header::CACHE_CONTROL, "no-store")],
            Json(OfflineDownloadDto {
                delivery: DeliveryMode::WorkerStream,
                stream_url: format!("{origin}/api/v1/offline/files/{link}/{token}"),
                expires_at: Utc::now() + lifetime,
                decryption: sealed.decryption(file.source_object_id),
            }),
        ));
    }
    let source = storage::get_source(pool, file.source_id)
        .await?
        .ok_or_else(|| PrismError::NotFound("source not found".into()))?;
    let ResolvedDriver::S3(driver) = state.resolve_source_driver(&source).await? else {
        return Err(PrismError::NotFound("offline source unavailable".into()).into());
    };
    let link = sign_s3_link(&state, driver, &file, None).await?;
    let grant = lock_playback(
        pool,
        auth.session_id,
        viewer.scope,
        item.library_id,
        &file,
        purpose,
    )
    .await?;
    let _grant = check_delivery(grant, &file, None)?;
    Ok((
        [(header::CACHE_CONTROL, "no-store")],
        Json(OfflineDownloadDto {
            delivery: DeliveryMode::S3Direct,
            stream_url: link.url,
            expires_at: link.expires_at,
            decryption: link
                .decryption
                .ok_or_else(|| PrismError::Storage("missing offline file key".into()))?,
        }),
    ))
}

/// `POST /api/v1/offline/devices/{device_id}/report`: what the device holds now.
pub async fn report(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path(device_id): Path<String>,
    Json(req): Json<OfflineReportRequest>,
) -> AppResult<Json<OfflineDeviceDto>> {
    let d = device_or_404(&state, &auth, &device_id).await?;
    let active = auth.active_profile_id(&state).await?;
    guard_sync(active, &d)?;
    let files: Vec<(Uuid, i64)> = req
        .files
        .iter()
        .map(|f| (f.media_file_id, f.size_bytes))
        .collect();
    let libraries = state.downloadable_library_ids(&auth.user).await?;
    let limits =
        profiles_repo::resolve_restrictions(state.db.pool(), d.user_id, d.profile_id).await?;
    repo::replace_held_files(state.db.pool(), &d, &files, &libraries, &limits).await?;
    let d = device_or_404(&state, &auth, &device_id).await?;
    Ok(Json(device_dto(&state, &auth, active, d).await?))
}

#[derive(Debug, Deserialize)]
pub struct PlanQuery {
    pub device_id: String,
    #[serde(default)]
    pub preview: bool,
}

/// One rule's wanted items, in order.
pub struct RuleCandidates {
    pub rule_id: Uuid,
    pub items: Vec<CandidateRow>,
}

/// Turns each rule's items into the plan: rules in order, items in rule order, a file wanted by
/// two rules held once. An item the device may not play is skipped as `restricted`, one without
/// a file as `no_file`, and one that would overflow the budget as `budget` (smaller items further
/// down can still fit).
pub fn assemble(
    device_id: &str,
    budget: Option<i64>,
    rules: &[RuleCandidates],
    files: &[PlanFileRow],
) -> OfflinePlanResponse {
    let mut out = OfflinePlanResponse {
        device_id: device_id.to_string(),
        budget_bytes: budget,
        total_bytes: 0,
        files: Vec::new(),
        skipped: Vec::new(),
        generated_at: Utc::now(),
        keys_policy: KEYS_POLICY.to_string(),
    };
    let mut seen_items = HashSet::new();
    let mut seen_files = HashSet::new();
    for rule in rules {
        for item in &rule.items {
            if !seen_items.insert(item.item_id) {
                continue;
            }
            let skip = |reason: &str| OfflinePlanSkipDto {
                item_id: item.allowed.then_some(item.item_id),
                title: item.allowed.then(|| item.title.clone()),
                rule_id: rule.rule_id,
                reason: reason.into(),
            };
            if !item.allowed {
                out.skipped.push(skip("restricted"));
                continue;
            }
            let parts: Vec<&PlanFileRow> = files
                .iter()
                .filter(|f| f.item_id == item.item_id && !seen_files.contains(&f.media_file_id))
                .collect();
            if parts.is_empty() {
                if !files.iter().any(|f| f.item_id == item.item_id) {
                    out.skipped.push(skip("no_file"));
                }
                continue;
            }
            let bytes: i64 = parts.iter().map(|f| f.size_bytes).sum();
            if budget.is_some_and(|b| out.total_bytes + bytes > b) {
                out.skipped.push(skip("budget"));
                continue;
            }
            out.total_bytes += bytes;
            for f in parts {
                seen_files.insert(f.media_file_id);
                out.files.push(OfflinePlanFileDto {
                    media_file_id: f.media_file_id,
                    item_id: item.item_id,
                    title: item.title.clone(),
                    subtitle: item.subtitle.clone(),
                    item_kind: parse_item_kind(&item.item_kind),
                    size_bytes: f.size_bytes,
                    rule_id: rule.rule_id,
                    content_type: f.container.clone(),
                    encrypted: f.is_encrypted_s3,
                });
            }
        }
    }
    out
}

/// `GET /api/v1/offline/plan?device_id=`.
pub async fn plan(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Query(q): Query<PlanQuery>,
) -> AppResult<Json<OfflinePlanResponse>> {
    let device = device_or_404(&state, &auth, &q.device_id).await?;
    let active = auth.active_profile_id(&state).await?;
    if q.preview {
        guard_profile(active, &device)?;
    } else {
        guard_sync(active, &device)?;
    }
    let pool = state.db.pool();
    // Both the device's own profile and the asking session's limits apply, so neither a parent
    // editing a kid's tablet nor a kid on a parent's device widens what gets downloaded.
    let viewer = device_viewer(&state, &auth, &device).await?;
    let requester = if active == device.profile_id {
        viewer.restrictions.clone()
    } else {
        profiles_repo::resolve_restrictions(pool, auth.user.id, active).await?
    };

    let mut rules = Vec::new();
    for r in repo::list_rules(pool, auth.user.id, &device.device_id).await? {
        if !r.enabled {
            continue;
        }
        let Some(kind) = parse_kind(&r.kind) else {
            continue;
        };
        let items = match resolve_target(&state, &viewer, active, kind, r.target_id).await? {
            RuleTarget::Unavailable => continue,
            RuleTarget::Playlist(row) if row.kind == "smart" => {
                let mut ids = smart_item_ids(&state, &viewer, &row).await?;
                ids.truncate(r.item_count.max(1) as usize);
                repo::candidates_for_items(
                    pool,
                    &ids,
                    &viewer.libraries,
                    &viewer.restrictions,
                    &requester,
                )
                .await?
            }
            _ => {
                repo::rule_candidates(
                    pool,
                    &r.kind,
                    viewer.scope,
                    r.target_id,
                    r.item_count,
                    &viewer.libraries,
                    &viewer.restrictions,
                    &requester,
                )
                .await?
            }
        };
        rules.push(RuleCandidates {
            rule_id: r.id,
            items,
        });
    }
    let ids: Vec<Uuid> = rules
        .iter()
        .flat_map(|r| &r.items)
        .filter(|i| i.allowed)
        .map(|i| i.item_id)
        .collect();
    let mut files = repo::plan_files(pool, &ids).await?;
    for file in &mut files {
        if crate::comics::needs_zip(file.container.as_deref()) {
            crate::comics::plan_zip(&state, file).await?;
        }
    }
    Ok(Json(assemble(
        &device.device_id,
        device.budget_bytes,
        &rules,
        &files,
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: u128, allowed: bool) -> CandidateRow {
        CandidateRow {
            item_id: Uuid::from_u128(id),
            title: format!("item {id}"),
            subtitle: None,
            item_kind: "episode".into(),
            allowed,
        }
    }

    fn file(item: u128, file: u128, bytes: i64) -> PlanFileRow {
        PlanFileRow {
            item_id: Uuid::from_u128(item),
            media_file_id: Uuid::from_u128(file),
            size_bytes: bytes,
            container: Some("mp4".into()),
            is_encrypted_s3: false,
            comic_pages: None,
        }
    }

    #[test]
    fn rules_in_order_with_budget_restrictions_and_dedup() {
        let r1 = Uuid::from_u128(1000);
        let r2 = Uuid::from_u128(2000);
        let rules = vec![
            RuleCandidates {
                rule_id: r1,
                items: vec![item(1, true), item(2, false), item(3, true)],
            },
            RuleCandidates {
                rule_id: r2,
                items: vec![item(3, true), item(4, true), item(5, true), item(6, true)],
            },
        ];
        let files = vec![
            file(1, 11, 400),
            file(3, 31, 300),
            file(4, 41, 500),
            file(5, 51, 200),
        ];
        let plan = assemble("dev", Some(1000), &rules, &files);
        let got: Vec<u128> = plan
            .files
            .iter()
            .map(|f| f.media_file_id.as_u128())
            .collect();
        // 400 + 300 = 700; item 4 (500) would overflow, item 5 (200) still fits.
        assert_eq!(got, vec![11, 31, 51]);
        assert_eq!(plan.total_bytes, 900);
        let skipped: Vec<_> = plan
            .skipped
            .iter()
            .map(|s| (s.item_id.map(|id| id.as_u128()), s.reason.as_str()))
            .collect();
        assert_eq!(
            skipped,
            vec![
                (None, "restricted"),
                (Some(4), "budget"),
                (Some(6), "no_file")
            ]
        );
        assert_eq!(plan.skipped[0].title, None);
        assert_eq!(
            plan.skipped[1].title.as_ref(),
            Some(&rules[1].items[1].title)
        );
        assert_eq!(
            plan.skipped[2].title.as_ref(),
            Some(&rules[1].items[3].title)
        );
        assert_eq!(plan.files[2].rule_id, r2);
        assert_eq!(plan.keys_policy, KEYS_POLICY);
    }

    #[test]
    fn no_budget_takes_everything_and_audiobook_parts_stay_together() {
        let rules = vec![RuleCandidates {
            rule_id: Uuid::nil(),
            items: vec![item(1, true)],
        }];
        let files = vec![file(1, 11, 100), file(1, 12, 100), file(1, 13, 100)];
        let plan = assemble("dev", None, &rules, &files);
        assert_eq!(plan.files.len(), 3);
        assert_eq!(plan.total_bytes, 300);
        let tight = assemble("dev", Some(250), &rules, &files);
        assert!(tight.files.is_empty(), "all parts or none");
        assert_eq!(tight.skipped[0].reason, "budget");
    }
}
