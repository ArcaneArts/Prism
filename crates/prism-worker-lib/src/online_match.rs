//! Automatic online matching for music and ebooks (Admin → Features, on by default).
//!
//! Files that say too little about themselves (music with no artist tag, ebooks with no author or
//! no cover) are looked up on MusicBrainz or OpenLibrary after ingest:
//!
//! * a **confident** match ([`prism_media::metadata_match`]) fills in what is missing and records
//!   the provider id. It never renames the item or moves it to another album;
//! * a merely **plausible** one is stored as a suggestion and the item goes to Pending;
//! * **nothing related** leaves the item as ingest filed it.
//!
//! Manual and locked identifications are never touched. Lookups use what is already in the
//! database, so they never read or download the file. Jobs run on their own lane, paced to one
//! request per second per service ([`prism_media::polite`]).

use prism_core::{ArtifactKind, ItemKind, JobType, PrismError, Result};
use prism_db::repos::{fingerprints as fp_repo, jobs as jobs_repo};
use prism_media::metadata_match::{
    judge_books, judge_recordings, primary_name, search_title, BookCandidate, BookQuery,
    MatchVerdict, RecordingCandidate, TrackQuery,
};
use prism_protocol::IdentifyItemRequest;
use serde_json::json;
use uuid::Uuid;

use crate::fingerprinting::{feature_settings, flag_for_identification, UNKNOWN_ARTIST};
use crate::ingest::cache_inline_artwork;
use crate::routes::identify::{build_musicbrainz_client, build_openlibrary_client};
use crate::state::WorkerState;

/// Queues an online lookup for each item, when the feature is on.
pub async fn enqueue(state: &WorkerState, item_ids: &[Uuid]) -> Result<()> {
    if item_ids.is_empty() || !feature_settings(state).await?.online_metadata_enabled {
        return Ok(());
    }
    for id in item_ids {
        jobs_repo::enqueue_job_unless_pending(
            state.db.pool(),
            JobType::EnrichMetadata,
            json!({ "item_id": id.to_string() }),
            "item_id",
        )
        .await?;
    }
    Ok(())
}

#[derive(sqlx::FromRow)]
struct ItemForMatch {
    item_kind: String,
    identification_state: String,
    metadata_locked: bool,
    title: String,
    duration_ms: Option<i64>,
    artist_name: Option<String>,
    author: Option<String>,
    isbn: Option<String>,
    format: Option<String>,
    source_object_id: Option<Uuid>,
}

/// Background job: look the item up and apply, suggest or leave it.
pub async fn run_job(state: &WorkerState, item_id: Uuid) -> Result<()> {
    if !feature_settings(state).await?.online_metadata_enabled {
        return Ok(());
    }
    let item: Option<ItemForMatch> = sqlx::query_as(
        "SELECT i.item_kind, i.identification_state, i.metadata_locked, i.title, i.duration_ms,
                mt.artist_name, eb.author, eb.isbn, eb.format,
                (SELECT mf.source_object_id FROM media_files mf
                  WHERE mf.item_id = i.id ORDER BY mf.part_index NULLS FIRST LIMIT 1) AS source_object_id
         FROM media_items i
         LEFT JOIN music_track_details mt ON mt.item_id = i.id
         LEFT JOIN ebook_details eb ON eb.item_id = i.id
         WHERE i.id = $1",
    )
    .bind(item_id)
    .fetch_optional(state.db.pool())
    .await
    .map_err(|e| PrismError::Database(format!("load item for online match: {e}")))?;
    let Some(item) = item else {
        return Ok(());
    };
    let automatic = matches!(
        item.identification_state.as_str(),
        "matched" | "uncategorized"
    );
    if item.metadata_locked || !automatic {
        return Ok(());
    }
    match item.item_kind.as_str() {
        "track" => match_track(state, item_id, &item).await,
        "ebook" => match_ebook(state, item_id, &item).await,
        _ => Ok(()),
    }
}

async fn match_track(state: &WorkerState, item_id: Uuid, item: &ItemForMatch) -> Result<()> {
    let artist = item
        .artist_name
        .clone()
        .filter(|a| !a.trim().is_empty() && a != UNKNOWN_ARTIST);
    let query = TrackQuery {
        title: item.title.clone(),
        artist,
        duration_ms: item.duration_ms,
    };
    let search_artist = query.artist.as_deref().and_then(primary_name);
    let candidates = build_musicbrainz_client(state)
        .find_recordings(&search_title(&query.title), search_artist.as_deref())
        .await?;
    match judge_recordings(&query, &candidates) {
        MatchVerdict::Confident(c) => apply_recording(state, item_id, &c).await,
        MatchVerdict::Suggestions(list) => {
            let Some(so_id) = item.source_object_id else {
                return Ok(());
            };
            for (c, score) in &list {
                suggest_recording(state, so_id, c, *score).await?;
            }
            flag_for_identification(state, so_id, &[item_id]).await
        }
        MatchVerdict::NoMatch => Ok(()),
    }
}

async fn apply_recording(state: &WorkerState, item_id: Uuid, c: &RecordingCandidate) -> Result<()> {
    let mut ids = json!({ "musicbrainz": c.recording_id });
    if let Some(release) = &c.release_id {
        ids["musicbrainz_release"] = json!(release);
    }
    sqlx::query(
        "UPDATE media_items SET external_ids = external_ids || $2, year = COALESCE(year, $3),
                updated_at = NOW()
         WHERE id = $1 AND metadata_locked = FALSE
           AND identification_state IN ('matched', 'uncategorized')",
    )
    .bind(item_id)
    .bind(&ids)
    .bind(c.year)
    .execute(state.db.pool())
    .await
    .map_err(|e| PrismError::Database(format!("apply MusicBrainz match: {e}")))?;
    Ok(())
}

async fn suggest_recording(
    state: &WorkerState,
    source_object_id: Uuid,
    c: &RecordingCandidate,
    score: f32,
) -> Result<()> {
    let detail = match &c.release_title {
        Some(album) if !c.artist_credit.is_empty() => {
            Some(format!("{} · {album}", c.artist_credit))
        }
        Some(album) => Some(album.clone()),
        None => (!c.artist_credit.is_empty()).then(|| c.artist_credit.clone()),
    };
    let identify = IdentifyItemRequest {
        provider: "musicbrainz".into(),
        external_id: c.recording_id.clone(),
        item_kind: ItemKind::Track,
        title: Some(c.title.clone()),
        year: c.year,
        season_number: None,
        episode_number: None,
    };
    fp_repo::upsert_suggestion(
        state.db.pool(),
        source_object_id,
        "musicbrainz",
        &c.recording_id,
        ItemKind::Track.as_str(),
        &c.title,
        c.year,
        score,
        &json!({
            "evidence": format!("MusicBrainz, {}% alike", (score * 100.0).round()),
            "detail": detail,
            "artist": (!c.artist_credit.is_empty()).then_some(&c.artist_credit),
            "identify": identify,
        }),
    )
    .await?;
    Ok(())
}

async fn match_ebook(state: &WorkerState, item_id: Uuid, item: &ItemForMatch) -> Result<()> {
    // A book ingest could not title is waiting for a person; a title search would be noise.
    let format = item.format.as_deref().unwrap_or("").to_ascii_uppercase();
    if item.title == format!("Untitled {format}") {
        return Ok(());
    }
    let query = BookQuery {
        title: item.title.clone(),
        author: item.author.clone().filter(|a| !a.trim().is_empty()),
        isbn: item.isbn.clone().filter(|i| !i.trim().is_empty()),
    };
    let candidates = build_openlibrary_client(state)
        .find_books(query.isbn.as_deref(), &query.title, query.author.as_deref())
        .await?;
    match judge_books(&query, &candidates) {
        MatchVerdict::Confident(c) => {
            sqlx::query(
                "UPDATE media_items SET external_ids = external_ids || $2,
                        year = COALESCE(year, $3), updated_at = NOW()
                 WHERE id = $1 AND metadata_locked = FALSE
                   AND identification_state IN ('matched', 'uncategorized')",
            )
            .bind(item_id)
            .bind(json!({ "openlibrary": c.work_id }))
            .bind(c.year)
            .execute(state.db.pool())
            .await
            .map_err(|e| PrismError::Database(format!("apply OpenLibrary match: {e}")))?;
            let author = c.authors.first().map(String::as_str);
            fill_book_details(
                state,
                item_id,
                author,
                false,
                c.cover_url.as_deref(),
                &c.work_id,
            )
            .await?;
            Ok(())
        }
        MatchVerdict::Suggestions(list) => {
            let Some(so_id) = item.source_object_id else {
                return Ok(());
            };
            for (c, score) in &list {
                suggest_book(state, so_id, c, *score).await?;
            }
            flag_for_identification(state, so_id, &[item_id]).await
        }
        MatchVerdict::NoMatch => Ok(()),
    }
}

async fn suggest_book(
    state: &WorkerState,
    source_object_id: Uuid,
    c: &BookCandidate,
    score: f32,
) -> Result<()> {
    let author = (!c.authors.is_empty()).then(|| c.authors.join(", "));
    let identify = IdentifyItemRequest {
        provider: "openlibrary".into(),
        external_id: c.work_id.clone(),
        item_kind: ItemKind::Ebook,
        title: Some(c.title.clone()),
        year: c.year,
        season_number: None,
        episode_number: None,
    };
    fp_repo::upsert_suggestion(
        state.db.pool(),
        source_object_id,
        "openlibrary",
        &c.work_id,
        ItemKind::Ebook.as_str(),
        &c.title,
        c.year,
        score,
        &json!({
            "evidence": format!("OpenLibrary, {}% alike", (score * 100.0).round()),
            "detail": author,
            "author": c.authors.first(),
            "cover_url": c.cover_url,
            "identify": identify,
        }),
    )
    .await?;
    Ok(())
}

/// Fills a book's author and cover from OpenLibrary. `replace_author` is for a match someone
/// picked; an automatic match only fills an empty author. A cover is only added when the book has
/// none, and a failed cover download leaves the book as it is.
pub(crate) async fn fill_book_details(
    state: &WorkerState,
    item_id: Uuid,
    author: Option<&str>,
    replace_author: bool,
    cover_url: Option<&str>,
    work_id: &str,
) -> Result<()> {
    let pool = state.db.pool();
    if let Some(author) = author {
        let sql = if replace_author {
            "UPDATE ebook_details SET author = $2 WHERE item_id = $1"
        } else {
            "UPDATE ebook_details SET author = $2 WHERE item_id = $1 AND COALESCE(author, '') = ''"
        };
        sqlx::query(sql)
            .bind(item_id)
            .bind(author)
            .execute(pool)
            .await
            .map_err(|e| PrismError::Database(format!("fill book author: {e}")))?;
    }
    let has_cover: bool =
        sqlx::query_scalar("SELECT poster_artifact_id IS NOT NULL FROM media_items WHERE id = $1")
            .bind(item_id)
            .fetch_one(pool)
            .await
            .map_err(|e| PrismError::Database(format!("check book cover: {e}")))?;
    let Some(url) = cover_url.filter(|_| !has_cover) else {
        return Ok(());
    };
    let poster = match build_openlibrary_client(state).download_cover(url).await {
        Ok((bytes, mime)) => {
            cache_inline_artwork(
                state,
                &format!("openlibrary:cover:{work_id}"),
                ArtifactKind::Poster,
                &mime,
                &bytes,
            )
            .await
        }
        Err(e) => Err(e),
    };
    match poster {
        Ok(poster_id) => {
            sqlx::query(
                "UPDATE media_items SET poster_artifact_id = COALESCE(poster_artifact_id, $2)
                 WHERE id = $1",
            )
            .bind(item_id)
            .bind(poster_id)
            .execute(pool)
            .await
            .map_err(|e| PrismError::Database(format!("set book cover: {e}")))?;
        }
        Err(e) => tracing::warn!(%item_id, error = %e, "OpenLibrary cover download failed"),
    }
    Ok(())
}
