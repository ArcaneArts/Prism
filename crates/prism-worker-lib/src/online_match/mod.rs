//! Automatic online matching for music, ebooks, audiobooks and podcasts (Admin → Features, on by
//! default).
//!
//! Files that say too little about themselves are looked up after ingest: music missing an artist
//! tag, an album or a cover in Deezer, iTunes and MusicBrainz ([`music`]); ebooks with no author or
//! no cover in OpenLibrary; audiobooks in Audible and Audnexus, then Open Library, and podcast
//! shows in the iTunes directory ([`listen`]); synced lyrics in LRCLIB ([`lyrics`]).
//!
//! * a **confident** match ([`prism_media::metadata_match`]) is applied: a track takes the
//!   catalog's names, album and cover (a tagged track keeps its names); a book gains its author
//!   and cover;
//! * a merely **plausible** one is stored as a suggestion and the item goes to Pending;
//! * **nothing related** leaves the item as ingest filed it.
//!
//! Manual and locked identifications are never touched. Lookups use what is already in the
//! database, so they never read or download the file. Jobs run on their own lane, paced per
//! service ([`prism_media::polite`]).

mod listen;
pub mod lyrics;
mod music;

pub(crate) use listen::{apply_chosen_audiobook, apply_chosen_podcast};
pub(crate) use music::{apply_agreed, apply_chosen, candidate_from_suggestion};

use prism_core::{ArtifactKind, ItemKind, JobType, PrismError, Result};
use prism_db::repos::{fingerprints as fp_repo, jobs as jobs_repo};
use prism_media::ebook::UnorderedCredit;
use prism_media::metadata_match::{judge_books, BookCandidate, BookQuery, MatchVerdict};
use prism_protocol::{IdentifyItemRequest, ServerEvent};
use serde_json::json;
use uuid::Uuid;

use crate::fingerprinting::{feature_settings, flag_for_identification};
use crate::ingest::cache_inline_artwork;
use crate::routes::identify::build_openlibrary_client;
use crate::state::WorkerState;

/// Queues an online lookup for each track, when the feature is on. `tagged` tracks are named by
/// their tags, so a match only fills in what they lack.
pub async fn enqueue_tracks(state: &WorkerState, tracks: &[(Uuid, bool)]) -> Result<()> {
    if tracks.is_empty() || !feature_settings(state).await?.online_metadata_enabled {
        return Ok(());
    }
    for (id, tagged) in tracks {
        jobs_repo::enqueue_job_unless_pending(
            state.db.pool(),
            JobType::EnrichMetadata,
            json!({ "item_id": id.to_string(), "tagged": tagged }),
            "item_id",
        )
        .await?;
    }
    Ok(())
}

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
pub(crate) struct ItemForMatch {
    item_kind: String,
    identification_state: String,
    metadata_locked: bool,
    title: String,
    duration_ms: Option<i64>,
    artist_name: Option<String>,
    author: Option<String>,
    isbn: Option<String>,
    format: Option<String>,
    unordered_credit: bool,
    source_object_id: Option<Uuid>,
}

/// Background job: look the item up and apply, suggest or leave it.
pub async fn run_job(state: &WorkerState, item_id: Uuid, tagged: bool) -> Result<()> {
    if !feature_settings(state).await?.online_metadata_enabled {
        return Ok(());
    }
    let item: Option<ItemForMatch> = sqlx::query_as(
        "SELECT i.item_kind, i.identification_state, i.metadata_locked, i.title, i.duration_ms,
                mt.artist_name, eb.author, eb.isbn, eb.format,
                i.external_ids @> '{\"prism_order_guess\":true}' AS unordered_credit,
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
        "track" => {
            music::match_track(state, item_id, &item, tagged).await?;
            // Once the track's names are settled, its lyrics.
            lyrics::enqueue(state, &[item_id]).await
        }
        "unclassified_audio" if !prism_media::is_generic_audio_title(&item.title) => {
            music::match_track(state, item_id, &item, false).await
        }
        "ebook" => match_ebook(state, item_id, &item).await,
        "audiobook" => listen::match_audiobook(state, item_id).await,
        "podcast_episode" => listen::match_podcast(state, item_id).await,
        _ => Ok(()),
    }
}

async fn match_ebook(state: &WorkerState, item_id: Uuid, item: &ItemForMatch) -> Result<()> {
    let format = item.format.as_deref().unwrap_or("").to_ascii_uppercase();
    let untitled = item.title == format!("Untitled {format}");
    let query = BookQuery {
        title: item.title.clone(),
        author: item.author.clone().filter(|a| !a.trim().is_empty()),
        isbn: item.isbn.clone().filter(|i| !i.trim().is_empty()),
    };
    if untitled && query.isbn.is_none() {
        return Ok(());
    }
    let client = build_openlibrary_client(state);
    let check_order = item.unordered_credit && query.author.is_none() && query.isbn.is_none();
    let verdict = if check_order {
        let Some(credit) = UnorderedCredit::from_stem(&query.title) else {
            return Ok(());
        };
        client.resolve_credit(credit).await?
    } else {
        let candidates = client
            .find_books(query.isbn.as_deref(), &query.title, query.author.as_deref())
            .await?;
        judge_books(&query, &candidates)
    };
    match verdict {
        MatchVerdict::Confident(candidate) => {
            let recovered =
                ((untitled && candidate.by_isbn && item.identification_state == "uncategorized")
                    || check_order)
                    .then(|| candidate.title.trim());
            let library_id: Option<Uuid> = sqlx::query_scalar(
                "WITH matched AS (
                    UPDATE media_items AS item SET external_ids = (external_ids - 'prism_order_guess') || $2,
                        year = COALESCE(year, $3), updated_at = NOW(),
                        title = COALESCE($4, title), sort_title = COALESCE($5, sort_title),
                        identification_state = CASE WHEN $4 IS NULL THEN identification_state ELSE 'matched' END
                    FROM ebook_details AS book
                    WHERE item.id = $1 AND book.item_id = item.id AND item.item_kind = 'ebook'
                      AND NOT item.metadata_locked AND item.identification_state = $6
                      AND item.title = $7 AND book.isbn IS NOT DISTINCT FROM $8
                      AND book.author IS NOT DISTINCT FROM $10
                      AND (item.external_ids @> '{\"prism_order_guess\":true}') = $11
                    RETURNING item.id, item.library_id
                 )
                 UPDATE ebook_details SET author = COALESCE(NULLIF(author, ''), $9)
                 FROM matched WHERE item_id = matched.id RETURNING matched.library_id",
            )
            .bind(item_id)
            .bind(json!({ "openlibrary": candidate.work_id }))
            .bind(candidate.year)
            .bind(recovered)
            .bind(recovered.map(str::to_ascii_lowercase))
            .bind(&item.identification_state)
            .bind(&item.title)
            .bind(&item.isbn)
            .bind(candidate.authors.first())
            .bind(&item.author)
            .bind(item.unordered_credit)
            .fetch_optional(state.db.pool())
            .await
            .map_err(|error| PrismError::Database(format!("apply OpenLibrary match: {error}")))?;
            let Some(library_id) = library_id else {
                return Ok(());
            };
            if let Some(title) = recovered {
                state.emit(ServerEvent::ItemIdentified {
                    item_id,
                    library_id,
                    title: title.into(),
                });
            }
            fill_book_cover(
                state,
                item_id,
                false,
                candidate.cover_url.as_deref(),
                &candidate.work_id,
            )
            .await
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
        person: None,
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

pub(crate) async fn fill_book_cover(
    state: &WorkerState,
    item_id: Uuid,
    manual: bool,
    cover_url: Option<&str>,
    work_id: &str,
) -> Result<()> {
    let pool = state.db.pool();
    let Some(url) = cover_url else {
        return Ok(());
    };
    let needs_cover: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM media_items WHERE id = $1 AND poster_artifact_id IS NULL
            AND external_ids->>'openlibrary' = $2 AND ($3 OR NOT metadata_locked))",
    )
    .bind(item_id)
    .bind(work_id)
    .bind(manual)
    .fetch_one(pool)
    .await
    .map_err(|error| PrismError::Database(format!("check book cover: {error}")))?;
    if !needs_cover {
        return Ok(());
    }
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
                "UPDATE media_items SET poster_artifact_id = $2
                 WHERE id = $1 AND poster_artifact_id IS NULL AND external_ids->>'openlibrary' = $3
                   AND ($4 OR (NOT metadata_locked AND identification_state IN ('matched', 'uncategorized')))",
            )
            .bind(item_id)
            .bind(poster_id)
            .bind(work_id)
            .bind(manual)
            .execute(pool)
            .await
            .map_err(|e| PrismError::Database(format!("set book cover: {e}")))?;
        }
        Err(e) => tracing::warn!(%item_id, error = %e, "OpenLibrary cover download failed"),
    }
    Ok(())
}
