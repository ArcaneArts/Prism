//! Collections / Box Sets. Every collection is shared with everyone on the server: TMDB and
//! auto-found series, and the ones people make. Items are always filtered by library access and
//! the caller's content restrictions, and a collection with no item the caller can see is hidden
//! (except an empty one the caller can fill). Owners and admins change a collection; collections
//! Prism made are admin-only, and deleting one keeps it from being made again.
//!
//! The 2x2 cover is drawn by clients from `cover`: the first four visible items' posters, taken
//! fresh on every request, so it follows additions, removals and reordering with nothing cached.

use std::collections::HashMap;

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use prism_core::PrismError;
use prism_db::repos::collections::{self as collections_repo, CollectionRow};
use prism_db::repos::profiles::visibility_predicate;
use prism_protocol::{
    CollectionCoverDto, CollectionDetailResponse, CollectionDto, CollectionItemRequest,
    ReorderCollectionRequest, UpdateCollectionRequest, UpsertCollectionRequest,
};
use uuid::Uuid;

use crate::auth::AuthUser;
use crate::error::AppResult;
use crate::routes::appearance::{check_picture, color_patch};
use crate::routes::playlists::{summaries, Viewer};
use crate::state::WorkerState;

/// Who is asking, and what they may change.
struct Caller {
    viewer: Viewer,
    is_admin: bool,
    /// Sub-profiles browse collections but don't change them.
    main_profile: bool,
}

impl Caller {
    async fn load(state: &WorkerState, auth: &AuthUser) -> AppResult<Self> {
        Ok(Self {
            viewer: Viewer::load(state, auth).await?,
            is_admin: auth.user.is_admin || auth.user.is_owner,
            main_profile: auth.active_profile_id(state).await?.is_none(),
        })
    }

    fn can_edit(&self, row: &CollectionRow) -> bool {
        self.main_profile
            && match row.owner_user_id {
                Some(owner) => owner == self.viewer.user_id || self.is_admin,
                None => self.is_admin,
            }
    }

    /// Shown when the caller sees some of its items, or it's empty and theirs to fill.
    fn shows(&self, row: &CollectionRow, visible: i64) -> bool {
        visible > 0 || (row.item_count == 0 && self.can_edit(row))
    }
}

fn to_dto(
    row: &CollectionRow,
    item_count: i64,
    cover: Vec<CollectionCoverDto>,
    can_edit: bool,
) -> CollectionDto {
    CollectionDto {
        id: row.id,
        name: row.name.clone(),
        overview: row.overview.clone(),
        kind: row.kind.clone(),
        tmdb_collection_id: row.tmdb_collection_id.clone(),
        poster_artifact_id: row.poster_artifact_id,
        backdrop_artifact_id: row.backdrop_artifact_id,
        item_count,
        image_artifact_id: row.image_artifact_id,
        color: row.color.clone(),
        owner_user_id: row.owner_user_id,
        owner_name: row.owner_name.clone(),
        cover,
        can_edit,
    }
}

/// Visible-item counts per collection for the caller.
async fn visible_counts(state: &WorkerState, viewer: &Viewer) -> AppResult<HashMap<Uuid, i64>> {
    let (rank, unrated) = viewer.restrictions.sql_binds();
    let rows: Vec<(Uuid, i64)> = sqlx::query_as(&format!(
        "SELECT ci.collection_id, COUNT(*) FROM collection_items ci JOIN media_items i ON i.id = ci.item_id
         WHERE i.library_id = ANY($1) AND {} GROUP BY ci.collection_id",
        visibility_predicate("i.id", 2)
    ))
    .bind(&viewer.libraries)
    .bind(rank)
    .bind(unrated)
    .fetch_all(state.db.pool())
    .await
    .map_err(|e| PrismError::Database(format!("collection counts: {e}")))?;
    Ok(rows.into_iter().collect())
}

/// The first four visible items of each collection (or just `only`), with their posters (an
/// episode's falls back to its season's, then its show's).
async fn covers(
    state: &WorkerState,
    viewer: &Viewer,
    only: Option<Uuid>,
) -> AppResult<HashMap<Uuid, Vec<CollectionCoverDto>>> {
    let (rank, unrated) = viewer.restrictions.sql_binds();
    let rows: Vec<(Uuid, Uuid, String, Option<Uuid>)> = sqlx::query_as(&format!(
        "SELECT collection_id, item_id, title, poster FROM (
            SELECT ci.collection_id, i.id AS item_id, i.title,
                   COALESCE(i.poster_artifact_id, p.poster_artifact_id, gp.poster_artifact_id) AS poster,
                   ROW_NUMBER() OVER (PARTITION BY ci.collection_id
                                      ORDER BY ci.position, i.year NULLS LAST, i.sort_title) AS n
            FROM collection_items ci
            JOIN media_items i ON i.id = ci.item_id
            LEFT JOIN media_items p ON p.id = i.parent_id
            LEFT JOIN media_items gp ON gp.id = p.parent_id
            WHERE i.library_id = ANY($1) AND {} AND ($4::uuid IS NULL OR ci.collection_id = $4)
         ) t WHERE n <= 4 ORDER BY collection_id, n",
        visibility_predicate("i.id", 2)
    ))
    .bind(&viewer.libraries)
    .bind(rank)
    .bind(unrated)
    .bind(only)
    .fetch_all(state.db.pool())
    .await
    .map_err(|e| PrismError::Database(format!("collection covers: {e}")))?;
    let mut out: HashMap<Uuid, Vec<CollectionCoverDto>> = HashMap::new();
    for (collection, item_id, title, poster) in rows {
        out.entry(collection).or_default().push(CollectionCoverDto {
            item_id,
            title,
            poster_artifact_id: poster,
        });
    }
    Ok(out)
}

/// Owner, or an admin acting as the main profile; collections Prism made are admin-only.
fn writable(caller: &Caller, row: &CollectionRow) -> AppResult<()> {
    if !caller.main_profile {
        return Err(PrismError::Forbidden(
            "switch to the account's main profile to edit collections".into(),
        )
        .into());
    }
    if !caller.can_edit(row) {
        return Err(PrismError::Forbidden(
            "only the collection's owner or an admin can change it".into(),
        )
        .into());
    }
    Ok(())
}

/// Collections the caller can see. The Watch home row leaves out empty ones
/// (`with_empty_own` false); the Collections tab lists the caller's empty ones too.
pub(crate) async fn visible_collections(
    state: &WorkerState,
    auth: &AuthUser,
    lib_ids: &[Uuid],
    with_empty_own: bool,
) -> AppResult<Vec<CollectionDto>> {
    let mut caller = Caller::load(state, auth).await?;
    caller.viewer.libraries.retain(|l| lib_ids.contains(l));
    let counts = visible_counts(state, &caller.viewer).await?;
    let mut covers = covers(state, &caller.viewer, None).await?;
    let mut out = Vec::new();
    for row in collections_repo::list_all_collections(state.db.pool()).await? {
        let n = counts.get(&row.id).copied().unwrap_or(0);
        let shown = if with_empty_own {
            caller.shows(&row, n)
        } else {
            n > 0
        };
        if shown {
            let cover = covers.remove(&row.id).unwrap_or_default();
            out.push(to_dto(&row, n, cover, caller.can_edit(&row)));
        }
    }
    Ok(out)
}

async fn load(state: &WorkerState, id: Uuid) -> AppResult<CollectionRow> {
    Ok(collections_repo::get_collection(state.db.pool(), id)
        .await?
        .ok_or_else(|| PrismError::NotFound("collection not found".into()))?)
}

async fn detail(
    state: &WorkerState,
    caller: &Caller,
    row: &CollectionRow,
) -> AppResult<CollectionDetailResponse> {
    let ids = collections_repo::list_collection_item_ids(state.db.pool(), row.id).await?;
    let items: Vec<_> = summaries(state, &caller.viewer, &ids)
        .await?
        .into_iter()
        .map(|(_, s)| s)
        .collect();
    let cover = covers(state, &caller.viewer, Some(row.id))
        .await?
        .remove(&row.id)
        .unwrap_or_default();
    Ok(CollectionDetailResponse {
        collection: to_dto(row, items.len() as i64, cover, caller.can_edit(row)),
        items,
    })
}

/// Adds items the caller can see (others are rejected so ids cannot be probed).
async fn add_items(
    state: &WorkerState,
    auth: &AuthUser,
    collection_id: Uuid,
    item_ids: &[Uuid],
) -> AppResult<()> {
    let viewer = Viewer::load(state, auth).await?;
    for id in item_ids {
        let item = prism_db::repos::catalog::get_media_item(state.db.pool(), *id).await?;
        let Some(item) = item.filter(|i| {
            matches!(
                i.item_kind.as_str(),
                "movie" | "series" | "episode" | "unclassified_video"
            )
        }) else {
            return Err(PrismError::BadRequest(format!(
                "item {id} cannot be added to a collection"
            ))
            .into());
        };
        if !viewer.can_see(state, &item).await? {
            return Err(PrismError::NotFound(format!("item {id} not found")).into());
        }
        collections_repo::add_collection_item(state.db.pool(), collection_id, *id, None).await?;
    }
    Ok(())
}

fn validate_name(name: &str) -> AppResult<()> {
    let n = name.trim();
    if n.is_empty() || n.chars().count() > 120 {
        return Err(
            PrismError::BadRequest("collection name must be 1–120 characters".into()).into(),
        );
    }
    Ok(())
}

pub async fn list_collections(
    State(state): State<WorkerState>,
    auth: AuthUser,
) -> AppResult<Json<Vec<CollectionDto>>> {
    let libs = state.accessible_library_ids(&auth.user).await?;
    Ok(Json(visible_collections(&state, &auth, &libs, true).await?))
}

pub async fn create_collection(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Json(req): Json<UpsertCollectionRequest>,
) -> AppResult<(StatusCode, Json<CollectionDetailResponse>)> {
    let caller = Caller::load(&state, &auth).await?;
    if !caller.main_profile {
        return Err(PrismError::Forbidden(
            "switch to the account's main profile to create collections".into(),
        )
        .into());
    }
    validate_name(&req.name)?;
    let row = collections_repo::create_collection(
        state.db.pool(),
        Some(auth.user.id),
        &req.name,
        req.overview.as_deref(),
    )
    .await?;
    if let Err(e) = add_items(&state, &auth, row.id, &req.item_ids).await {
        collections_repo::delete_collection(state.db.pool(), row.id).await?;
        return Err(e);
    }
    let row = load(&state, row.id).await?;
    Ok((
        StatusCode::CREATED,
        Json(detail(&state, &caller, &row).await?),
    ))
}

pub async fn get_collection(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path(collection_id): Path<Uuid>,
) -> AppResult<Json<CollectionDetailResponse>> {
    let caller = Caller::load(&state, &auth).await?;
    let row = load(&state, collection_id).await?;
    let d = detail(&state, &caller, &row).await?;
    if !caller.shows(&row, d.items.len() as i64) {
        return Err(PrismError::NotFound("collection not found".into()).into());
    }
    Ok(Json(d))
}

/// Renames it and adds `item_ids` (the older full update; see [`patch_collection`]).
pub async fn update_collection(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path(collection_id): Path<Uuid>,
    Json(req): Json<UpsertCollectionRequest>,
) -> AppResult<Json<CollectionDetailResponse>> {
    let caller = Caller::load(&state, &auth).await?;
    let row = load(&state, collection_id).await?;
    writable(&caller, &row)?;
    validate_name(&req.name)?;
    collections_repo::update_collection(
        state.db.pool(),
        collection_id,
        &req.name,
        req.overview.as_deref(),
    )
    .await?;
    add_items(&state, &auth, collection_id, &req.item_ids).await?;
    let row = load(&state, collection_id).await?;
    Ok(Json(detail(&state, &caller, &row).await?))
}

/// `PATCH /api/v1/collections/{id}`: name, description, picture and color.
pub async fn patch_collection(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path(collection_id): Path<Uuid>,
    Json(req): Json<UpdateCollectionRequest>,
) -> AppResult<Json<CollectionDetailResponse>> {
    let caller = Caller::load(&state, &auth).await?;
    let row = load(&state, collection_id).await?;
    writable(&caller, &row)?;
    if let Some(name) = &req.name {
        validate_name(name)?;
    }
    check_picture(&state, req.image_artifact_id).await?;
    let color = color_patch(req.color.clone())?;
    let overview = req
        .overview
        .as_ref()
        .map(|o| o.as_deref().map(str::trim).filter(|o| !o.is_empty()));
    collections_repo::update_collection_fields(
        state.db.pool(),
        collection_id,
        req.name.as_deref(),
        overview,
        req.image_artifact_id,
        color.as_ref().map(|c| c.as_deref()),
    )
    .await?;
    let row = load(&state, collection_id).await?;
    Ok(Json(detail(&state, &caller, &row).await?))
}

/// `PUT /api/v1/collections/{id}/order`.
pub async fn reorder_collection(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path(collection_id): Path<Uuid>,
    Json(req): Json<ReorderCollectionRequest>,
) -> AppResult<Json<CollectionDetailResponse>> {
    let caller = Caller::load(&state, &auth).await?;
    let row = load(&state, collection_id).await?;
    writable(&caller, &row)?;
    collections_repo::reorder_collection(state.db.pool(), collection_id, &req.item_ids).await?;
    let row = load(&state, collection_id).await?;
    Ok(Json(detail(&state, &caller, &row).await?))
}

/// Deletes it. One Prism made (TMDB or an auto-found series) isn't made again by later scans.
pub async fn delete_collection(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path(collection_id): Path<Uuid>,
) -> AppResult<StatusCode> {
    let caller = Caller::load(&state, &auth).await?;
    let row = load(&state, collection_id).await?;
    writable(&caller, &row)?;
    if let Some(key) = collections_repo::dismiss_key(&row) {
        collections_repo::dismiss(state.db.pool(), &key, &row.name, Some(auth.user.id)).await?;
    }
    collections_repo::delete_collection(state.db.pool(), collection_id).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn add_collection_item(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path(collection_id): Path<Uuid>,
    Json(req): Json<CollectionItemRequest>,
) -> AppResult<Json<CollectionDetailResponse>> {
    let caller = Caller::load(&state, &auth).await?;
    let row = load(&state, collection_id).await?;
    writable(&caller, &row)?;
    add_items(&state, &auth, collection_id, &[req.item_id]).await?;
    if let Some(pos) = req.position {
        collections_repo::add_collection_item(
            state.db.pool(),
            collection_id,
            req.item_id,
            Some(pos),
        )
        .await?;
    }
    let row = load(&state, collection_id).await?;
    Ok(Json(detail(&state, &caller, &row).await?))
}

pub async fn remove_collection_item(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path((collection_id, item_id)): Path<(Uuid, Uuid)>,
) -> AppResult<StatusCode> {
    let caller = Caller::load(&state, &auth).await?;
    let row = load(&state, collection_id).await?;
    writable(&caller, &row)?;
    collections_repo::remove_collection_item(state.db.pool(), collection_id, item_id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `GET /api/v1/items/{item_id}/collections`: the collections a title is part of, each with its
/// titles, for "Part of …" on its page. Only collections whose listing shows this title count.
pub async fn item_collections(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path(item_id): Path<Uuid>,
) -> AppResult<Json<Vec<CollectionDetailResponse>>> {
    let caller = Caller::load(&state, &auth).await?;
    let mut out = Vec::new();
    for row in collections_repo::collections_for_item(state.db.pool(), item_id).await? {
        let d = detail(&state, &caller, &row).await?;
        if d.items.iter().any(|i| i.id == item_id) {
            out.push(d);
        }
    }
    // Series first (they're what "Part of" usually means), then by name.
    out.sort_by(|a, b| {
        (
            a.collection.kind == "manual",
            a.collection.name.to_lowercase(),
        )
            .cmp(&(
                b.collection.kind == "manual",
                b.collection.name.to_lowercase(),
            ))
    });
    Ok(Json(out))
}
