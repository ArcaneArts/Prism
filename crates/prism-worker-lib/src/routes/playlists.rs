//! Playlists (manual / smart / collaborative), per-user ratings, play history & listening stats,
//! loudness lookup and playback preferences.

use std::collections::{HashMap, HashSet};

use axum::extract::{Path, Query, State};
use axum::Json;
use chrono::{Duration, Utc};
use prism_core::smart::{SmartRuleGroup, SmartSort, MAX_SMART_LIMIT};
use prism_core::PrismError;
use prism_db::repos::playlists::{self as pl_repo, PlaylistAccess, PlaylistItems, PlaylistRow};
use prism_db::repos::profiles::{self as profiles_repo, ContentRestrictions, ProfileScope};
use prism_db::repos::{
    catalog as catalog_repo, markers as markers_repo, phase2 as phase2_repo, smart as smart_repo,
    users as users_repo,
};
use prism_protocol::{
    AddPlaylistItemsRequest, CreatePlaylistRequest, ItemRatingDto, ListeningStatsResponse,
    LoudnessDto, MediaItemSummaryDto, PlayHistoryEntryDto, PlaybackPreferencesDto,
    PlaylistCollaboratorDto, PlaylistDetailResponse, PlaylistDto, PlaylistEntryDto, PlaylistKind,
    PlaylistShelfDto, PlaylistVisibility, ReorderPlaylistRequest, ServerEvent,
    SetCollaboratorRequest, SetItemRatingRequest, SmartPlaylistPreviewRequest, TopEntryDto,
    UpdatePlaylistRequest, UpdateUserItemPrefsRequest, UserItemPrefsDto,
};
use serde::Deserialize;
use uuid::Uuid;

use crate::auth::AuthUser;
use crate::error::AppResult;
use crate::routes::catalog::enrich_summaries;
use crate::state::WorkerState;

const MAX_MANUAL_ITEMS_PER_REQUEST: usize = 500;

/// Viewer context for filtering playlist contents: accessible libraries + content restrictions.
pub(crate) struct Viewer {
    pub(crate) user_id: Uuid,
    /// The profile whose progress and ratings show (and count in smart playlists).
    pub(crate) scope: ProfileScope,
    pub(crate) libraries: Vec<Uuid>,
    pub(crate) restrictions: ContentRestrictions,
}

impl Viewer {
    pub(crate) async fn load(state: &WorkerState, auth: &AuthUser) -> AppResult<Self> {
        let scope = auth.scope(state).await?;
        Ok(Self {
            user_id: auth.user.id,
            scope,
            libraries: state.accessible_library_ids(&auth.user).await?,
            restrictions: profiles_repo::resolve_restrictions(
                state.db.pool(),
                auth.user.id,
                scope.profile_id,
            )
            .await?,
        })
    }

    pub(crate) fn history(&self) -> pl_repo::HistoryAccess<'_> {
        pl_repo::HistoryAccess::Viewer {
            scope: self.scope,
            libraries: &self.libraries,
            restrictions: &self.restrictions,
        }
    }

    pub(crate) async fn item(
        &self,
        state: &WorkerState,
        item_id: Uuid,
    ) -> AppResult<catalog_repo::MediaItemRow> {
        let item = catalog_repo::get_media_item(state.db.pool(), item_id)
            .await?
            .ok_or_else(|| PrismError::NotFound("item not found".into()))?;
        if !self.can_see(state, &item).await? {
            return Err(PrismError::NotFound("item not found".into()).into());
        }
        Ok(item)
    }

    pub(crate) async fn can_see(
        &self,
        state: &WorkerState,
        item: &catalog_repo::MediaItemRow,
    ) -> AppResult<bool> {
        Ok(self.libraries.contains(&item.library_id)
            && profiles_repo::item_allowed(state.db.pool(), item.id, &self.restrictions).await?)
    }

    /// The items among `ids` this viewer can see, keyed by id, in three queries at most. Missing
    /// and hidden ids are absent, so callers walk their own order and skip what isn't there.
    pub(crate) async fn visible_items(
        &self,
        state: &WorkerState,
        ids: &[Uuid],
    ) -> AppResult<HashMap<Uuid, catalog_repo::MediaItemRow>> {
        let items: Vec<_> = catalog_repo::get_media_items(state.db.pool(), ids)
            .await?
            .into_iter()
            .filter(|i| self.libraries.contains(&i.library_id))
            .collect();
        let candidates: Vec<Uuid> = items.iter().map(|i| i.id).collect();
        let allowed =
            profiles_repo::allowed_item_ids(state.db.pool(), &candidates, &self.restrictions)
                .await?;
        Ok(items
            .into_iter()
            .filter(|i| allowed.contains(&i.id))
            .map(|i| (i.id, i))
            .collect())
    }
}

/// `ids` in order, minus the ones `visible` doesn't hold, as rows ready for enrichment.
pub(crate) fn in_order(
    ids: impl IntoIterator<Item = Uuid>,
    visible: &HashMap<Uuid, catalog_repo::MediaItemRow>,
) -> Vec<catalog_repo::MediaItemRow> {
    ids.into_iter()
        .filter_map(|id| visible.get(&id).cloned())
        .collect()
}

fn parse_rules(row: &PlaylistRow) -> Option<SmartRuleGroup> {
    row.smart_rules
        .as_ref()
        .and_then(|v| serde_json::from_value(v.clone()).ok())
}

fn row_sort(row: &PlaylistRow) -> SmartSort {
    row.smart_sort
        .as_deref()
        .and_then(SmartSort::parse)
        .unwrap_or_default()
}

pub(crate) async fn smart_item_ids(
    state: &WorkerState,
    viewer: &Viewer,
    row: &PlaylistRow,
) -> AppResult<Vec<Uuid>> {
    let Some(rules) = parse_rules(row) else {
        return Ok(Vec::new());
    };
    Ok(smart_repo::evaluate(
        state.db.pool(),
        viewer.scope,
        &viewer.libraries,
        &viewer.restrictions,
        &rules,
        row_sort(row),
        row.smart_limit.map(|l| l.max(1) as u32),
    )
    .await?)
}

pub(crate) async fn playlist_preview(
    state: &WorkerState,
    viewer: &Viewer,
    row: &PlaylistRow,
    access: PlaylistAccess,
) -> AppResult<PlaylistShelfDto> {
    let smart_ids;
    let items = if row.kind == "smart" {
        smart_ids = smart_item_ids(state, viewer, row).await?;
        PlaylistItems::Smart(&smart_ids)
    } else {
        PlaylistItems::Manual(row.id)
    };
    let (count, duration, covers) = pl_repo::playlist_summary(
        state.db.pool(),
        items,
        &viewer.libraries,
        &viewer.restrictions,
    )
    .await?;
    Ok(PlaylistShelfDto {
        playlist: playlist_dto(state, row, access, count, duration).await?,
        cover_artifact_ids: row.cover_artifact_id.map_or(covers, |cover| vec![cover]),
    })
}

async fn playlist_dto(
    state: &WorkerState,
    row: &PlaylistRow,
    access: PlaylistAccess,
    item_count: i64,
    total_duration_ms: i64,
) -> AppResult<PlaylistDto> {
    let owner = users_repo::get_user_by_id(state.db.pool(), row.owner_user_id).await?;
    let collaborators = pl_repo::list_collaborators(state.db.pool(), row.id)
        .await?
        .into_iter()
        .map(|c| PlaylistCollaboratorDto {
            user_id: c.user_id,
            username: c.username,
            display_name: c.display_name,
            can_edit: c.can_edit,
        })
        .collect();
    let kind = if row.kind == "smart" {
        PlaylistKind::Smart
    } else {
        PlaylistKind::Manual
    };
    Ok(PlaylistDto {
        id: row.id,
        owner_user_id: row.owner_user_id,
        owner_display_name: owner.map(|u| u.display_name).unwrap_or_default(),
        name: row.name.clone(),
        description: row.description.clone(),
        kind,
        visibility: PlaylistVisibility::parse(&row.visibility),
        smart_rules: parse_rules(row),
        smart_sort: row.smart_sort.as_deref().and_then(SmartSort::parse),
        smart_limit: row.smart_limit.map(|l| l.max(0) as u32),
        can_edit: access.can_edit(),
        is_owner: access == PlaylistAccess::Owner,
        item_count,
        total_duration_ms,
        collaborators,
        updated_at: row.updated_at,
    })
}

async fn load_playlist(
    state: &WorkerState,
    auth: &AuthUser,
    playlist_id: Uuid,
) -> AppResult<(PlaylistRow, PlaylistAccess)> {
    let access = pl_repo::playlist_access(state.db.pool(), playlist_id, auth.user.id).await?;
    if !access.can_view() {
        // Do not reveal whether a private playlist exists.
        return Err(PrismError::NotFound("playlist not found".into()).into());
    }
    let row = pl_repo::get_playlist(state.db.pool(), playlist_id)
        .await?
        .ok_or_else(|| PrismError::NotFound("playlist not found".into()))?;
    Ok((row, access))
}

pub(crate) async fn summaries(
    state: &WorkerState,
    viewer: &Viewer,
    ids: &[Uuid],
) -> AppResult<Vec<(Uuid, MediaItemSummaryDto)>> {
    let visible = viewer.visible_items(state, ids).await?;
    let rows = in_order(ids.iter().copied(), &visible);
    let summaries = enrich_summaries(state, viewer.scope, &rows).await?;
    Ok(rows.iter().map(|r| r.id).zip(summaries).collect())
}

async fn detail(
    state: &WorkerState,
    viewer: &Viewer,
    row: &PlaylistRow,
    access: PlaylistAccess,
) -> AppResult<PlaylistDetailResponse> {
    let entries: Vec<PlaylistEntryDto> = if row.kind == "smart" {
        let ids = smart_item_ids(state, viewer, row).await?;
        summaries(state, viewer, &ids)
            .await?
            .into_iter()
            .enumerate()
            .map(|(i, (_, item))| PlaylistEntryDto {
                entry_id: None,
                position: i as i32,
                item,
                added_by_user_id: None,
            })
            .collect()
    } else {
        let rows = pl_repo::list_entries(state.db.pool(), row.id).await?;
        // Collaborators may add items from libraries this viewer cannot access: hide them.
        let ids: Vec<Uuid> = rows.iter().map(|e| e.item_id).collect();
        let visible = viewer.visible_items(state, &ids).await?;
        let rows: Vec<_> = rows
            .into_iter()
            .filter(|e| visible.contains_key(&e.item_id))
            .collect();
        let items = in_order(rows.iter().map(|e| e.item_id), &visible);
        let summaries = enrich_summaries(state, viewer.scope, &items).await?;
        rows.into_iter()
            .zip(summaries)
            .enumerate()
            .map(|(position, (entry, item))| PlaylistEntryDto {
                entry_id: Some(entry.id),
                position: position as i32,
                item,
                added_by_user_id: entry.added_by_user_id,
            })
            .collect()
    };
    let duration = entries
        .iter()
        .filter_map(|entry| entry.item.duration_ms)
        .sum();
    let playlist = playlist_dto(state, row, access, entries.len() as i64, duration).await?;
    Ok(PlaylistDetailResponse { playlist, entries })
}

fn validate_smart(rules: &SmartRuleGroup, limit: Option<u32>) -> AppResult<()> {
    rules.validate()?;
    if let Some(l) = limit {
        if l == 0 || l > MAX_SMART_LIMIT {
            return Err(PrismError::BadRequest(format!(
                "smart_limit must be 1..={MAX_SMART_LIMIT}"
            ))
            .into());
        }
    }
    Ok(())
}

/// Every item must exist, be playable audio/video, and be visible to the user adding it.
async fn check_addable(state: &WorkerState, viewer: &Viewer, item_ids: &[Uuid]) -> AppResult<()> {
    if item_ids.len() > MAX_MANUAL_ITEMS_PER_REQUEST {
        return Err(PrismError::BadRequest(format!(
            "at most {MAX_MANUAL_ITEMS_PER_REQUEST} items per request"
        ))
        .into());
    }
    for id in item_ids {
        let item = catalog_repo::get_media_item(state.db.pool(), *id)
            .await?
            .ok_or_else(|| PrismError::NotFound(format!("item {id}")))?;
        if !viewer.can_see(state, &item).await? {
            return Err(PrismError::NotFound(format!("item {id}")).into());
        }
        if !matches!(
            item.item_kind.as_str(),
            "track" | "audiobook" | "podcast_episode" | "movie" | "episode"
        ) {
            return Err(PrismError::BadRequest(format!(
                "{} items cannot be added to playlists",
                item.item_kind
            ))
            .into());
        }
    }
    Ok(())
}

pub async fn list_playlists(
    State(state): State<WorkerState>,
    auth: AuthUser,
) -> AppResult<Json<Vec<PlaylistDto>>> {
    let viewer = Viewer::load(&state, &auth).await?;
    let rows = pl_repo::list_playlists_for_user(state.db.pool(), auth.user.id).await?;
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let access = pl_repo::playlist_access(state.db.pool(), row.id, auth.user.id).await?;
        if access.can_view() {
            out.push(
                playlist_preview(&state, &viewer, &row, access)
                    .await?
                    .playlist,
            );
        }
    }
    Ok(Json(out))
}

pub async fn create_playlist(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Json(req): Json<CreatePlaylistRequest>,
) -> AppResult<Json<PlaylistDetailResponse>> {
    let name = req.name.trim();
    if name.is_empty() || name.len() > 200 {
        return Err(PrismError::BadRequest("playlist name must be 1-200 characters".into()).into());
    }
    let viewer = Viewer::load(&state, &auth).await?;
    let (kind, rules_json) = match req.kind {
        PlaylistKind::Smart => {
            let rules = req
                .smart_rules
                .as_ref()
                .ok_or_else(|| PrismError::BadRequest("smart playlists need smart_rules".into()))?;
            validate_smart(rules, req.smart_limit)?;
            (
                "smart",
                Some(serde_json::to_value(rules).map_err(|e| PrismError::Internal(e.to_string()))?),
            )
        }
        PlaylistKind::Manual => {
            check_addable(&state, &viewer, &req.item_ids).await?;
            ("manual", None)
        }
    };
    let row = pl_repo::create_playlist(
        state.db.pool(),
        auth.user.id,
        name,
        req.description.as_deref(),
        kind,
        req.visibility
            .unwrap_or(PlaylistVisibility::Private)
            .as_str(),
        rules_json.as_ref(),
        req.smart_sort.map(|s| s.as_str()),
        req.smart_limit.map(|l| l as i32),
    )
    .await?;
    if kind == "manual" && !req.item_ids.is_empty() {
        pl_repo::append_items(state.db.pool(), row.id, &req.item_ids, auth.user.id).await?;
    }
    Ok(Json(
        detail(&state, &viewer, &row, PlaylistAccess::Owner).await?,
    ))
}

pub async fn preview_smart_playlist(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Json(req): Json<SmartPlaylistPreviewRequest>,
) -> AppResult<Json<Vec<MediaItemSummaryDto>>> {
    validate_smart(&req.rules, req.limit)?;
    let viewer = Viewer::load(&state, &auth).await?;
    let ids = smart_repo::evaluate(
        state.db.pool(),
        viewer.scope,
        &viewer.libraries,
        &viewer.restrictions,
        &req.rules,
        req.sort.unwrap_or_default(),
        Some(req.limit.unwrap_or(200).min(MAX_SMART_LIMIT)),
    )
    .await?;
    Ok(Json(
        summaries(&state, &viewer, &ids)
            .await?
            .into_iter()
            .map(|(_, s)| s)
            .collect(),
    ))
}

pub async fn get_playlist(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path(playlist_id): Path<Uuid>,
) -> AppResult<Json<PlaylistDetailResponse>> {
    let (row, access) = load_playlist(&state, &auth, playlist_id).await?;
    let viewer = Viewer::load(&state, &auth).await?;
    Ok(Json(detail(&state, &viewer, &row, access).await?))
}

pub async fn update_playlist(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path(playlist_id): Path<Uuid>,
    Json(req): Json<UpdatePlaylistRequest>,
) -> AppResult<Json<PlaylistDetailResponse>> {
    let (row, access) = load_playlist(&state, &auth, playlist_id).await?;
    if access != PlaylistAccess::Owner {
        return Err(
            PrismError::Forbidden("only the owner can change playlist settings".into()).into(),
        );
    }
    let name = req
        .name
        .as_deref()
        .map(str::trim)
        .unwrap_or(&row.name)
        .to_string();
    if name.is_empty() || name.len() > 200 {
        return Err(PrismError::BadRequest("playlist name must be 1-200 characters".into()).into());
    }
    let rules_json = match &req.smart_rules {
        Some(rules) if row.kind == "smart" => {
            validate_smart(rules, req.smart_limit)?;
            Some(serde_json::to_value(rules).map_err(|e| PrismError::Internal(e.to_string()))?)
        }
        Some(_) => {
            return Err(PrismError::BadRequest("manual playlists have no rules".into()).into())
        }
        None => None,
    };
    if let Some(l) = req.smart_limit {
        if l == 0 || l > MAX_SMART_LIMIT {
            return Err(PrismError::BadRequest(format!(
                "smart_limit must be 1..={MAX_SMART_LIMIT}"
            ))
            .into());
        }
    }
    let description = req.description.clone().or(row.description.clone());
    let visibility = req
        .visibility
        .map(|v| v.as_str().to_string())
        .unwrap_or(row.visibility.clone());
    let sort = req
        .smart_sort
        .map(|s| s.as_str().to_string())
        .or(row.smart_sort.clone());
    let limit = req.smart_limit.map(|l| l as i32).or(row.smart_limit);
    let updated = pl_repo::update_playlist(
        state.db.pool(),
        playlist_id,
        &name,
        description.as_deref(),
        &visibility,
        rules_json.as_ref(),
        sort.as_deref(),
        limit,
    )
    .await?;
    state.emit(ServerEvent::PlaylistChanged { playlist_id });
    let viewer = Viewer::load(&state, &auth).await?;
    Ok(Json(detail(&state, &viewer, &updated, access).await?))
}

pub async fn delete_playlist(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path(playlist_id): Path<Uuid>,
) -> AppResult<Json<serde_json::Value>> {
    let (_, access) = load_playlist(&state, &auth, playlist_id).await?;
    if access != PlaylistAccess::Owner {
        return Err(PrismError::Forbidden("only the owner can delete a playlist".into()).into());
    }
    // Its members can't be looked up once it's gone.
    let members = crate::events::playlist_route(state.db.pool(), playlist_id).await?;
    pl_repo::delete_playlist(state.db.pool(), playlist_id).await?;
    state.emit_to(
        ServerEvent::PlaylistChanged { playlist_id },
        crate::events::Audience::Route(members),
    );
    Ok(Json(serde_json::json!({ "deleted": true })))
}

pub async fn add_playlist_items(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path(playlist_id): Path<Uuid>,
    Json(req): Json<AddPlaylistItemsRequest>,
) -> AppResult<Json<PlaylistDetailResponse>> {
    let (row, access) = load_playlist(&state, &auth, playlist_id).await?;
    if !access.can_edit() {
        return Err(PrismError::Forbidden("you cannot edit this playlist".into()).into());
    }
    let viewer = Viewer::load(&state, &auth).await?;
    check_addable(&state, &viewer, &req.item_ids).await?;
    pl_repo::append_items(state.db.pool(), playlist_id, &req.item_ids, auth.user.id).await?;
    state.emit(ServerEvent::PlaylistChanged { playlist_id });
    Ok(Json(detail(&state, &viewer, &row, access).await?))
}

pub async fn remove_playlist_entry(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path((playlist_id, entry_id)): Path<(Uuid, Uuid)>,
) -> AppResult<Json<PlaylistDetailResponse>> {
    let (row, access) = load_playlist(&state, &auth, playlist_id).await?;
    if !access.can_edit() {
        return Err(PrismError::Forbidden("you cannot edit this playlist".into()).into());
    }
    let viewer = Viewer::load(&state, &auth).await?;
    pl_repo::remove_entry(
        state.db.pool(),
        playlist_id,
        entry_id,
        &viewer.libraries,
        &viewer.restrictions,
    )
    .await?;
    state.emit(ServerEvent::PlaylistChanged { playlist_id });
    Ok(Json(detail(&state, &viewer, &row, access).await?))
}

pub async fn reorder_playlist(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path(playlist_id): Path<Uuid>,
    Json(req): Json<ReorderPlaylistRequest>,
) -> AppResult<Json<PlaylistDetailResponse>> {
    let (row, access) = load_playlist(&state, &auth, playlist_id).await?;
    if !access.can_edit() {
        return Err(PrismError::Forbidden("you cannot edit this playlist".into()).into());
    }
    let viewer = Viewer::load(&state, &auth).await?;
    pl_repo::reorder_entries(
        state.db.pool(),
        playlist_id,
        &req.entry_ids,
        &viewer.libraries,
        &viewer.restrictions,
    )
    .await?;
    state.emit(ServerEvent::PlaylistChanged { playlist_id });
    Ok(Json(detail(&state, &viewer, &row, access).await?))
}

pub async fn set_playlist_collaborator(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path(playlist_id): Path<Uuid>,
    Json(req): Json<SetCollaboratorRequest>,
) -> AppResult<Json<PlaylistDetailResponse>> {
    let (row, access) = load_playlist(&state, &auth, playlist_id).await?;
    if access != PlaylistAccess::Owner {
        return Err(PrismError::Forbidden("only the owner can manage collaborators".into()).into());
    }
    let user = users_repo::get_user_by_username(state.db.pool(), req.username.trim())
        .await?
        .ok_or_else(|| PrismError::NotFound(format!("user {}", req.username.trim())))?;
    if user.id == auth.user.id {
        return Err(PrismError::BadRequest("the owner is already a collaborator".into()).into());
    }
    pl_repo::set_collaborator(state.db.pool(), playlist_id, user.id, req.can_edit).await?;
    state.emit(ServerEvent::PlaylistChanged { playlist_id });
    let viewer = Viewer::load(&state, &auth).await?;
    Ok(Json(detail(&state, &viewer, &row, access).await?))
}

pub async fn remove_playlist_collaborator(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path((playlist_id, user_id)): Path<(Uuid, Uuid)>,
) -> AppResult<Json<serde_json::Value>> {
    let (_, access) = load_playlist(&state, &auth, playlist_id).await?;
    // The owner removes anyone; a collaborator may remove themselves.
    if access != PlaylistAccess::Owner && user_id != auth.user.id {
        return Err(PrismError::Forbidden("only the owner can manage collaborators".into()).into());
    }
    pl_repo::remove_collaborator(state.db.pool(), playlist_id, user_id).await?;
    state.emit(ServerEvent::PlaylistChanged { playlist_id });
    Ok(Json(serde_json::json!({ "removed": true })))
}

// ---- Ratings ---------------------------------------------------------------------------------

pub(crate) async fn visible_item(
    state: &WorkerState,
    auth: &AuthUser,
    item_id: Uuid,
) -> AppResult<catalog_repo::MediaItemRow> {
    Viewer::load(state, auth).await?.item(state, item_id).await
}

pub async fn get_item_rating(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path(item_id): Path<Uuid>,
) -> AppResult<Json<ItemRatingDto>> {
    visible_item(&state, &auth, item_id).await?;
    let scope = auth.scope(&state).await?;
    let (rating, favorite) = pl_repo::get_item_rating(state.db.pool(), scope, item_id)
        .await?
        .unwrap_or((None, false));
    Ok(Json(ItemRatingDto { rating, favorite }))
}

pub async fn set_item_rating(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path(item_id): Path<Uuid>,
    Json(req): Json<SetItemRatingRequest>,
) -> AppResult<Json<ItemRatingDto>> {
    visible_item(&state, &auth, item_id).await?;
    if let Some(r) = req.rating {
        if !(0..=5).contains(&r) {
            return Err(PrismError::BadRequest("rating must be 0-5".into()).into());
        }
    }
    let scope = auth.scope(&state).await?;
    pl_repo::set_item_rating(state.db.pool(), scope, item_id, req.rating, req.favorite).await?;
    let (rating, favorite) = pl_repo::get_item_rating(state.db.pool(), scope, item_id)
        .await?
        .unwrap_or((None, false));
    Ok(Json(ItemRatingDto { rating, favorite }))
}

// ---- History & stats --------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
pub struct HistoryQuery {
    pub kind: Option<String>,
    pub limit: Option<i64>,
}

pub async fn list_history(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Query(q): Query<HistoryQuery>,
) -> AppResult<Json<Vec<PlayHistoryEntryDto>>> {
    let kinds: Vec<String> = q
        .kind
        .as_deref()
        .map(|k| {
            k.split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default();
    // A sub-profile sees only its own plays; the main profile sees the whole account's.
    let viewer = Viewer::load(&state, &auth).await?;
    let rows = pl_repo::list_history(
        state.db.pool(),
        viewer.history(),
        &kinds,
        q.limit.unwrap_or(50).clamp(1, 500),
    )
    .await?;
    Ok(Json(
        history_entries(&state, viewer.scope, rows, Some(&viewer)).await?,
    ))
}

/// History rows as entries with their titles, carrying `scope`'s progress. With a viewer, rows for
/// titles they can't see are left out.
pub(crate) async fn history_entries(
    state: &WorkerState,
    scope: ProfileScope,
    rows: Vec<pl_repo::PlayHistoryRow>,
    viewer: Option<&Viewer>,
) -> AppResult<Vec<PlayHistoryEntryDto>> {
    let ids: Vec<Uuid> = rows.iter().map(|h| h.item_id).collect();
    let found: HashMap<Uuid, catalog_repo::MediaItemRow> = match viewer {
        Some(v) => v.visible_items(state, &ids).await?,
        None => catalog_repo::get_media_items(state.db.pool(), &ids)
            .await?
            .into_iter()
            .map(|i| (i.id, i))
            .collect(),
    };
    let rows: Vec<_> = rows
        .into_iter()
        .filter(|h| found.contains_key(&h.item_id))
        .collect();
    let items = in_order(rows.iter().map(|h| h.item_id), &found);
    let summaries = enrich_summaries(state, scope, &items).await?;
    Ok(rows
        .into_iter()
        .zip(summaries)
        .map(|(h, item)| PlayHistoryEntryDto {
            id: h.id,
            item,
            context: h.context,
            started_at: h.started_at,
            ended_at: h.ended_at,
            played_ms: h.played_ms,
            pages_read: h.pages_read,
            completed: h.completed,
        })
        .collect())
}

#[derive(Debug, Deserialize)]
pub struct StatsQuery {
    pub range: Option<String>,
}

pub async fn listening_stats(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Query(q): Query<StatsQuery>,
) -> AppResult<Json<ListeningStatsResponse>> {
    let range = q.range.unwrap_or_else(|| "month".into());
    let since = match range.as_str() {
        "week" => Utc::now() - Duration::days(7),
        "month" => Utc::now() - Duration::days(30),
        "year" => Utc::now() - Duration::days(365),
        "all" => chrono::DateTime::<Utc>::UNIX_EPOCH,
        other => return Err(PrismError::BadRequest(format!("unknown range {other}")).into()),
    };
    let viewer = Viewer::load(&state, &auth).await?;
    let access = viewer.history();
    let (played_ms, tracks_played) =
        pl_repo::listening_since(state.db.pool(), access, since).await?;
    let top = |rows: Vec<pl_repo::TopEntryRow>| {
        rows.into_iter()
            .map(|r| TopEntryDto {
                label: r.key,
                item_id: r.item_id,
                play_count: r.play_count,
                played_ms: r.played_ms,
            })
            .collect::<Vec<_>>()
    };
    Ok(Json(ListeningStatsResponse {
        range,
        since,
        minutes_listened: played_ms / 60_000,
        tracks_played,
        top_artists: top(pl_repo::top_artists(state.db.pool(), access, since, 10).await?),
        top_tracks: top(pl_repo::top_tracks(state.db.pool(), access, since, 10).await?),
    }))
}

/// Called from the progress endpoint: accumulates listening/watching time into play history.
/// Pings ~5 s apart merge into one session row (10 min window); jumps (seeks) don't count.
pub async fn record_progress_history(
    state: &WorkerState,
    scope: ProfileScope,
    item: &catalog_repo::MediaItemRow,
    previous_position_ms: Option<i64>,
    new_position_ms: i64,
    playback_rate: f32,
    completed: bool,
) -> prism_core::Result<()> {
    if !matches!(
        item.item_kind.as_str(),
        "track"
            | "audiobook"
            | "podcast_episode"
            | "movie"
            | "episode"
            | "unclassified_video"
            | "unclassified_audio"
    ) {
        return Ok(());
    }
    let delta = match previous_position_ms {
        Some(prev) => new_position_ms - prev,
        None => 0,
    };
    // Generous bound: 2 min of media between pings at up to 3x speed; anything else is a seek.
    let max = (120_000.0 * playback_rate.clamp(0.25, 3.0) as f64) as i64;
    let played = if (0..=max).contains(&delta) { delta } else { 0 };
    pl_repo::accumulate_play(
        state.db.pool(),
        scope.user_id,
        scope.profile_id,
        item.id,
        &item.item_kind,
        "direct",
        played,
        0,
        completed,
        600,
    )
    .await?;
    Ok(())
}

// ---- Loudness & preferences ---------------------------------------------------------------------

pub async fn get_item_loudness(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path(item_id): Path<Uuid>,
) -> AppResult<Json<Option<LoudnessDto>>> {
    visible_item(&state, &auth, item_id).await?;
    if let Some(t) = phase2_repo::get_music_track_details(state.db.pool(), item_id).await? {
        if t.replaygain_track_db.is_some() || t.replaygain_album_db.is_some() {
            return Ok(Json(Some(LoudnessDto {
                method: "tags".into(),
                integrated_lufs: None,
                true_peak_dbtp: None,
                track_gain_db: t.replaygain_track_db,
                album_gain_db: t.replaygain_album_db,
            })));
        }
    }
    let files = catalog_repo::list_media_files_for_item(state.db.pool(), item_id).await?;
    for f in files.iter().filter(|f| f.role == "primary") {
        if let Some(l) = markers_repo::get_loudness(state.db.pool(), f.source_object_id).await? {
            return Ok(Json(Some(LoudnessDto {
                method: l.method,
                integrated_lufs: l.integrated_lufs,
                true_peak_dbtp: l.true_peak_dbtp,
                track_gain_db: l.track_gain_db,
                album_gain_db: l.album_gain_db,
            })));
        }
    }
    Ok(Json(None))
}

fn prefs_from_json(v: &serde_json::Value) -> PlaybackPreferencesDto {
    let p = v.get("playback").cloned().unwrap_or_default();
    PlaybackPreferencesDto {
        auto_skip_intro: p
            .get("auto_skip_intro")
            .and_then(|x| x.as_bool())
            .unwrap_or(false),
        auto_skip_credits: p
            .get("auto_skip_credits")
            .and_then(|x| x.as_bool())
            .unwrap_or(false),
        normalization: p
            .get("normalization")
            .and_then(|x| x.as_str())
            .filter(|s| matches!(*s, "track" | "album" | "off"))
            .unwrap_or("track")
            .to_string(),
    }
}

pub async fn get_playback_preferences(
    State(state): State<WorkerState>,
    auth: AuthUser,
) -> AppResult<Json<PlaybackPreferencesDto>> {
    let prefs = users_repo::get_user_preferences(state.db.pool(), auth.user.id).await?;
    Ok(Json(prefs_from_json(&prefs)))
}

pub async fn set_playback_preferences(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Json(req): Json<PlaybackPreferencesDto>,
) -> AppResult<Json<PlaybackPreferencesDto>> {
    if !matches!(req.normalization.as_str(), "track" | "album" | "off") {
        return Err(
            PrismError::BadRequest("normalization must be track, album or off".into()).into(),
        );
    }
    let patch = serde_json::json!({ "playback": {
        "auto_skip_intro": req.auto_skip_intro,
        "auto_skip_credits": req.auto_skip_credits,
        "normalization": req.normalization,
    }});
    let prefs = users_repo::merge_user_preferences(state.db.pool(), auth.user.id, &patch).await?;
    Ok(Json(prefs_from_json(&prefs)))
}

async fn ensure_item_visible_for_prefs(
    state: &WorkerState,
    auth: &AuthUser,
    item_id: Uuid,
) -> Result<(ProfileScope, String), PrismError> {
    let row = catalog_repo::get_media_item(state.db.pool(), item_id)
        .await?
        .ok_or_else(|| PrismError::NotFound("media item not found".into()))?;
    if !users_repo::check_library_access(state.db.pool(), &auth.user, row.library_id, false).await?
    {
        return Err(PrismError::Forbidden("no access to library".into()));
    }
    let restrictions = auth.restrictions(state).await?;
    if !profiles_repo::item_allowed(state.db.pool(), item_id, &restrictions).await? {
        return Err(PrismError::Forbidden(
            "this item is restricted for the active profile".into(),
        ));
    }
    Ok((
        ProfileScope::new(auth.user.id, restrictions.profile_id),
        row.item_kind,
    ))
}

pub async fn get_user_item_prefs(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path(item_id): Path<Uuid>,
) -> AppResult<Json<UserItemPrefsDto>> {
    let (scope, _) = ensure_item_visible_for_prefs(&state, &auth, item_id).await?;
    let row = users_repo::get_user_item_prefs(state.db.pool(), scope, item_id).await?;
    Ok(Json(UserItemPrefsDto {
        playback_rate: row.playback_rate,
        skip_silence: row.skip_silence,
        audio_language: row.audio_language,
        subtitle_language: row.subtitle_language,
    }))
}

pub async fn set_user_item_prefs(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path(item_id): Path<Uuid>,
    Json(req): Json<UpdateUserItemPrefsRequest>,
) -> AppResult<Json<UserItemPrefsDto>> {
    let (scope, kind) = ensure_item_visible_for_prefs(&state, &auth, item_id).await?;
    if req.audio_language.is_some() || req.subtitle_language.is_some() {
        if req.expected_profile_key != Some(scope.key()) {
            return Err(PrismError::Conflict("The active profile has changed.".into()).into());
        }
        if kind != "series" {
            return Err(PrismError::BadRequest("Choose a TV series.".into()).into());
        }
    }
    let language = |tag: &str| {
        crate::sidecar_subs::track_language(tag)
            .ok_or_else(|| PrismError::BadRequest("Invalid track language.".into()))
    };
    let audio_language = req.audio_language.as_deref().map(language).transpose()?;
    let subtitle_language = match req.subtitle_language.as_deref() {
        Some("off") => Some("off".to_owned()),
        tag => tag.map(language).transpose()?,
    };
    if let Some(rate) = req.playback_rate {
        if !rate.is_finite() || !(0.5..=3.0).contains(&rate) {
            return Err(
                PrismError::BadRequest("playback_rate must be between 0.5 and 3.0".into()).into(),
            );
        }
    }
    let row = users_repo::upsert_user_item_prefs(
        state.db.pool(),
        scope,
        item_id,
        req.playback_rate,
        req.skip_silence,
        audio_language.as_deref(),
        subtitle_language.as_deref(),
    )
    .await?;
    Ok(Json(UserItemPrefsDto {
        playback_rate: row.playback_rate,
        skip_silence: row.skip_silence,
        audio_language: row.audio_language,
        subtitle_language: row.subtitle_language,
    }))
}

/// Admin: enqueue R128 analysis for every track without ReplayGain tags or a measurement.
pub async fn analyze_missing_loudness(
    State(state): State<WorkerState>,
    auth: AuthUser,
) -> AppResult<Json<serde_json::Value>> {
    if !(auth.user.is_admin || auth.user.is_owner) {
        return Err(PrismError::Forbidden("admin only".into()).into());
    }
    let missing = markers_repo::list_tracks_missing_loudness(state.db.pool(), 10_000).await?;
    let mut seen = HashSet::new();
    let mut enqueued = 0;
    for (source_object_id, item_id) in missing {
        if seen.insert(source_object_id)
            && crate::analysis::enqueue_loudness_job(&state, source_object_id, item_id).await?
        {
            enqueued += 1;
        }
    }
    Ok(Json(serde_json::json!({ "enqueued": enqueued })))
}
