//! Opt-in identification helpers for stubborn files (both off by default, admin-enabled):
//!
//! * **AcoustID** — untagged music is fingerprinted in pure Rust (Chromaprint `TEST2`) and looked
//!   up against the AcoustID web service (configurable base URL). Recordings become suggestions.
//! * **Keyframe hashing** — every video gets dHash/pHash keyframe hashes. A video still waiting
//!   in Pending is compared with identified videos (and vice versa, so arrival order does not
//!   matter); strong matches become suggestions carrying the identified item's provider ids.
//!
//! Suggestions appear in the Pending Identify modal; applying one runs the ordinary manual
//! identification. All analysis is read-only (see [`crate::analysis`]).

use prism_core::{ItemKind, JobType, PrismError, Result};
use prism_db::repos::{fingerprints as fp_repo, jobs as jobs_repo};
use prism_media::keyframes::KEYFRAME_ALGORITHM_VERSION;
use prism_protocol::{FeatureSettingsDto, IdentifyItemRequest};
use serde_json::json;
use uuid::Uuid;

use crate::state::WorkerState;

mod acoustid;
mod keyframes;

pub use acoustid::run_audio_job;
pub use keyframes::run_keyframe_job;

/// Minimum fraction of comparable keyframes that must match for a suggestion.
pub const KEYFRAME_MIN_CONFIDENCE: f32 = 0.6;
/// ...and the minimum number of matching frames.
pub const KEYFRAME_MIN_MATCHED: usize = 4;
/// AcoustID results below this score are not suggested.
pub const ACOUSTID_MIN_SCORE: f32 = 0.5;
pub(crate) const MAX_SUGGESTIONS: usize = 5;
/// The placeholder artist ingestion writes for music with no artist tags.
pub const UNKNOWN_ARTIST: &str = "Unknown Artist";

// ---- Admin feature settings ---------------------------------------------------------------------

pub fn settings_from_json(v: &serde_json::Value) -> FeatureSettingsDto {
    let flag = |k: &str, default: bool| v.get(k).and_then(|x| x.as_bool()).unwrap_or(default);
    let text = |k: &str| {
        v.get(k)
            .and_then(|x| x.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };
    FeatureSettingsDto {
        acoustid_enabled: flag("acoustid_enabled", false),
        acoustid_api_key: text("acoustid_api_key"),
        acoustid_key_configured: text("acoustid_api_key").is_some(),
        acoustid_base_url: text("acoustid_base_url"),
        keyframe_hashing_enabled: flag("keyframe_hashing_enabled", false),
        intro_detection_enabled: flag("intro_detection_enabled", true),
        loudness_analysis_enabled: flag("loudness_analysis_enabled", true),
        tmdb_collection_grouping_enabled: flag("tmdb_collection_grouping_enabled", true),
        online_metadata_enabled: flag("online_metadata_enabled", true),
    }
}

pub async fn feature_settings(state: &WorkerState) -> Result<FeatureSettingsDto> {
    Ok(settings_from_json(
        &fp_repo::get_feature_settings(state.db.pool()).await?,
    ))
}

// ---- Job scheduling ----------------------------------------------------------------------------

async fn enqueue(state: &WorkerState, job: JobType, source_object_id: Uuid) -> Result<bool> {
    enqueue_payload(
        state,
        job,
        json!({ "source_object_id": source_object_id.to_string() }),
    )
    .await
}

async fn enqueue_payload(
    state: &WorkerState,
    job: JobType,
    payload: serde_json::Value,
) -> Result<bool> {
    jobs_repo::enqueue_job_unless_pending(state.db.pool(), job, payload, "source_object_id").await
}

/// After a video is probed/identified: hash its keyframes when the feature is on (identified
/// videos form the reference set, unidentified ones get suggestions).
pub async fn on_video_ingested(state: &WorkerState, source_object_id: Uuid) -> Result<()> {
    if feature_settings(state).await?.keyframe_hashing_enabled {
        enqueue(state, JobType::HashKeyframes, source_object_id).await?;
    }
    Ok(())
}

/// Untagged music (no title and no artist tags) is still imported and playable by filename; with
/// AcoustID on it is also listed in Pending and fingerprinted for suggestions.
pub async fn on_untagged_tracks(
    state: &WorkerState,
    source_object_id: Uuid,
    item_ids: &[Uuid],
) -> Result<()> {
    if item_ids.is_empty() || !feature_settings(state).await?.acoustid_enabled {
        return Ok(());
    }
    flag_for_identification(state, source_object_id, item_ids).await?;
    enqueue(state, JobType::FingerprintAudio, source_object_id).await?;
    Ok(())
}

pub(crate) async fn flag_for_identification(
    state: &WorkerState,
    source_object_id: Uuid,
    item_ids: &[Uuid],
) -> Result<()> {
    let pool = state.db.pool();
    sqlx::query(
        "UPDATE media_items SET identification_state = 'uncategorized', updated_at = NOW()
         WHERE id = ANY($1) AND metadata_locked = FALSE AND identification_state = 'matched'",
    )
    .bind(item_ids)
    .execute(pool)
    .await
    .map_err(|e| PrismError::Database(format!("flag untagged tracks: {e}")))?;
    sqlx::query("UPDATE source_objects SET processing_state = 'uncategorized', updated_at = NOW() WHERE id = $1")
        .bind(source_object_id)
        .execute(pool)
        .await
        .map_err(|e| PrismError::Database(format!("flag untagged object: {e}")))?;
    Ok(())
}

/// Queues analysis for one object, or (without one) for every eligible object: all videos
/// without keyframe hashes, and Pending / untagged music without a fingerprint lookup.
/// Only features that are enabled are scheduled.
pub async fn queue_analysis(state: &WorkerState, only: Option<Uuid>) -> Result<i64> {
    let settings = feature_settings(state).await?;
    let pool = state.db.pool();
    let mut queued = 0i64;
    if let Some(id) = only {
        let kind: Option<String> =
            sqlx::query_scalar("SELECT detected_kind FROM source_objects WHERE id = $1")
                .bind(id)
                .fetch_optional(pool)
                .await
                .map_err(|e| PrismError::Database(format!("queue_analysis lookup: {e}")))?;
        match kind.as_deref() {
            Some("video") if settings.keyframe_hashing_enabled => {
                queued += enqueue(state, JobType::HashKeyframes, id).await? as i64
            }
            Some("audio") if settings.acoustid_enabled => {
                queued += enqueue(state, JobType::FingerprintAudio, id).await? as i64
            }
            Some(_) => {}
            None => return Err(PrismError::NotFound("source object not found".into())),
        }
        return Ok(queued);
    }
    if settings.keyframe_hashing_enabled {
        let ids: Vec<Uuid> = sqlx::query_scalar(
            "SELECT so.id FROM source_objects so
             WHERE so.detected_kind = 'video' AND so.is_missing = FALSE
               AND EXISTS (SELECT 1 FROM media_files mf WHERE mf.source_object_id = so.id)
               AND NOT EXISTS (SELECT 1 FROM media_fingerprints f WHERE f.source_object_id = so.id
                               AND f.fingerprint_kind = 'keyframe_phash' AND f.algorithm_version = $1)",
        )
        .bind(KEYFRAME_ALGORITHM_VERSION)
        .fetch_all(pool)
        .await
        .map_err(|e| PrismError::Database(format!("keyframe backfill: {e}")))?;
        for id in ids {
            queued += enqueue(state, JobType::HashKeyframes, id).await? as i64;
        }
    }
    if settings.acoustid_enabled {
        // Music imported before AcoustID was enabled: tracks that may be untagged (the ingest
        // placeholder artist and no provider id) are queued with `check_tags`; the job re-reads
        // the tags and only flags + fingerprints files with no title / artist / album artist.
        let maybe_untagged: Vec<Uuid> = sqlx::query_scalar(
            "SELECT DISTINCT mf.source_object_id FROM media_items i
             JOIN music_track_details t ON t.item_id = i.id
             JOIN media_files mf ON mf.item_id = i.id AND mf.role = 'primary'
             WHERE i.item_kind = 'track' AND i.identification_state = 'matched' AND i.metadata_locked = FALSE
               AND t.artist_name = $1 AND i.external_ids = '{}'::jsonb",
        )
        .bind(UNKNOWN_ARTIST)
        .fetch_all(pool)
        .await
        .map_err(|e| PrismError::Database(format!("untagged track backfill: {e}")))?;
        for so in maybe_untagged {
            let payload = json!({ "source_object_id": so.to_string(), "check_tags": true });
            queued += enqueue_payload(state, JobType::FingerprintAudio, payload).await? as i64;
        }
        let ids: Vec<Uuid> = sqlx::query_scalar(
            "SELECT DISTINCT so.id FROM source_objects so
             JOIN media_files mf ON mf.source_object_id = so.id
             JOIN media_items i ON i.id = mf.item_id
             WHERE so.detected_kind = 'audio' AND so.is_missing = FALSE
               AND i.identification_state IN ('pending', 'uncategorized')
               AND NOT EXISTS (SELECT 1 FROM identify_suggestions s WHERE s.source_object_id = so.id)",
        )
        .fetch_all(pool)
        .await
        .map_err(|e| PrismError::Database(format!("acoustid backfill: {e}")))?;
        for id in ids {
            queued += enqueue(state, JobType::FingerprintAudio, id).await? as i64;
        }
    }
    Ok(queued)
}

/// Whether a fingerprint / keyframe job is queued or running for this object.
pub async fn analysis_pending(state: &WorkerState, source_object_id: Uuid) -> Result<bool> {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM jobs WHERE job_type IN ($1, $2) AND state IN ('queued', 'running')
                        AND payload->>'source_object_id' = $3)",
    )
    .bind(JobType::FingerprintAudio.as_str())
    .bind(JobType::HashKeyframes.as_str())
    .bind(source_object_id.to_string())
    .fetch_one(state.db.pool())
    .await
    .map_err(|e| PrismError::Database(format!("analysis_pending: {e}")))
}

// ---- Applying a suggestion ---------------------------------------------------------------------

/// Applies a suggestion to the object's items as a manual identification; returns the
/// identified item ids. The object's remaining suggestions are cleared.
pub async fn apply_suggestion(
    state: &WorkerState,
    suggestion: &fp_repo::IdentifySuggestionRow,
    item_ids: &[Uuid],
) -> Result<Vec<Uuid>> {
    let req: IdentifyItemRequest = serde_json::from_value(
        suggestion
            .payload
            .get("identify")
            .cloned()
            .unwrap_or_default(),
    )
    .map_err(|e| PrismError::Internal(format!("suggestion has no identification: {e}")))?;
    let mut done = Vec::new();
    for item_id in item_ids {
        let final_id =
            crate::identifier::apply_identification_to_item(state, *item_id, &req, true).await?;
        let text = |k: &str| suggestion.payload.get(k).and_then(|v| v.as_str());
        if req.item_kind == ItemKind::Ebook {
            crate::online_match::fill_book_details(
                state,
                final_id,
                text("author"),
                true,
                text("cover_url"),
                &req.external_id,
            )
            .await?;
        }
        if req.item_kind == ItemKind::Track {
            let (artist, album) = (text("artist"), text("album"));
            // The album artist only follows the artist when the track moves to that album.
            sqlx::query(
                "UPDATE music_track_details SET artist_name = COALESCE($2, artist_name),
                        album_artist = CASE WHEN $3::text IS NULL THEN album_artist
                                            ELSE COALESCE($2, album_artist) END,
                        album_name = COALESCE($3, album_name)
                 WHERE item_id = $1",
            )
            .bind(final_id)
            .bind(artist)
            .bind(album)
            .execute(state.db.pool())
            .await
            .map_err(|e| PrismError::Database(format!("apply AcoustID artist/album: {e}")))?;
        }
        done.push(final_id);
    }
    fp_repo::clear_suggestions(state.db.pool(), suggestion.source_object_id).await?;
    Ok(done)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helpers_are_off_by_default_and_analysis_on() {
        let s = settings_from_json(&json!({}));
        assert!(!s.acoustid_enabled && !s.keyframe_hashing_enabled);
        assert!(
            s.intro_detection_enabled
                && s.loudness_analysis_enabled
                && s.tmdb_collection_grouping_enabled
                && s.online_metadata_enabled
        );
        let s = settings_from_json(
            &json!({"acoustid_enabled": true, "acoustid_base_url": "  ", "acoustid_api_key": "k"}),
        );
        assert!(s.acoustid_enabled);
        assert_eq!(s.acoustid_base_url, None);
        assert_eq!(s.acoustid_api_key.as_deref(), Some("k"));
    }
}
