//! Keyframe perceptual hashes: unidentified videos are compared with identified ones.

use std::collections::HashMap;

use prism_core::{ItemKind, PrismError, Result};
use prism_db::repos::fingerprints as fp_repo;
use prism_media::keyframes::{self, KeyframeHash, KEYFRAME_ALGORITHM_VERSION, KEYFRAME_SAMPLES};
use prism_protocol::IdentifyItemRequest;
use serde_json::json;
use uuid::Uuid;

use super::{feature_settings, KEYFRAME_MIN_CONFIDENCE, KEYFRAME_MIN_MATCHED, MAX_SUGGESTIONS};
use crate::analysis::{materialize_media_file, primary_file_for_object};
use crate::state::WorkerState;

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
                person: None,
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
                person: None,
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
