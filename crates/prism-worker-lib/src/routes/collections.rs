//! Collections / Box Sets. TMDB-grouped and admin-created collections are shared; collections
//! created by other users are private to their owner. Items are always filtered by library
//! access and the caller's content restrictions, and a collection with no visible item is hidden.

use std::collections::HashMap;

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use prism_core::PrismError;
use prism_db::repos::collections::{self as collections_repo, CollectionRow};
use prism_db::repos::profiles::visibility_predicate;
use prism_protocol::{
    CollectionDetailResponse, CollectionDto, CollectionItemRequest, UpsertCollectionRequest,
};
use uuid::Uuid;

use crate::auth::AuthUser;
use crate::error::AppResult;
use crate::routes::playlists::{summaries, Viewer};
use crate::state::WorkerState;

fn to_dto(row: &CollectionRow, item_count: i64) -> CollectionDto {
    CollectionDto {
        id: row.id,
        name: row.name.clone(),
        overview: row.overview.clone(),
        kind: row.kind.clone(),
        tmdb_collection_id: row.tmdb_collection_id.clone(),
        poster_artifact_id: row.poster_artifact_id,
        backdrop_artifact_id: row.backdrop_artifact_id,
        item_count,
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

/// Shared (TMDB / admin-owned) collections plus the caller's own.
async fn readable(state: &WorkerState, user_id: Uuid, row: &CollectionRow) -> AppResult<bool> {
    let Some(owner) = row.owner_user_id else {
        return Ok(true);
    };
    if owner == user_id {
        return Ok(true);
    }
    let admin: Option<bool> =
        sqlx::query_scalar("SELECT is_admin OR is_owner FROM users WHERE id = $1")
            .bind(owner)
            .fetch_optional(state.db.pool())
            .await
            .map_err(|e| PrismError::Database(format!("collection owner: {e}")))?;
    Ok(admin.unwrap_or(false))
}

/// Owner, or an admin acting as the main profile; TMDB collections are admin-only.
async fn writable(state: &WorkerState, auth: &AuthUser, row: &CollectionRow) -> AppResult<()> {
    if auth.active_profile_id(state).await?.is_some() {
        return Err(PrismError::Forbidden(
            "switch to the account's main profile to edit collections".into(),
        )
        .into());
    }
    let is_admin = auth.user.is_admin || auth.user.is_owner;
    let ok = match row.owner_user_id {
        Some(owner) => owner == auth.user.id || is_admin,
        None => is_admin,
    };
    if !ok {
        return Err(PrismError::Forbidden(
            "only the collection's owner or an admin can change it".into(),
        )
        .into());
    }
    Ok(())
}

/// Collections for the Watch home row (and `GET /collections`).
pub(crate) async fn visible_collections(
    state: &WorkerState,
    auth: &AuthUser,
    lib_ids: &[Uuid],
) -> AppResult<Vec<CollectionDto>> {
    let mut viewer = Viewer::load(state, auth).await?;
    viewer.libraries.retain(|l| lib_ids.contains(l));
    let counts = visible_counts(state, &viewer).await?;
    let mut out = Vec::new();
    for row in collections_repo::list_collections(state.db.pool(), &viewer.libraries).await? {
        let n = counts.get(&row.id).copied().unwrap_or(0);
        if n > 0 && readable(state, auth.user.id, &row).await? {
            out.push(to_dto(&row, n));
        }
    }
    Ok(out)
}

async fn load_readable(state: &WorkerState, auth: &AuthUser, id: Uuid) -> AppResult<CollectionRow> {
    let row = collections_repo::get_collection(state.db.pool(), id)
        .await?
        .ok_or_else(|| PrismError::NotFound("collection not found".into()))?;
    if !readable(state, auth.user.id, &row).await? {
        return Err(PrismError::NotFound("collection not found".into()).into());
    }
    Ok(row)
}

async fn detail(
    state: &WorkerState,
    auth: &AuthUser,
    row: &CollectionRow,
) -> AppResult<CollectionDetailResponse> {
    let viewer = Viewer::load(state, auth).await?;
    let ids = collections_repo::list_collection_item_ids(state.db.pool(), row.id).await?;
    let items: Vec<_> = summaries(state, &viewer, &ids)
        .await?
        .into_iter()
        .map(|(_, s)| s)
        .collect();
    Ok(CollectionDetailResponse {
        collection: to_dto(row, items.len() as i64),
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
    Ok(Json(visible_collections(&state, &auth, &libs).await?))
}

pub async fn create_collection(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Json(req): Json<UpsertCollectionRequest>,
) -> AppResult<(StatusCode, Json<CollectionDetailResponse>)> {
    if auth.active_profile_id(&state).await?.is_some() {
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
    Ok((
        StatusCode::CREATED,
        Json(detail(&state, &auth, &row).await?),
    ))
}

pub async fn get_collection(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path(collection_id): Path<Uuid>,
) -> AppResult<Json<CollectionDetailResponse>> {
    let row = load_readable(&state, &auth, collection_id).await?;
    let d = detail(&state, &auth, &row).await?;
    if d.items.is_empty() {
        return Err(PrismError::NotFound("collection not found".into()).into());
    }
    Ok(Json(d))
}

pub async fn update_collection(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path(collection_id): Path<Uuid>,
    Json(req): Json<UpsertCollectionRequest>,
) -> AppResult<Json<CollectionDetailResponse>> {
    let row = load_readable(&state, &auth, collection_id).await?;
    writable(&state, &auth, &row).await?;
    validate_name(&req.name)?;
    collections_repo::update_collection(
        state.db.pool(),
        collection_id,
        &req.name,
        req.overview.as_deref(),
    )
    .await?;
    add_items(&state, &auth, collection_id, &req.item_ids).await?;
    let row = load_readable(&state, &auth, collection_id).await?;
    Ok(Json(detail(&state, &auth, &row).await?))
}

pub async fn delete_collection(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path(collection_id): Path<Uuid>,
) -> AppResult<StatusCode> {
    let row = load_readable(&state, &auth, collection_id).await?;
    writable(&state, &auth, &row).await?;
    collections_repo::delete_collection(state.db.pool(), collection_id).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn add_collection_item(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path(collection_id): Path<Uuid>,
    Json(req): Json<CollectionItemRequest>,
) -> AppResult<Json<CollectionDetailResponse>> {
    let row = load_readable(&state, &auth, collection_id).await?;
    writable(&state, &auth, &row).await?;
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
    Ok(Json(detail(&state, &auth, &row).await?))
}

pub async fn remove_collection_item(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path((collection_id, item_id)): Path<(Uuid, Uuid)>,
) -> AppResult<StatusCode> {
    let row = load_readable(&state, &auth, collection_id).await?;
    writable(&state, &auth, &row).await?;
    collections_repo::remove_collection_item(state.db.pool(), collection_id, item_id).await?;
    Ok(StatusCode::NO_CONTENT)
}
