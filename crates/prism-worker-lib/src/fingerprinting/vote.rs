//! The majority vote on a track's suggestions. Every source that answered (the AcoustID
//! fingerprint, Deezer, iTunes, MusicBrainz) is weighed against the others and against the
//! file's own words ([`tally_opinions`]): answers several sources agree on rise, and a
//! fingerprint hit that contradicts the file's artist and title sinks. When the fingerprint and a
//! catalog agree, the track is matched without asking.
//!
//! Runs after either job adds suggestions, so the order the jobs finish in does not matter.

use prism_core::{PrismError, Result};
use prism_db::repos::fingerprints as fp_repo;
use prism_media::metadata_match::{tally_opinions, FileWords, Opinion, Tally, TrackQuery};
use prism_protocol::IdentifyItemRequest;
use serde_json::{json, Value};
use uuid::Uuid;

use super::UNKNOWN_ARTIST;
use crate::state::WorkerState;

#[derive(sqlx::FromRow)]
struct TrackRow {
    id: Uuid,
    title: String,
    artist_name: Option<String>,
    duration_ms: Option<i64>,
    automatic: bool,
}

fn source_name(source: &str) -> &str {
    match source {
        "acoustid" => "the AcoustID fingerprint",
        "deezer" => "Deezer",
        "itunes" => "iTunes",
        "musicbrainz" => "MusicBrainz",
        "file" => "the file name",
        other => other,
    }
}

fn evidence(t: &Tally, o: &Opinion, file: &TrackQuery) -> String {
    if t.agree.len() > 1 {
        let names: Vec<&str> = t.agree.iter().map(|s| source_name(s)).collect();
        let mut text = names.join(" + ");
        if let Some(first) = text.get(..1) {
            text = first.to_uppercase() + &text[1..];
        }
        return format!("{text} agree");
    }
    if !o.fingerprint {
        let source = source_name(&o.source);
        return format!("Only {source}, {}% alike", (o.score * 100.0).round());
    }
    match (&t.file, &file.artist) {
        (FileWords::Contradict, Some(artist)) => format!(
            "Only the AcoustID fingerprint ({:.2}); the file says {artist} — {}",
            o.score, file.title
        ),
        _ => format!("Only the AcoustID fingerprint ({:.2})", o.score),
    }
}

/// Re-weighs a file's track suggestions and applies one when the vote settles it.
pub(crate) async fn reconcile(state: &WorkerState, source_object_id: Uuid) -> Result<()> {
    let pool = state.db.pool();
    let rows: Vec<_> = fp_repo::list_suggestions(pool, source_object_id)
        .await?
        .into_iter()
        .filter(|r| r.item_kind == "track")
        .collect();
    if rows.is_empty() {
        return Ok(());
    }
    let Some(track): Option<TrackRow> = sqlx::query_as(
        "SELECT i.id, i.title, mt.artist_name, i.duration_ms,
                (i.item_kind = 'track' AND NOT i.metadata_locked
                 AND i.identification_state IN ('matched', 'uncategorized')) AS automatic
         FROM media_files mf JOIN media_items i ON i.id = mf.item_id
         LEFT JOIN music_track_details mt ON mt.item_id = i.id
         WHERE mf.source_object_id = $1 AND (i.item_kind = 'track'
            OR (i.item_kind = 'unclassified_audio' AND i.identification_state = 'uncategorized'))
         ORDER BY (i.item_kind = 'track') DESC, mf.part_index NULLS FIRST, mf.id LIMIT 1",
    )
    .bind(source_object_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| PrismError::Database(format!("load track for vote: {e}")))?
    else {
        return Ok(());
    };
    let file = TrackQuery {
        title: track.title.clone(),
        artist: track
            .artist_name
            .clone()
            .filter(|a| !a.trim().is_empty() && a != UNKNOWN_ARTIST),
        duration_ms: track.duration_ms,
    };
    let opinions: Vec<Opinion> = rows
        .iter()
        .map(|r| {
            let text = |k: &str| r.payload.get(k).and_then(Value::as_str);
            Opinion {
                source: r.provider.clone(),
                fingerprint: r.provider == "acoustid",
                title: r.title.clone(),
                artists: text("artist").map(str::to_string).into_iter().collect(),
                length_ms: r.payload.get("length_ms").and_then(Value::as_i64),
                score: r
                    .payload
                    .get("base_score")
                    .and_then(Value::as_f64)
                    .map(|s| s as f32)
                    .unwrap_or(r.confidence),
            }
        })
        .collect();
    let tallies = tally_opinions(&file, &opinions);

    for ((row, o), t) in rows.iter().zip(&opinions).zip(&tallies) {
        let mut payload = row.payload.clone();
        payload["base_score"] = json!(o.score);
        payload["sources"] = json!(t.agree);
        payload["evidence"] = json!(evidence(t, o, &file));
        sqlx::query("UPDATE identify_suggestions SET confidence = $2, payload = $3 WHERE id = $1")
            .bind(row.id)
            .bind(t.confidence)
            .bind(&payload)
            .execute(pool)
            .await
            .map_err(|e| PrismError::Database(format!("store vote: {e}")))?;
    }

    if !track.automatic {
        return Ok(());
    }
    // The best catalog answer the fingerprint confirms: the catalog brings album and cover.
    let settled = rows
        .iter()
        .zip(&opinions)
        .zip(&tallies)
        .filter(|((_, o), t)| !o.fingerprint && t.settled(&opinions))
        .max_by(|a, b| a.1.confidence.total_cmp(&b.1.confidence));
    let Some(((row, _), t)) = settled else {
        return Ok(());
    };
    let Ok(req) = serde_json::from_value::<IdentifyItemRequest>(
        row.payload.get("identify").cloned().unwrap_or_default(),
    ) else {
        return Ok(());
    };
    let c = crate::online_match::candidate_from_suggestion(&req, &row.payload);
    tracing::info!(item_id = %track.id, sources = ?t.agree, title = %c.title, "sources agree on a track");
    crate::online_match::apply_agreed(state, track.id, &c).await?;
    fp_repo::clear_suggestions(pool, source_object_id).await
}
