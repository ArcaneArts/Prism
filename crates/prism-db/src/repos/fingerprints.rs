//! Opt-in fingerprints (Chromaprint / keyframe hashes / intro audio prints), the identification
//! suggestions derived from them, and the admin feature-flag settings that gate them.

use chrono::{DateTime, Utc};
use prism_core::Result;
use sqlx::{FromRow, PgPool};
use uuid::Uuid;

use super::db_err;

#[derive(Debug, Clone, FromRow)]
pub struct FingerprintRow {
    pub id: Uuid,
    pub source_object_id: Uuid,
    pub fingerprint_kind: String,
    pub algorithm_version: i32,
    pub duration_ms: Option<i64>,
    pub frame_count: Option<i32>,
    pub data: Vec<u8>,
    pub encoded: Option<String>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, FromRow)]
pub struct IdentifySuggestionRow {
    pub id: Uuid,
    pub source_object_id: Uuid,
    pub provider: String,
    pub external_id: String,
    pub item_kind: String,
    pub title: String,
    pub year: Option<i32>,
    pub confidence: f32,
    pub payload: serde_json::Value,
    pub created_at: DateTime<Utc>,
}

const FP_COLS: &str = "id, source_object_id, fingerprint_kind, algorithm_version, duration_ms, frame_count, data, encoded, created_at";

#[allow(clippy::too_many_arguments)]
pub async fn upsert_fingerprint(
    pool: &PgPool,
    source_object_id: Uuid,
    kind: &str,
    algorithm_version: i32,
    duration_ms: Option<i64>,
    frame_count: Option<i32>,
    data: &[u8],
    encoded: Option<&str>,
) -> Result<FingerprintRow> {
    sqlx::query_as::<_, FingerprintRow>(&format!(
        "INSERT INTO media_fingerprints (id, source_object_id, fingerprint_kind, algorithm_version, duration_ms, frame_count, data, encoded)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
         ON CONFLICT (source_object_id, fingerprint_kind, algorithm_version) DO UPDATE
            SET duration_ms = EXCLUDED.duration_ms, frame_count = EXCLUDED.frame_count, data = EXCLUDED.data,
                encoded = EXCLUDED.encoded, created_at = NOW()
         RETURNING {FP_COLS}"
    ))
    .bind(prism_core::new_id())
    .bind(source_object_id)
    .bind(kind)
    .bind(algorithm_version)
    .bind(duration_ms)
    .bind(frame_count)
    .bind(data)
    .bind(encoded)
    .fetch_one(pool)
    .await
    .map_err(db_err("upsert_fingerprint"))
}

pub async fn get_fingerprint(
    pool: &PgPool,
    source_object_id: Uuid,
    kind: &str,
) -> Result<Option<FingerprintRow>> {
    sqlx::query_as::<_, FingerprintRow>(&format!(
        "SELECT {FP_COLS} FROM media_fingerprints WHERE source_object_id = $1 AND fingerprint_kind = $2
         ORDER BY algorithm_version DESC LIMIT 1"
    ))
    .bind(source_object_id)
    .bind(kind)
    .fetch_optional(pool)
    .await
    .map_err(db_err("get_fingerprint"))
}

/// Fingerprints of `kind` for source objects attached to identified (matched/manual) items,
/// returned with that item id — the reference set keyframe-hash matching compares against.
pub async fn list_identified_fingerprints(
    pool: &PgPool,
    kind: &str,
) -> Result<Vec<(Uuid, FingerprintRow)>> {
    #[derive(FromRow)]
    struct Joined {
        item_id: Uuid,
        #[sqlx(flatten)]
        fp: FingerprintRow,
    }
    let rows = sqlx::query_as::<_, Joined>(&format!(
        "SELECT DISTINCT ON (f.id) mf.item_id, {}
         FROM media_fingerprints f
         JOIN media_files mf ON mf.source_object_id = f.source_object_id
         JOIN media_items i ON i.id = mf.item_id
         WHERE f.fingerprint_kind = $1 AND i.identification_state IN ('matched', 'manual')",
        FP_COLS
            .split(", ")
            .map(|c| format!("f.{c}"))
            .collect::<Vec<_>>()
            .join(", ")
    ))
    .bind(kind)
    .fetch_all(pool)
    .await
    .map_err(db_err("list_identified_fingerprints"))?;
    Ok(rows.into_iter().map(|j| (j.item_id, j.fp)).collect())
}

/// Fingerprints of `kind` for source objects that still wait for identification (linked to a
/// pending/uncategorized item) — the candidates a new reference fingerprint is matched against.
pub async fn list_unidentified_fingerprints(
    pool: &PgPool,
    kind: &str,
) -> Result<Vec<FingerprintRow>> {
    sqlx::query_as::<_, FingerprintRow>(&format!(
        "SELECT {} FROM media_fingerprints f
         WHERE f.fingerprint_kind = $1
           AND EXISTS (SELECT 1 FROM media_files mf JOIN media_items i ON i.id = mf.item_id
                       WHERE mf.source_object_id = f.source_object_id
                         AND i.identification_state IN ('pending', 'uncategorized'))",
        FP_COLS
            .split(", ")
            .map(|c| format!("f.{c}"))
            .collect::<Vec<_>>()
            .join(", ")
    ))
    .bind(kind)
    .fetch_all(pool)
    .await
    .map_err(db_err("list_unidentified_fingerprints"))
}

pub async fn get_suggestion(pool: &PgPool, id: Uuid) -> Result<Option<IdentifySuggestionRow>> {
    sqlx::query_as::<_, IdentifySuggestionRow>(
        "SELECT id, source_object_id, provider, external_id, item_kind, title, year, confidence, payload, created_at
         FROM identify_suggestions WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(pool)
    .await
    .map_err(db_err("get_suggestion"))
}

#[allow(clippy::too_many_arguments)]
pub async fn upsert_suggestion(
    pool: &PgPool,
    source_object_id: Uuid,
    provider: &str,
    external_id: &str,
    item_kind: &str,
    title: &str,
    year: Option<i32>,
    confidence: f32,
    payload: &serde_json::Value,
) -> Result<IdentifySuggestionRow> {
    sqlx::query_as::<_, IdentifySuggestionRow>(
        "INSERT INTO identify_suggestions (id, source_object_id, provider, external_id, item_kind, title, year, confidence, payload)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
         ON CONFLICT (source_object_id, provider, external_id) DO UPDATE
            SET item_kind = EXCLUDED.item_kind, title = EXCLUDED.title, year = EXCLUDED.year,
                confidence = EXCLUDED.confidence, payload = EXCLUDED.payload, created_at = NOW()
         RETURNING id, source_object_id, provider, external_id, item_kind, title, year, confidence, payload, created_at",
    )
    .bind(prism_core::new_id())
    .bind(source_object_id)
    .bind(provider)
    .bind(external_id)
    .bind(item_kind)
    .bind(title)
    .bind(year)
    .bind(confidence)
    .bind(payload)
    .fetch_one(pool)
    .await
    .map_err(db_err("upsert_suggestion"))
}

pub async fn list_suggestions(
    pool: &PgPool,
    source_object_id: Uuid,
) -> Result<Vec<IdentifySuggestionRow>> {
    sqlx::query_as::<_, IdentifySuggestionRow>(
        "SELECT id, source_object_id, provider, external_id, item_kind, title, year, confidence, payload, created_at
         FROM identify_suggestions WHERE source_object_id = $1 ORDER BY confidence DESC, created_at",
    )
    .bind(source_object_id)
    .fetch_all(pool)
    .await
    .map_err(db_err("list_suggestions"))
}

pub async fn clear_suggestions(pool: &PgPool, source_object_id: Uuid) -> Result<()> {
    sqlx::query("DELETE FROM identify_suggestions WHERE source_object_id = $1")
        .bind(source_object_id)
        .execute(pool)
        .await
        .map_err(db_err("clear_suggestions"))?;
    Ok(())
}

// ---- Admin feature settings (worker_config.feature_settings) ------------------------------------

pub async fn get_feature_settings(pool: &PgPool) -> Result<serde_json::Value> {
    sqlx::query_scalar::<_, serde_json::Value>(
        "SELECT feature_settings FROM worker_config WHERE id = 1",
    )
    .fetch_optional(pool)
    .await
    .map(|v| v.unwrap_or_else(|| serde_json::json!({})))
    .map_err(db_err("get_feature_settings"))
}

/// Shallow-merges `patch` into the stored feature settings and returns the result.
pub async fn merge_feature_settings(
    pool: &PgPool,
    patch: &serde_json::Value,
) -> Result<serde_json::Value> {
    sqlx::query_scalar::<_, serde_json::Value>(
        "UPDATE worker_config SET feature_settings = feature_settings || $1::jsonb, updated_at = NOW()
         WHERE id = 1 RETURNING feature_settings",
    )
    .bind(patch)
    .fetch_optional(pool)
    .await
    .map_err(db_err("merge_feature_settings"))?
    .ok_or_else(|| prism_core::PrismError::NotFound("worker is not initialized".into()))
}
