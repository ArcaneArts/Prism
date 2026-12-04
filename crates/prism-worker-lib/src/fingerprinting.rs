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

use std::collections::HashMap;

use prism_core::{ItemKind, JobType, PrismError, Result};
use prism_db::repos::{fingerprints as fp_repo, jobs as jobs_repo};
use prism_media::acoustid::{self, AcoustIdClient, CHROMAPRINT_ALGORITHM_VERSION};
use prism_media::keyframes::{self, KeyframeHash, KEYFRAME_ALGORITHM_VERSION, KEYFRAME_SAMPLES};
use prism_protocol::{FeatureSettingsDto, IdentifyItemRequest};
use serde_json::json;
use uuid::Uuid;

use crate::analysis::{materialize_media_file, primary_file_for_object};
use crate::state::WorkerState;

/// Minimum fraction of comparable keyframes that must match for a suggestion.
pub const KEYFRAME_MIN_CONFIDENCE: f32 = 0.6;
/// ...and the minimum number of matching frames.
pub const KEYFRAME_MIN_MATCHED: usize = 4;
/// AcoustID results below this score are not suggested.
pub const ACOUSTID_MIN_SCORE: f32 = 0.5;
const MAX_SUGGESTIONS: usize = 5;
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

async fn flag_for_identification(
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

// ---- AcoustID ----------------------------------------------------------------------------------

fn raw_to_bytes(raw: &[u32]) -> Vec<u8> {
    raw.iter().flat_map(|v| v.to_le_bytes()).collect()
}

/// Background job: Chromaprint fingerprint + AcoustID lookup for one audio object. With
/// `check_tags` (library backfill) the file's tags are read first: tagged music is left alone,
/// untagged music is flagged into Pending before the lookup.
pub async fn run_audio_job(
    state: &WorkerState,
    source_object_id: Uuid,
    check_tags: bool,
) -> Result<()> {
    let settings = feature_settings(state).await?;
    if !settings.acoustid_enabled {
        return Ok(());
    }
    let pool = state.db.pool();
    if check_tags {
        let Some(file) = primary_file_for_object(state, source_object_id).await? else {
            return Ok(());
        };
        let materialized = materialize_media_file(state, &file).await?;
        let path = materialized.path().to_path_buf();
        let scan = tokio::task::spawn_blocking(move || prism_media::scan_audio_file(&path))
            .await
            .map_err(|e| PrismError::Internal(format!("tag scan task panicked: {e}")))??;
        drop(materialized);
        if scan.title.is_some() || scan.artist.is_some() || scan.album_artist.is_some() {
            return Ok(());
        }
        let items: Vec<Uuid> = sqlx::query_scalar(
            "SELECT i.id FROM media_files mf JOIN media_items i ON i.id = mf.item_id
             WHERE mf.source_object_id = $1 AND i.item_kind = 'track'",
        )
        .bind(source_object_id)
        .fetch_all(pool)
        .await
        .map_err(|e| PrismError::Database(format!("untagged track items: {e}")))?;
        flag_for_identification(state, source_object_id, &items).await?;
    }
    let stored = fp_repo::get_fingerprint(pool, source_object_id, "chromaprint")
        .await?
        .filter(|f| f.algorithm_version == CHROMAPRINT_ALGORITHM_VERSION && f.encoded.is_some());
    let (encoded, duration_secs) = match stored {
        Some(f) => (
            f.encoded.unwrap_or_default(),
            (f.duration_ms.unwrap_or(0) / 1000) as u32,
        ),
        None => {
            let Some(file) = primary_file_for_object(state, source_object_id).await? else {
                return Ok(());
            };
            let materialized = materialize_media_file(state, &file).await?;
            let path = materialized.path().to_path_buf();
            let print = tokio::task::spawn_blocking(move || acoustid::chromaprint_file(&path))
                .await
                .map_err(|e| PrismError::Internal(format!("chromaprint task panicked: {e}")))??;
            drop(materialized);
            fp_repo::upsert_fingerprint(
                pool,
                source_object_id,
                "chromaprint",
                CHROMAPRINT_ALGORITHM_VERSION,
                Some(print.duration_secs as i64 * 1000),
                Some(print.raw.len() as i32),
                &raw_to_bytes(&print.raw),
                Some(&print.encoded),
            )
            .await?;
            (print.encoded, print.duration_secs)
        }
    };

    let client = AcoustIdClient::new(
        settings.acoustid_base_url.clone(),
        settings.acoustid_api_key.clone().unwrap_or_default(),
    );
    let matches = client.lookup(&encoded, duration_secs).await?;
    let mut seen = std::collections::HashSet::new();
    for m in matches
        .into_iter()
        .filter(|m| m.score >= ACOUSTID_MIN_SCORE)
    {
        if seen.len() >= MAX_SUGGESTIONS || !seen.insert(m.recording_id.clone()) {
            continue;
        }
        let artist = (!m.artists.is_empty()).then(|| m.artists.join(", "));
        let detail = match (&artist, &m.album) {
            (Some(a), Some(al)) => Some(format!("{a} — {al}")),
            (Some(a), None) => Some(a.clone()),
            (None, Some(al)) => Some(al.clone()),
            (None, None) => None,
        };
        let identify = IdentifyItemRequest {
            provider: "musicbrainz".into(),
            external_id: m.recording_id.clone(),
            item_kind: ItemKind::Track,
            title: Some(m.title.clone()),
            year: m.year,
            season_number: None,
            episode_number: None,
        };
        fp_repo::upsert_suggestion(
            pool,
            source_object_id,
            "acoustid",
            &m.recording_id,
            ItemKind::Track.as_str(),
            &m.title,
            m.year,
            m.score,
            &json!({
                "evidence": format!("AcoustID score {:.2}", m.score),
                "detail": detail,
                "acoustid": m.acoustid,
                "artist": artist,
                "album": m.album,
                "identify": identify,
            }),
        )
        .await?;
    }
    Ok(())
}

// ---- Keyframe perceptual hashes ----------------------------------------------------------------

async fn stored_keyframes(
    state: &WorkerState,
    source_object_id: Uuid,
) -> Result<Option<Vec<KeyframeHash>>> {
    let pool = state.db.pool();
    let d = fp_repo::get_fingerprint(pool, source_object_id, "keyframe_dhash").await?;
    let p = fp_repo::get_fingerprint(pool, source_object_id, "keyframe_phash").await?;
    Ok(match (d, p) {
        (Some(d), Some(p))
            if d.algorithm_version == KEYFRAME_ALGORITHM_VERSION
                && p.algorithm_version == KEYFRAME_ALGORITHM_VERSION =>
        {
            Some(keyframes::decode_hashes(&d.data, &p.data))
        }
        _ => None,
    })
}

/// Background job: hash one video's keyframes, then match it against the other side
/// (identified references for a pending video, pending videos for an identified one).
pub async fn run_keyframe_job(state: &WorkerState, source_object_id: Uuid) -> Result<()> {
    if !feature_settings(state).await?.keyframe_hashing_enabled {
        return Ok(());
    }
    if stored_keyframes(state, source_object_id).await?.is_none() {
        let Some(file) = primary_file_for_object(state, source_object_id).await? else {
            return Ok(());
        };
        let materialized = materialize_media_file(state, &file).await?;
        let probed = prism_media::probe_local_file(materialized.path())
            .await
            .ok()
            .and_then(|p| p.duration_ms);
        let duration_ms = match probed {
            Some(d) => d,
            None => sqlx::query_scalar::<_, Option<i64>>(
                "SELECT duration_ms FROM media_items WHERE id = $1",
            )
            .bind(file.item_id)
            .fetch_optional(state.db.pool())
            .await
            .map_err(|e| PrismError::Database(format!("keyframe duration: {e}")))?
            .flatten()
            .unwrap_or(0),
        };
        let frames =
            keyframes::hash_video_keyframes(materialized.path(), duration_ms, KEYFRAME_SAMPLES)
                .await?;
        drop(materialized);
        for (kind, use_phash) in [("keyframe_dhash", false), ("keyframe_phash", true)] {
            fp_repo::upsert_fingerprint(
                state.db.pool(),
                source_object_id,
                kind,
                KEYFRAME_ALGORITHM_VERSION,
                Some(duration_ms),
                Some(frames.len() as i32),
                &keyframes::encode_hashes(&frames, use_phash),
                None,
            )
            .await?;
        }
    }
    match_keyframes(state, source_object_id).await
}

/// Loads every stored keyframe set of `rows`' source objects.
async fn load_sets(
    state: &WorkerState,
    ids: impl Iterator<Item = Uuid>,
) -> Result<HashMap<Uuid, Vec<KeyframeHash>>> {
    let mut out = HashMap::new();
    for id in ids {
        if out.contains_key(&id) {
            continue;
        }
        if let Some(frames) = stored_keyframes(state, id).await? {
            out.insert(id, frames);
        }
    }
    Ok(out)
}

async fn is_identified(state: &WorkerState, source_object_id: Uuid) -> Result<bool> {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM media_files mf JOIN media_items i ON i.id = mf.item_id
                        WHERE mf.source_object_id = $1 AND i.identification_state IN ('matched', 'manual'))",
    )
    .bind(source_object_id)
    .fetch_one(state.db.pool())
    .await
    .map_err(|e| PrismError::Database(format!("is_identified: {e}")))
}

async fn match_keyframes(state: &WorkerState, source_object_id: Uuid) -> Result<()> {
    let Some(mine) = stored_keyframes(state, source_object_id).await? else {
        return Ok(());
    };
    let pool = state.db.pool();
    if is_identified(state, source_object_id).await? {
        // A new reference: offer it to every pending video it matches.
        let Some(item_id) = identified_item_for_object(state, source_object_id).await? else {
            return Ok(());
        };
        let pending = fp_repo::list_unidentified_fingerprints(pool, "keyframe_phash").await?;
        let sets = load_sets(
            state,
            pending
                .iter()
                .map(|f| f.source_object_id)
                .filter(|id| *id != source_object_id),
        )
        .await?;
        for (candidate, frames) in sets {
            let cmp = keyframes::compare_keyframes(&frames, &mine);
            if cmp.confidence() >= KEYFRAME_MIN_CONFIDENCE && cmp.matched >= KEYFRAME_MIN_MATCHED {
                suggest_from_item(state, candidate, item_id, &cmp).await?;
            }
        }
    } else {
        let refs = fp_repo::list_identified_fingerprints(pool, "keyframe_phash").await?;
        let mut by_object: HashMap<Uuid, Uuid> = HashMap::new();
        for (item_id, f) in &refs {
            if f.source_object_id != source_object_id {
                by_object.entry(f.source_object_id).or_insert(*item_id);
            }
        }
        let sets = load_sets(state, by_object.keys().copied()).await?;
        let mut scored: Vec<(Uuid, keyframes::KeyframeComparison)> = sets
            .iter()
            .map(|(so, frames)| (by_object[so], keyframes::compare_keyframes(&mine, frames)))
            .filter(|(_, c)| {
                c.confidence() >= KEYFRAME_MIN_CONFIDENCE && c.matched >= KEYFRAME_MIN_MATCHED
            })
            .collect();
        scored.sort_by(|a, b| {
            b.1.confidence()
                .partial_cmp(&a.1.confidence())
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        for (item_id, cmp) in scored.into_iter().take(MAX_SUGGESTIONS) {
            suggest_from_item(state, source_object_id, item_id, &cmp).await?;
        }
    }
    Ok(())
}

async fn identified_item_for_object(
    state: &WorkerState,
    source_object_id: Uuid,
) -> Result<Option<Uuid>> {
    sqlx::query_scalar(
        "SELECT i.id FROM media_files mf JOIN media_items i ON i.id = mf.item_id
         WHERE mf.source_object_id = $1 AND i.identification_state IN ('matched', 'manual')
         ORDER BY (mf.role = 'primary') DESC LIMIT 1",
    )
    .bind(source_object_id)
    .fetch_optional(state.db.pool())
    .await
    .map_err(|e| PrismError::Database(format!("identified_item_for_object: {e}")))
}

#[derive(sqlx::FromRow)]
struct ReferenceItem {
    item_kind: String,
    title: String,
    year: Option<i32>,
    tmdb: Option<String>,
    series_title: Option<String>,
    series_year: Option<i32>,
    series_tmdb: Option<String>,
    season_number: Option<i32>,
    episode_number: Option<i32>,
}

/// Records a keyframe-hash suggestion on `candidate` pointing at identified item `item_id`. Only
/// items with a TMDB id are suggested, so applying it is an ordinary TMDB identification.
async fn suggest_from_item(
    state: &WorkerState,
    candidate: Uuid,
    item_id: Uuid,
    cmp: &keyframes::KeyframeComparison,
) -> Result<()> {
    let pool = state.db.pool();
    let Some(r) = sqlx::query_as::<_, ReferenceItem>(
        "SELECT i.item_kind, i.title, i.year, i.external_ids->>'tmdb' AS tmdb,
                s.title AS series_title, s.year AS series_year, s.external_ids->>'tmdb' AS series_tmdb,
                ed.season_number, ed.episode_number
         FROM media_items i
         LEFT JOIN media_items se ON se.id = i.parent_id
         LEFT JOIN media_items s ON s.id = se.parent_id
         LEFT JOIN episode_details ed ON ed.item_id = i.id
         WHERE i.id = $1",
    )
    .bind(item_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| PrismError::Database(format!("suggest_from_item: {e}")))?
    else {
        return Ok(());
    };
    let (identify, external_id, title, year, detail) = match r.item_kind.as_str() {
        "movie" => {
            let Some(tmdb) = r.tmdb else { return Ok(()) };
            let req = IdentifyItemRequest {
                provider: "tmdb".into(),
                external_id: tmdb.clone(),
                item_kind: ItemKind::Movie,
                title: Some(r.title.clone()),
                year: r.year,
                season_number: None,
                episode_number: None,
            };
            (
                req,
                format!("tmdb-{tmdb}"),
                r.title.clone(),
                r.year,
                format!("Same picture as “{}” in your library", r.title),
            )
        }
        "episode" => {
            let (Some(tmdb), Some(s), Some(e)) = (r.series_tmdb, r.season_number, r.episode_number)
            else {
                return Ok(());
            };
            let series = r.series_title.unwrap_or_else(|| r.title.clone());
            let req = IdentifyItemRequest {
                provider: "tmdb".into(),
                external_id: tmdb.clone(),
                item_kind: ItemKind::Episode,
                title: Some(series.clone()),
                year: r.series_year,
                season_number: Some(s),
                episode_number: Some(e),
            };
            (
                req,
                format!("tmdb-{tmdb}-s{s:02}e{e:02}"),
                format!("{series} S{s:02}E{e:02}"),
                r.series_year,
                format!("Same picture as “{}” ({series} S{s:02}E{e:02})", r.title),
            )
        }
        _ => return Ok(()),
    };
    fp_repo::upsert_suggestion(
        pool,
        candidate,
        "keyframe_hash",
        &external_id,
        &r.item_kind,
        &title,
        year,
        cmp.confidence(),
        &json!({
            "evidence": format!(
                "{}/{} keyframes within {} bits (mean pHash distance {:.1})",
                cmp.matched, cmp.compared, keyframes::FRAME_MATCH_BITS, cmp.mean_phash_distance
            ),
            "detail": detail,
            "matched_item_id": item_id,
            "identify": identify,
        }),
    )
    .await?;
    Ok(())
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
        if req.item_kind == ItemKind::Track {
            let artist = suggestion.payload.get("artist").and_then(|v| v.as_str());
            let album = suggestion.payload.get("album").and_then(|v| v.as_str());
            sqlx::query(
                "UPDATE music_track_details SET artist_name = COALESCE($2, artist_name),
                        album_artist = COALESCE($2, album_artist), album_name = COALESCE($3, album_name)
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
        );
        let s = settings_from_json(
            &json!({"acoustid_enabled": true, "acoustid_base_url": "  ", "acoustid_api_key": "k"}),
        );
        assert!(s.acoustid_enabled);
        assert_eq!(s.acoustid_base_url, None);
        assert_eq!(s.acoustid_api_key.as_deref(), Some("k"));
    }
}
