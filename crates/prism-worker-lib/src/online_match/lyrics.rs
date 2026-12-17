//! Synced lyrics from LRCLIB for tracks whose file has none (no `.lrc` beside it, nothing
//! embedded). They fill the same `lyrics_lrc` the `LyricsPanel` reads; lyrics found in a file
//! later replace them. A track LRCLIB doesn't know is asked again after 30 days at the earliest.

use prism_core::{JobType, PrismError, Result};
use prism_db::repos::jobs as jobs_repo;
use serde_json::json;
use uuid::Uuid;

use crate::fingerprinting::{feature_settings, UNKNOWN_ARTIST};
use crate::routes::identify::build_lrclib_client;
use crate::state::WorkerState;

/// Days before a track LRCLIB had nothing for is asked again.
const RETRY_DAYS: i32 = 30;

/// Queues a lyrics lookup for each track, when online metadata is on. The job itself decides
/// whether the track still needs one.
pub async fn enqueue(state: &WorkerState, track_ids: &[Uuid]) -> Result<()> {
    if track_ids.is_empty() || !feature_settings(state).await?.online_metadata_enabled {
        return Ok(());
    }
    for id in track_ids {
        jobs_repo::enqueue_job_unless_pending(
            state.db.pool(),
            JobType::FetchLyrics,
            json!({ "item_id": id.to_string() }),
            "item_id",
        )
        .await?;
    }
    Ok(())
}

#[derive(sqlx::FromRow)]
struct TrackForLyrics {
    title: String,
    duration_ms: Option<i64>,
    identification_state: String,
    artist_name: Option<String>,
    album_name: Option<String>,
    has_synced: bool,
    recently_checked: bool,
}

/// Background job: ask LRCLIB for the track's lyrics and keep what it has.
pub async fn run_job(state: &WorkerState, item_id: Uuid) -> Result<()> {
    if !feature_settings(state).await?.online_metadata_enabled {
        return Ok(());
    }
    let track: Option<TrackForLyrics> = sqlx::query_as(
        "SELECT mi.title, mi.duration_ms, mi.identification_state, mt.artist_name, mt.album_name,
                COALESCE(mt.lyrics_lrc, '') <> '' AS has_synced,
                COALESCE(mt.lyrics_checked_at > NOW() - make_interval(days => $2), FALSE)
                    AS recently_checked
         FROM media_items mi JOIN music_track_details mt ON mt.item_id = mi.id
         WHERE mi.id = $1 AND mi.item_kind = 'track'",
    )
    .bind(item_id)
    .bind(RETRY_DAYS)
    .fetch_optional(state.db.pool())
    .await
    .map_err(|e| PrismError::Database(format!("load track for lyrics: {e}")))?;
    let Some(track) = track else {
        return Ok(());
    };
    // A track waiting for a person, or with no artist, has no names to look lyrics up by.
    let artist = track
        .artist_name
        .as_deref()
        .map(str::trim)
        .filter(|a| !a.is_empty() && *a != UNKNOWN_ARTIST);
    let (Some(artist), false, false) = (artist, track.has_synced, track.recently_checked) else {
        return Ok(());
    };
    if !matches!(
        track.identification_state.as_str(),
        "matched" | "manual" | "uncategorized"
    ) {
        return Ok(());
    }
    let found = build_lrclib_client(state)
        .find(
            artist,
            &track.title,
            track.album_name.as_deref(),
            track.duration_ms,
        )
        .await?;
    let (synced, plain) = match found {
        Some(f) if !f.instrumental => (f.synced, f.plain),
        _ => (None, None),
    };
    sqlx::query(
        "UPDATE music_track_details
         SET lyrics_lrc = CASE WHEN COALESCE(lyrics_lrc, '') = '' THEN $2 ELSE lyrics_lrc END,
             lyrics_text = CASE WHEN COALESCE(lyrics_text, '') = '' THEN $3 ELSE lyrics_text END,
             -- The source of the synced lyrics when there are any, else of the plain ones.
             lyrics_source = CASE
                 WHEN COALESCE(lyrics_lrc, '') = '' AND $2::text IS NOT NULL THEN 'lrclib'
                 WHEN COALESCE(lyrics_lrc, '') = '' AND COALESCE(lyrics_text, '') = ''
                      AND $3::text IS NOT NULL THEN 'lrclib'
                 ELSE lyrics_source END,
             lyrics_checked_at = NOW()
         WHERE item_id = $1",
    )
    .bind(item_id)
    .bind(synced)
    .bind(plain)
    .execute(state.db.pool())
    .await
    .map_err(|e| PrismError::Database(format!("store LRCLIB lyrics: {e}")))?;
    Ok(())
}
