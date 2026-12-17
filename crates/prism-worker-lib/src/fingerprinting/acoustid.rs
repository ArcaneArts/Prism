//! AcoustID: Chromaprint fingerprints of untagged music, looked up on the AcoustID web service.

use prism_core::{ItemKind, PrismError, Result};
use prism_db::repos::fingerprints as fp_repo;
use prism_media::acoustid::{self, AcoustIdClient, CHROMAPRINT_ALGORITHM_VERSION};
use prism_protocol::IdentifyItemRequest;
use serde_json::json;
use uuid::Uuid;

use super::{feature_settings, flag_for_identification, ACOUSTID_MIN_SCORE, MAX_SUGGESTIONS};
use crate::analysis::{materialize_media_file, primary_file_for_object};
use crate::state::WorkerState;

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
            person: None,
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
                "base_score": m.score,
                "length_ms": m.duration_secs.map(|s| (s * 1000.0).round() as i64),
                "detail": detail,
                "acoustid": m.acoustid,
                "artist": artist,
                "album": m.album,
                "identify": identify,
            }),
        )
        .await?;
    }
    super::reconcile(state, source_object_id).await
}
