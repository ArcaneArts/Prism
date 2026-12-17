//! Admin feature settings for the opt-in analysis helpers, and the fingerprint / keyframe-hash
//! identification suggestions shown in the Pending Identify modal.

use axum::extract::{Path, State};
use axum::Json;
use prism_core::PrismError;
use prism_db::repos::{fingerprints as fp_repo, users as users_repo};
use prism_protocol::{
    AnalyzeFingerprintsRequest, AnalyzeFingerprintsResponse, FeatureSettingsDto,
    IdentifySuggestionDto, IdentifySuggestionsResponse, UpdateFeatureSettingsRequest,
};
use serde_json::{json, Map, Value};
use uuid::Uuid;

use crate::auth::{AdminUser, AuthUser};
use crate::error::AppResult;
use crate::fingerprinting;
use crate::state::WorkerState;

fn redact(mut s: FeatureSettingsDto) -> FeatureSettingsDto {
    s.acoustid_api_key = None;
    s
}

pub async fn get_feature_settings(
    State(state): State<WorkerState>,
    _admin: AdminUser,
) -> AppResult<Json<FeatureSettingsDto>> {
    Ok(Json(redact(
        fingerprinting::feature_settings(&state).await?,
    )))
}

/// Updates the flags; turning AcoustID or keyframe hashing on queues the existing library.
pub async fn update_feature_settings(
    State(state): State<WorkerState>,
    _admin: AdminUser,
    Json(req): Json<UpdateFeatureSettingsRequest>,
) -> AppResult<Json<FeatureSettingsDto>> {
    let before = fingerprinting::feature_settings(&state).await?;
    let mut patch = Map::new();
    let mut flag = |k: &str, v: Option<bool>| {
        if let Some(v) = v {
            patch.insert(k.into(), Value::Bool(v));
        }
    };
    flag("acoustid_enabled", req.acoustid_enabled);
    flag("keyframe_hashing_enabled", req.keyframe_hashing_enabled);
    flag("intro_detection_enabled", req.intro_detection_enabled);
    flag("loudness_analysis_enabled", req.loudness_analysis_enabled);
    flag(
        "tmdb_collection_grouping_enabled",
        req.tmdb_collection_grouping_enabled,
    );
    flag("online_metadata_enabled", req.online_metadata_enabled);
    for (k, v) in [
        ("acoustid_api_key", &req.acoustid_api_key),
        ("acoustid_base_url", &req.acoustid_base_url),
    ] {
        if let Some(v) = v {
            let v = v.trim();
            if k == "acoustid_base_url" && !v.is_empty() && url::Url::parse(v).is_err() {
                return Err(
                    PrismError::BadRequest(format!("invalid AcoustID base URL `{v}`")).into(),
                );
            }
            patch.insert(
                k.into(),
                if v.is_empty() {
                    Value::Null
                } else {
                    Value::String(v.to_string())
                },
            );
        }
    }
    let merged = fp_repo::merge_feature_settings(state.db.pool(), &Value::Object(patch)).await?;
    let after = fingerprinting::settings_from_json(&merged);
    if (after.acoustid_enabled && !before.acoustid_enabled)
        || (after.keyframe_hashing_enabled && !before.keyframe_hashing_enabled)
    {
        fingerprinting::queue_analysis(&state, None).await?;
    }
    if after.tmdb_collection_grouping_enabled && !before.tmdb_collection_grouping_enabled {
        crate::series::queue_grouping(&state, 0).await?;
    }
    Ok(Json(redact(after)))
}

/// Queues fingerprinting / keyframe hashing for one object or the whole library.
pub async fn analyze(
    State(state): State<WorkerState>,
    _admin: AdminUser,
    Json(req): Json<AnalyzeFingerprintsRequest>,
) -> AppResult<Json<AnalyzeFingerprintsResponse>> {
    let queued = fingerprinting::queue_analysis(&state, req.source_object_id).await?;
    Ok(Json(AnalyzeFingerprintsResponse { queued }))
}

/// The object must belong to a library the caller can read (as for the Pending list, which
/// restricted profiles never see).
pub(crate) async fn ensure_object_visible(
    state: &WorkerState,
    auth: &AuthUser,
    source_object_id: Uuid,
) -> AppResult<()> {
    if auth.restrictions(state).await?.is_restricted() {
        return Err(PrismError::NotFound("source object not found".into()).into());
    }
    let libs = state.accessible_library_ids(&auth.user).await?;
    let visible: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM source_objects so JOIN library_sources ls ON ls.source_id = so.source_id
                        WHERE so.id = $1 AND ls.library_id = ANY($2))",
    )
    .bind(source_object_id)
    .bind(&libs)
    .fetch_one(state.db.pool())
    .await
    .map_err(|e| PrismError::Database(format!("suggestion visibility: {e}")))?;
    if !visible {
        return Err(PrismError::NotFound("source object not found".into()).into());
    }
    Ok(())
}

pub(crate) fn suggestion_dto(r: &fp_repo::IdentifySuggestionRow) -> IdentifySuggestionDto {
    let text = |k: &str| {
        r.payload
            .get(k)
            .and_then(|v| v.as_str())
            .map(str::to_string)
    };
    IdentifySuggestionDto {
        id: r.id,
        provider: r.provider.clone(),
        external_id: r.external_id.clone(),
        item_kind: crate::routes::catalog::parse_item_kind(&r.item_kind),
        title: r.title.clone(),
        year: r.year,
        confidence: r.confidence,
        evidence: text("evidence").unwrap_or_default(),
        detail: text("detail"),
        created_at: r.created_at,
    }
}

pub async fn list_suggestions(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path(source_object_id): Path<Uuid>,
) -> AppResult<Json<IdentifySuggestionsResponse>> {
    ensure_object_visible(&state, &auth, source_object_id).await?;
    let rows = fp_repo::list_suggestions(state.db.pool(), source_object_id).await?;
    Ok(Json(IdentifySuggestionsResponse {
        source_object_id,
        suggestions: rows.iter().map(suggestion_dto).collect(),
        analysis_pending: fingerprinting::analysis_pending(&state, source_object_id).await?,
    }))
}

/// Applies a suggestion as a manual identification of the object's pending items (in libraries
/// the caller can write to).
pub async fn apply_suggestion(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path((source_object_id, suggestion_id)): Path<(Uuid, Uuid)>,
) -> AppResult<Json<Value>> {
    let identified = apply_one_suggestion(&state, &auth, source_object_id, suggestion_id).await?;
    Ok(Json(json!({ "item_ids": identified, "identified": true })))
}

/// The pending items holding a file, in libraries `auth` can write to. Refused when there are
/// none the caller may change.
pub(crate) async fn writable_pending_items(
    state: &WorkerState,
    auth: &AuthUser,
    source_object_id: Uuid,
) -> AppResult<Vec<Uuid>> {
    let pool = state.db.pool();
    let items: Vec<(Uuid, Uuid)> = sqlx::query_as(
        "SELECT DISTINCT i.id, i.library_id FROM media_files mf JOIN media_items i ON i.id = mf.item_id
         WHERE mf.source_object_id = $1 AND i.identification_state IN ('pending', 'uncategorized')",
    )
    .bind(source_object_id)
    .fetch_all(pool)
    .await
    .map_err(|e| PrismError::Database(format!("suggestion items: {e}")))?;
    let mut writable = Vec::new();
    for (item_id, library_id) in items {
        if users_repo::check_library_access(pool, &auth.user, library_id, true).await? {
            writable.push(item_id);
        }
    }
    if writable.is_empty() {
        return Err(PrismError::Forbidden(
            "write permission on a library holding this file is required".into(),
        )
        .into());
    }
    Ok(writable)
}

/// Applies one suggestion for a file the caller can see and write.
pub(crate) async fn apply_one_suggestion(
    state: &WorkerState,
    auth: &AuthUser,
    source_object_id: Uuid,
    suggestion_id: Uuid,
) -> AppResult<Vec<Uuid>> {
    ensure_object_visible(state, auth, source_object_id).await?;
    let suggestion = fp_repo::get_suggestion(state.db.pool(), suggestion_id)
        .await?
        .filter(|s| s.source_object_id == source_object_id)
        .ok_or_else(|| PrismError::NotFound("suggestion not found".into()))?;
    let writable = writable_pending_items(state, auth, source_object_id).await?;
    Ok(fingerprinting::apply_suggestion(state, &suggestion, &writable).await?)
}
