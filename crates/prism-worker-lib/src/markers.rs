//! Intro / credits / recap detection (Phase 3 Cycle 6).
//!
//! One `detect_intro_credits` job per *scope*: a TV season (all its episodes are compared with
//! each other) or a single non-episode item. Per item:
//!   1. container chapters named Intro / Credits / Recap / Preview become `chapter` markers;
//!   2. a low-rate audio print of the head and tail windows is computed (read-only: FFmpeg decodes
//!      the file, or a temp copy for S3 sources) and cached in `media_fingerprints`.
//!
//! Then across the season, the longest shared aligned segment in the heads becomes each
//! episode's `fingerprint` intro and in the tails its credits. Manual markers always win
//! (`markers::list_markers` prefers manual > chapter > fingerprint).

use prism_core::{JobType, PrismError, Result};
use prism_db::repos::{
    catalog as catalog_repo, fingerprints as fingerprints_repo, jobs as jobs_repo,
    markers as markers_repo,
};
use prism_media::intro::{self, AudioPrint, MatchParams};
use prism_protocol::events::ServerEvent;
use prism_protocol::phase3::{MarkerType, MediaMarkerDto};
use tracing::{debug, warn};
use uuid::Uuid;

use crate::state::WorkerState;

/// Seconds a season's detection waits for more of its episodes to finish identifying.
pub const DETECT_DEBOUNCE_SECS: i64 = 3;
/// `media_fingerprints.algorithm_version` of the cached head/tail prints.
const PRINT_VERSION: i32 = 1;
const PRINT_KIND: &str = "intro_audio";
/// Plausible intro lengths.
const INTRO_MIN_MS: i64 = 10_000;
const INTRO_MAX_MS: i64 = 180_000;
/// Credits ending this close to the end of the file are snapped to it.
const CREDITS_SNAP_MS: i64 = 5_000;

/// Effective markers of an item (one per type) as DTOs.
pub async fn marker_dtos(state: &WorkerState, item_id: Uuid) -> Result<Vec<MediaMarkerDto>> {
    Ok(markers_repo::list_markers(state.db.pool(), item_id)
        .await?
        .into_iter()
        .filter_map(|m| {
            Some(MediaMarkerDto {
                marker_type: MarkerType::parse(&m.marker_type)?,
                start_ms: m.start_ms,
                end_ms: m.end_ms,
                source: m.source,
                confidence: m.confidence,
            })
        })
        .collect())
}

/// Queues (debounced) detection for the scope an item belongs to: its season for episodes,
/// otherwise the item itself. Only video items are considered.
pub async fn enqueue_for_item(state: &WorkerState, item_id: Uuid) -> Result<bool> {
    if !crate::fingerprinting::feature_settings(state)
        .await?
        .intro_detection_enabled
    {
        return Ok(false);
    }
    let row: Option<(String, Option<Uuid>)> =
        sqlx::query_as("SELECT item_kind, parent_id FROM media_items WHERE id = $1")
            .bind(item_id)
            .fetch_optional(state.db.pool())
            .await
            .map_err(|e| PrismError::Database(format!("enqueue_for_item: {e}")))?;
    let Some((kind, parent)) = row else {
        return Ok(false);
    };
    let scope = match (kind.as_str(), parent) {
        ("episode", Some(season)) => format!("season:{season}"),
        ("episode" | "movie", _) => format!("item:{item_id}"),
        _ => return Ok(false),
    };
    jobs_repo::enqueue_debounced_job(
        state.db.pool(),
        JobType::DetectIntroCredits,
        serde_json::json!({ "scope": scope, "item_id": item_id.to_string() }),
        "scope",
        DETECT_DEBOUNCE_SECS,
    )
    .await
}

struct Analyzed {
    item_id: Uuid,
    media_file_id: Uuid,
    duration_ms: i64,
    head: AudioPrint,
    tail: AudioPrint,
    /// Marker types already provided by container chapters.
    chapter_types: Vec<&'static str>,
}

/// Background job body.
pub async fn run_marker_job(state: &WorkerState, payload: &serde_json::Value) -> Result<()> {
    let scope = payload
        .get("scope")
        .and_then(|v| v.as_str())
        .unwrap_or_default();
    let item_ids: Vec<Uuid> = if let Some(season) = scope.strip_prefix("season:") {
        let season = Uuid::parse_str(season)
            .map_err(|e| PrismError::BadRequest(format!("bad scope: {e}")))?;
        sqlx::query_scalar(
            "SELECT mi.id FROM media_items mi LEFT JOIN episode_details ed ON ed.item_id = mi.id
             WHERE mi.parent_id = $1 AND mi.item_kind = 'episode'
             ORDER BY ed.episode_number NULLS LAST, mi.sort_title",
        )
        .bind(season)
        .fetch_all(state.db.pool())
        .await
        .map_err(|e| PrismError::Database(format!("season episodes: {e}")))?
    } else if let Some(item) = scope.strip_prefix("item:") {
        vec![Uuid::parse_str(item).map_err(|e| PrismError::BadRequest(format!("bad scope: {e}")))?]
    } else {
        return Err(PrismError::BadRequest(format!(
            "unknown marker scope `{scope}`"
        )));
    };

    let mut analyzed = Vec::new();
    for item_id in item_ids {
        match analyze_item(state, item_id).await {
            Ok(Some(a)) => analyzed.push(a),
            Ok(None) => {}
            // A cloud-only episode: the whole season job moves to the cloud lane.
            Err(e @ PrismError::NeedsCloudDownload(_)) => return Err(e),
            Err(e) => warn!(%item_id, error = %e, "intro/credits analysis failed for item"),
        }
    }

    let params = MatchParams::default();
    let heads: Vec<AudioPrint> = analyzed.iter().map(|a| a.head.clone()).collect();
    let tails: Vec<AudioPrint> = analyzed.iter().map(|a| a.tail.clone()).collect();
    let (intros, credits) = tokio::task::spawn_blocking(move || {
        (
            intro::season_consensus(&heads, params),
            intro::season_consensus(&tails, params),
        )
    })
    .await
    .map_err(|e| PrismError::Internal(format!("intro alignment panicked: {e}")))?;

    let pool = state.db.pool();
    for (i, a) in analyzed.iter().enumerate() {
        markers_repo::delete_markers(pool, a.item_id, Some("fingerprint")).await?;
        if let Some((r, conf)) = intros[i] {
            let len = r.end_ms - r.start_ms;
            if (INTRO_MIN_MS..=INTRO_MAX_MS).contains(&len) && !a.chapter_types.contains(&"intro") {
                markers_repo::upsert_marker(
                    pool,
                    a.item_id,
                    Some(a.media_file_id),
                    "intro",
                    r.start_ms.max(0),
                    r.end_ms,
                    "fingerprint",
                    conf,
                )
                .await?;
            }
        }
        if let Some((r, conf)) = credits[i] {
            let end = if a.duration_ms - r.end_ms <= CREDITS_SNAP_MS {
                a.duration_ms
            } else {
                r.end_ms
            };
            if end - r.start_ms >= INTRO_MIN_MS && !a.chapter_types.contains(&"credits") {
                markers_repo::upsert_marker(
                    pool,
                    a.item_id,
                    Some(a.media_file_id),
                    "credits",
                    r.start_ms.max(0),
                    end,
                    "fingerprint",
                    conf,
                )
                .await?;
            }
        }
        state.emit(ServerEvent::MarkersUpdated { item_id: a.item_id });
    }
    debug!(
        scope,
        items = analyzed.len(),
        "intro/credits detection finished"
    );
    Ok(())
}

/// Chapters + cached head/tail prints for one item. `None` when it has no analyzable file.
async fn analyze_item(state: &WorkerState, item_id: Uuid) -> Result<Option<Analyzed>> {
    let pool = state.db.pool();
    let files = catalog_repo::list_media_files_for_item(pool, item_id).await?;
    let Some(file) = files
        .iter()
        .find(|f| f.role == "primary")
        .or_else(|| files.first())
    else {
        return Ok(None);
    };
    let Some(ObjectAnalysis {
        duration_ms,
        head,
        tail,
        chapters,
    }) = object_analysis(state, file).await?
    else {
        return Ok(None);
    };

    // 1. Container chapters.
    markers_repo::delete_markers(pool, item_id, Some("chapter")).await?;
    let mut chapter_types = Vec::new();
    for ch in &chapters {
        let Some(kind) = intro::classify_chapter(&ch.title) else {
            continue;
        };
        if ch.end_ms <= ch.start_ms || chapter_types.contains(&kind.as_str()) {
            continue;
        }
        markers_repo::upsert_marker(
            pool,
            item_id,
            Some(file.id),
            kind.as_str(),
            ch.start_ms.max(0),
            ch.end_ms,
            "chapter",
            1.0,
        )
        .await?;
        chapter_types.push(kind.as_str());
    }
    Ok(Some(Analyzed {
        item_id,
        media_file_id: file.id,
        duration_ms,
        head,
        tail,
        chapter_types,
    }))
}

/// What intro detection needs from one file: its chapters and head / tail audio prints.
struct ObjectAnalysis {
    duration_ms: i64,
    head: AudioPrint,
    tail: AudioPrint,
    chapters: Vec<intro::ProbedChapter>,
}

fn encode_chapters(chapters: &[intro::ProbedChapter]) -> String {
    serde_json::Value::Array(
        chapters
            .iter()
            .map(|c| serde_json::json!({ "title": c.title, "start_ms": c.start_ms, "end_ms": c.end_ms }))
            .collect(),
    )
    .to_string()
}

fn decode_chapters(json: &str) -> Option<Vec<intro::ProbedChapter>> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    v.as_array()?
        .iter()
        .map(|c| {
            Some(intro::ProbedChapter {
                title: c.get("title")?.as_str()?.to_string(),
                start_ms: c.get("start_ms")?.as_i64()?,
                end_ms: c.get("end_ms")?.as_i64()?,
            })
        })
        .collect()
}

/// Chapters + head / tail prints of a file, cached per source object in `media_fingerprints`
/// (prints in `data`, chapters as JSON in `encoded`). The file is only opened on a cache miss,
/// so a cloud-only file analyzed once never has to be downloaded again for intro detection.
async fn object_analysis(
    state: &WorkerState,
    file: &catalog_repo::MediaFileJoinedRow,
) -> Result<Option<ObjectAnalysis>> {
    let pool = state.db.pool();
    let cached = fingerprints_repo::get_fingerprint(pool, file.source_object_id, PRINT_KIND)
        .await?
        .filter(|f| f.algorithm_version == PRINT_VERSION);
    let cached_prints = cached
        .as_ref()
        .and_then(|f| Some((f.duration_ms?, decode_prints(&f.data)?)));
    let cached_chapters = cached
        .as_ref()
        .and_then(|f| decode_chapters(f.encoded.as_deref()?));
    if let (Some((duration_ms, (head, tail))), Some(chapters)) =
        (cached_prints.clone(), cached_chapters)
    {
        return Ok(Some(ObjectAnalysis {
            duration_ms,
            head,
            tail,
            chapters,
        }));
    }

    let materialized = crate::analysis::materialize_media_file(state, file).await?;
    let path = materialized.path().to_path_buf();
    let chapters = intro::probe_chapters(&path).await.unwrap_or_default();
    let (duration_ms, (head, tail)) = match cached_prints {
        Some(c) => c,
        None => {
            let duration_ms = match prism_media::probe_local_file(&path).await?.duration_ms {
                Some(d) if d > 0 => d,
                _ => return Ok(None),
            };
            let head_len = intro::head_window_ms(duration_ms);
            let (tail_start, tail_len) = intro::tail_window_ms(duration_ms);
            let head_pcm = intro::decode_mono_pcm(&path, 0, head_len).await?;
            let tail_pcm = intro::decode_mono_pcm(&path, tail_start, tail_len).await?;
            let prints = tokio::task::spawn_blocking(move || {
                (
                    intro::fingerprint(&head_pcm, 0),
                    intro::fingerprint(&tail_pcm, tail_start),
                )
            })
            .await
            .map_err(|e| PrismError::Internal(format!("intro fingerprint panicked: {e}")))?;
            (duration_ms, prints)
        }
    };
    drop(materialized);
    let frames = (head.hashes.len() + tail.hashes.len()) as i32;
    fingerprints_repo::upsert_fingerprint(
        pool,
        file.source_object_id,
        PRINT_KIND,
        PRINT_VERSION,
        Some(duration_ms),
        Some(frames),
        &encode_prints(&head, &tail),
        Some(&encode_chapters(&chapters)),
    )
    .await?;
    Ok(Some(ObjectAnalysis {
        duration_ms,
        head,
        tail,
        chapters,
    }))
}

/// Caches a video's intro-detection inputs while it is local (used while a cloud-only file is
/// downloaded for its probe, so the later season job does not download it again).
pub async fn prepare_object(state: &WorkerState, source_object_id: Uuid) -> Result<()> {
    if !crate::fingerprinting::feature_settings(state)
        .await?
        .intro_detection_enabled
    {
        return Ok(());
    }
    let Some(file) = crate::analysis::primary_file_for_object(state, source_object_id).await?
    else {
        return Ok(());
    };
    let kind: Option<String> =
        sqlx::query_scalar("SELECT item_kind FROM media_items WHERE id = $1")
            .bind(file.item_id)
            .fetch_optional(state.db.pool())
            .await
            .map_err(|e| PrismError::Database(format!("prepare_object kind: {e}")))?;
    if matches!(kind.as_deref(), Some("episode" | "movie")) {
        object_analysis(state, &file).await?;
    }
    Ok(())
}

/// `u32 LE head length` + head print bytes + tail print bytes.
fn encode_prints(head: &AudioPrint, tail: &AudioPrint) -> Vec<u8> {
    let h = head.to_bytes();
    let mut out = Vec::with_capacity(4 + h.len());
    out.extend_from_slice(&(h.len() as u32).to_le_bytes());
    out.extend_from_slice(&h);
    out.extend_from_slice(&tail.to_bytes());
    out
}

fn decode_prints(data: &[u8]) -> Option<(AudioPrint, AudioPrint)> {
    let len = u32::from_le_bytes(data.get(..4)?.try_into().ok()?) as usize;
    let head = AudioPrint::from_bytes(data.get(4..4 + len)?)?;
    let tail = AudioPrint::from_bytes(data.get(4 + len..)?)?;
    Some((head, tail))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prints_round_trip_through_blob() {
        let head = intro::fingerprint(
            &(0..40_000)
                .map(|i| ((i * 37 % 2000) as i16) - 1000)
                .collect::<Vec<_>>(),
            0,
        );
        let tail = intro::fingerprint(
            &(0..30_000)
                .map(|i| ((i * 91 % 3000) as i16) - 1500)
                .collect::<Vec<_>>(),
            52_000,
        );
        let (h, t) = decode_prints(&encode_prints(&head, &tail)).unwrap();
        assert_eq!(h, head);
        assert_eq!(t, tail);
        assert!(decode_prints(&[1, 0]).is_none());
    }
}
