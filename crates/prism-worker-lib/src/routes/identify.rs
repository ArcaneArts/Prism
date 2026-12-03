use axum::extract::{Path, Query, State};
use axum::Json;
use prism_core::{ItemKind, PrismError};
use prism_db::repos::{catalog as catalog_repo, users as users_repo};
use prism_media::parse_video_filename;
use prism_protocol::{
    IdentifyCandidateDto, IdentifyItemRequest, IdentifyProbeRequest, IdentifyProbeResponse,
};
use serde::Deserialize;
use uuid::Uuid;

use crate::auth::AuthUser;
use crate::error::AppResult;
use crate::identifier::{apply_identification_to_item, build_tmdb_client};
use crate::state::WorkerState;

/// Pre-upload identification endpoint used by the "Import All" wizard BEFORE uploading bytes.
pub async fn probe_identify(
    State(state): State<WorkerState>,
    _auth: AuthUser,
    Json(req): Json<IdentifyProbeRequest>,
) -> AppResult<Json<IdentifyProbeResponse>> {
    let parsed = parse_video_filename(&req.filename, req.relative_path.as_deref());
    let target_kind = req.hint_kind.unwrap_or(parsed.inferred_kind);

    if parsed.looks_ambiguous {
        return Ok(Json(IdentifyProbeResponse {
            confident_match: None,
            candidates: vec![],
        }));
    }

    let Some(tmdb) = build_tmdb_client(&state).await? else {
        return Ok(Json(IdentifyProbeResponse {
            confident_match: None,
            candidates: vec![],
        }));
    };

    let candidates = match target_kind {
        ItemKind::Episode | ItemKind::Series => tmdb
            .search_tv(
                &parsed.clean_title,
                parsed.year,
                parsed.season_number,
                parsed.episode_number,
            )
            .await
            .unwrap_or_default(),
        _ => tmdb
            .search_movie(&parsed.clean_title, parsed.year)
            .await
            .unwrap_or_default(),
    };

    let confident_match = candidates
        .first()
        .filter(|c| c.confidence >= 0.72)
        .cloned();

    Ok(Json(IdentifyProbeResponse {
        confident_match,
        candidates,
    }))
}

#[derive(Debug, Deserialize)]
pub struct IdentifySearchQuery {
    pub kind: Option<String>,
    pub q: String,
    pub year: Option<i32>,
    pub season: Option<i32>,
    pub episode: Option<i32>,
}

/// Interactive cover-art + synopsis metadata search for resolving unidentified items.
pub async fn search_identify(
    State(state): State<WorkerState>,
    _auth: AuthUser,
    Query(query): Query<IdentifySearchQuery>,
) -> AppResult<Json<Vec<IdentifyCandidateDto>>> {
    if query.q.trim().is_empty() {
        return Ok(Json(vec![]));
    }
    let tmdb = build_tmdb_client(&state)
        .await?
        .ok_or_else(|| PrismError::BadRequest("TMDB API key is not configured on this worker".into()))?;

    let results = match query.kind.as_deref().unwrap_or("movie") {
        "tv" | "series" | "episode" => {
            tmdb.search_tv(query.q.trim(), query.year, query.season, query.episode)
                .await?
        }
        _ => tmdb.search_movie(query.q.trim(), query.year).await?,
    };
    Ok(Json(results))
}

/// Manually identify or re-classify any item in the database (zero file movement).
pub async fn identify_item(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path(item_id): Path<Uuid>,
    Json(req): Json<IdentifyItemRequest>,
) -> AppResult<Json<serde_json::Value>> {
    let item = catalog_repo::get_media_item(state.db.pool(), item_id)
        .await?
        .ok_or_else(|| PrismError::NotFound("item not found".into()))?;
    if !users_repo::check_library_access(state.db.pool(), &auth.user, item.library_id, true).await?
    {
        return Err(PrismError::Forbidden("write permission required to identify items".into()).into());
    }
    let updated_id = apply_identification_to_item(&state, item_id, &req, true).await?;
    Ok(Json(serde_json::json!({ "item_id": updated_id, "identified": true })))
}
