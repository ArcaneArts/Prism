//! Intro / credits / recap markers and loudness analysis results.

use chrono::{DateTime, Utc};
use prism_core::Result;
use sqlx::{FromRow, PgPool};
use uuid::Uuid;

use super::db_err;

#[derive(Debug, Clone, FromRow)]
pub struct MediaMarkerRow {
    pub id: Uuid,
    pub item_id: Uuid,
    pub media_file_id: Option<Uuid>,
    pub marker_type: String,
    pub start_ms: i64,
    pub end_ms: i64,
    pub source: String,
    pub confidence: f32,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, FromRow)]
pub struct LoudnessRow {
    pub source_object_id: Uuid,
    pub item_id: Option<Uuid>,
    pub method: String,
    pub integrated_lufs: Option<f32>,
    pub loudness_range_lu: Option<f32>,
    pub true_peak_dbtp: Option<f32>,
    pub track_gain_db: Option<f32>,
    pub album_gain_db: Option<f32>,
    pub analyzed_at: DateTime<Utc>,
}

/// Inserts or replaces the marker of `marker_type` detected by `source` for an item.
#[allow(clippy::too_many_arguments)]
pub async fn upsert_marker(
    pool: &PgPool,
    item_id: Uuid,
    media_file_id: Option<Uuid>,
    marker_type: &str,
    start_ms: i64,
    end_ms: i64,
    source: &str,
    confidence: f32,
) -> Result<MediaMarkerRow> {
    sqlx::query_as::<_, MediaMarkerRow>(
        "INSERT INTO media_markers (id, item_id, media_file_id, marker_type, start_ms, end_ms, source, confidence)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
         ON CONFLICT (item_id, marker_type, source) DO UPDATE
            SET media_file_id = EXCLUDED.media_file_id, start_ms = EXCLUDED.start_ms, end_ms = EXCLUDED.end_ms,
                confidence = EXCLUDED.confidence, created_at = NOW()
         RETURNING id, item_id, media_file_id, marker_type, start_ms, end_ms, source, confidence, created_at",
    )
    .bind(prism_core::new_id())
    .bind(item_id)
    .bind(media_file_id)
    .bind(marker_type)
    .bind(start_ms)
    .bind(end_ms)
    .bind(source)
    .bind(confidence)
    .fetch_one(pool)
    .await
    .map_err(db_err("upsert_marker"))
}

pub async fn delete_markers(pool: &PgPool, item_id: Uuid, source: Option<&str>) -> Result<u64> {
    sqlx::query("DELETE FROM media_markers WHERE item_id = $1 AND ($2::text IS NULL OR source = $2)")
        .bind(item_id)
        .bind(source)
        .execute(pool)
        .await
        .map(|r| r.rows_affected())
        .map_err(db_err("delete_markers"))
}

/// Effective markers for an item: one per type, preferring manual > chapter > fingerprint.
pub async fn list_markers(pool: &PgPool, item_id: Uuid) -> Result<Vec<MediaMarkerRow>> {
    sqlx::query_as::<_, MediaMarkerRow>(
        "SELECT DISTINCT ON (marker_type) id, item_id, media_file_id, marker_type, start_ms, end_ms, source, confidence, created_at
         FROM media_markers WHERE item_id = $1
         ORDER BY marker_type,
                  CASE source WHEN 'manual' THEN 0 WHEN 'chapter' THEN 1 ELSE 2 END,
                  confidence DESC",
    )
    .bind(item_id)
    .fetch_all(pool)
    .await
    .map_err(db_err("list_markers"))
}

#[allow(clippy::too_many_arguments)]
pub async fn upsert_loudness(
    pool: &PgPool,
    source_object_id: Uuid,
    item_id: Option<Uuid>,
    method: &str,
    integrated_lufs: Option<f32>,
    loudness_range_lu: Option<f32>,
    true_peak_dbtp: Option<f32>,
    track_gain_db: Option<f32>,
    album_gain_db: Option<f32>,
) -> Result<LoudnessRow> {
    sqlx::query_as::<_, LoudnessRow>(
        "INSERT INTO loudness_analysis (source_object_id, item_id, method, integrated_lufs, loudness_range_lu,
                                        true_peak_dbtp, track_gain_db, album_gain_db)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
         ON CONFLICT (source_object_id) DO UPDATE
            SET item_id = COALESCE(EXCLUDED.item_id, loudness_analysis.item_id), method = EXCLUDED.method,
                integrated_lufs = EXCLUDED.integrated_lufs, loudness_range_lu = EXCLUDED.loudness_range_lu,
                true_peak_dbtp = EXCLUDED.true_peak_dbtp, track_gain_db = EXCLUDED.track_gain_db,
                album_gain_db = COALESCE(EXCLUDED.album_gain_db, loudness_analysis.album_gain_db),
                analyzed_at = NOW()
         RETURNING source_object_id, item_id, method, integrated_lufs, loudness_range_lu, true_peak_dbtp,
                   track_gain_db, album_gain_db, analyzed_at",
    )
    .bind(source_object_id)
    .bind(item_id)
    .bind(method)
    .bind(integrated_lufs)
    .bind(loudness_range_lu)
    .bind(true_peak_dbtp)
    .bind(track_gain_db)
    .bind(album_gain_db)
    .fetch_one(pool)
    .await
    .map_err(db_err("upsert_loudness"))
}

pub async fn get_loudness(pool: &PgPool, source_object_id: Uuid) -> Result<Option<LoudnessRow>> {
    sqlx::query_as::<_, LoudnessRow>(
        "SELECT source_object_id, item_id, method, integrated_lufs, loudness_range_lu, true_peak_dbtp,
                track_gain_db, album_gain_db, analyzed_at
         FROM loudness_analysis WHERE source_object_id = $1",
    )
    .bind(source_object_id)
    .fetch_optional(pool)
    .await
    .map_err(db_err("get_loudness"))
}

/// Audio source objects attached to tracks that have neither ReplayGain tags nor an analysis row.
pub async fn list_tracks_missing_loudness(pool: &PgPool, limit: i64) -> Result<Vec<(Uuid, Uuid)>> {
    sqlx::query_as(
        "SELECT mf.source_object_id, mf.item_id
         FROM media_files mf
         JOIN music_track_details t ON t.item_id = mf.item_id
         LEFT JOIN loudness_analysis la ON la.source_object_id = mf.source_object_id
         WHERE mf.role = 'primary' AND t.replaygain_track_db IS NULL AND la.source_object_id IS NULL
         ORDER BY mf.created_at LIMIT $1",
    )
    .bind(limit)
    .fetch_all(pool)
    .await
    .map_err(db_err("list_tracks_missing_loudness"))
}
