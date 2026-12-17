//! Online details for audiobooks and podcasts.
//!
//! * **Audiobooks.** An ASIN in the book's name or sidecar goes straight to Audnexus. Without
//!   one, Audible's catalog search finds it by title and author ([`judge_audiobooks`]). A
//!   confident match fills what the book lacks: author, narrators, series and position, year,
//!   summary, cover and, for a single file of the same length, its chapters. When several
//!   editions match and nothing tells them apart, only what every edition shares is used. A book
//!   Audible doesn't know falls back to Open Library for its author, year and cover. Names the
//!   book's files gave (tags, sidecars) are never replaced; an `Author - Title` name whose order
//!   was a guess is turned around when only the other order matches.
//! * **Podcasts.** The show's name is looked up in the iTunes directory once (cached in
//!   `provider_lookups`). A show found by its name, or the only one holding every word of it,
//!   gives its episodes the directory's name and artwork.

use prism_core::{ArtifactKind, PrismError, Result};
use prism_db::repos::phase2 as phase2_repo;
use prism_media::audible::AudibleProduct;
use prism_media::itunes::{judge_podcast, PodcastCandidate};
use prism_media::metadata_match::{judge_audiobooks, AudiobookMatch, AudiobookQuery};
use prism_media::{normalize_title, AudnexusBook};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::ingest::cache_inline_artwork;
use crate::routes::identify::{
    build_audible_client, build_audnexus_client, build_itunes_client, build_openlibrary_client,
};
use crate::state::WorkerState;

/// Days a cached directory answer is trusted.
const LOOKUP_FRESH_DAYS: i32 = 30;

#[derive(sqlx::FromRow)]
struct BookRow {
    title: String,
    duration_ms: Option<i64>,
    external_ids: Value,
    has_cover: bool,
    author: Option<String>,
    asin: Option<String>,
    chapters: i64,
    parts: i64,
}

fn non_empty(s: Option<String>) -> Option<String> {
    s.map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
}

/// The question a lookup answered. The chapter count is part of it: a rescan that rebuilds a
/// single file's one chapter asks again, so Audnexus's chapters come back.
fn lookup_key(title: &str, author: Option<&str>, asin: Option<&str>, chapters: i64) -> String {
    format!(
        "{}|{}|{}|{chapters}",
        normalize_title(title),
        normalize_title(author.unwrap_or("")),
        asin.unwrap_or("")
    )
}

/// Background job for one audiobook.
pub(super) async fn match_audiobook(state: &WorkerState, item_id: Uuid) -> Result<()> {
    let pool = state.db.pool();
    let book: Option<BookRow> = sqlx::query_as(
        "SELECT mi.title, mi.duration_ms, mi.external_ids,
                mi.poster_artifact_id IS NOT NULL AS has_cover,
                ad.author, ad.asin,
                (SELECT COUNT(*) FROM media_chapters c WHERE c.item_id = mi.id) AS chapters,
                (SELECT COUNT(*) FROM media_files f WHERE f.item_id = mi.id) AS parts
         FROM media_items mi JOIN audiobook_details ad ON ad.item_id = mi.id
         WHERE mi.id = $1",
    )
    .bind(item_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| PrismError::Database(format!("load audiobook for online match: {e}")))?;
    let Some(book) = book else {
        return Ok(());
    };
    let author = non_empty(book.author.clone());
    let asin = non_empty(book.asin.clone());
    // The same question was answered already: a later part of the same book changes nothing.
    let key = lookup_key(
        &book.title,
        author.as_deref(),
        asin.as_deref(),
        book.chapters,
    );
    if book
        .external_ids
        .get("prism_listen_lookup")
        .and_then(Value::as_str)
        == Some(&key)
    {
        return Ok(());
    }
    let guessed = book
        .external_ids
        .get("prism_order_guess")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let mut found: Option<(String, bool, Option<AudibleProduct>, bool)> =
        asin.clone().map(|a| (a, true, None, false));
    if found.is_none() {
        let audible = build_audible_client(state);
        let mut attempts = vec![(book.title.clone(), author.clone(), false)];
        if let (true, Some(a)) = (guessed, &author) {
            attempts.push((a.clone(), Some(book.title.clone()), true));
        }
        for (title, by, swapped) in attempts {
            let products = audible.search(&title, by.as_deref()).await?;
            let q = AudiobookQuery {
                title,
                author: by,
                duration_ms: book.duration_ms,
            };
            if let Some(AudiobookMatch {
                product,
                edition_certain,
            }) = judge_audiobooks(&q, &products)
            {
                found = Some((
                    product.asin.clone(),
                    edition_certain,
                    Some(product),
                    swapped,
                ));
                break;
            }
        }
    }

    match found {
        Some((asin, certain, product, swapped)) => {
            let nexus = build_audnexus_client(state).book(&asin).await?;
            apply_audiobook(
                state,
                item_id,
                &book,
                Found {
                    asin: &asin,
                    certain,
                    swapped,
                    replace: false,
                    product: product.as_ref(),
                    book: nexus.as_ref(),
                },
            )
            .await?;
        }
        None => open_library_fallback(state, item_id, &book, author.as_deref()).await?,
    }
    // The question as the book stands now, so the next ingest of it asks nothing new.
    let (title, author, asin, chapters): (String, Option<String>, Option<String>, i64) =
        sqlx::query_as(
            "SELECT mi.title, ad.author, ad.asin,
                    (SELECT COUNT(*) FROM media_chapters c WHERE c.item_id = mi.id)
             FROM media_items mi JOIN audiobook_details ad ON ad.item_id = mi.id
             WHERE mi.id = $1",
        )
        .bind(item_id)
        .fetch_one(pool)
        .await
        .map_err(|e| PrismError::Database(format!("reload audiobook: {e}")))?;
    let key = lookup_key(
        &title,
        non_empty(author).as_deref(),
        non_empty(asin).as_deref(),
        chapters,
    );
    sqlx::query(
        "UPDATE media_items
         SET external_ids = (external_ids - 'prism_order_guess') || $2, updated_at = NOW()
         WHERE id = $1",
    )
    .bind(item_id)
    .bind(json!({ "prism_listen_lookup": key }))
    .execute(pool)
    .await
    .map_err(|e| PrismError::Database(format!("record audiobook lookup: {e}")))?;
    Ok(())
}

struct Found<'a> {
    asin: &'a str,
    /// The edition is the one on disk (see [`AudiobookMatch::edition_certain`]).
    certain: bool,
    /// The book's `X - Y` name was read the wrong way round.
    swapped: bool,
    /// Picked by hand (Fix match): the catalog's values replace the book's own.
    replace: bool,
    product: Option<&'a AudibleProduct>,
    book: Option<&'a AudnexusBook>,
}

/// Fills the book from its catalog entry.
async fn apply_audiobook(
    state: &WorkerState,
    item_id: Uuid,
    row: &BookRow,
    f: Found<'_>,
) -> Result<()> {
    let pool = state.db.pool();
    let names = |list: Vec<String>| {
        let list: Vec<String> = list.into_iter().filter(|n| !n.trim().is_empty()).collect();
        (!list.is_empty()).then(|| list.join(", "))
    };
    let authors = names(
        f.book
            .map(|b| b.authors.iter().map(|a| a.name.clone()).collect())
            .filter(|v: &Vec<String>| !v.is_empty())
            .or_else(|| f.product.map(|p| p.authors.clone()))
            .unwrap_or_default(),
    );
    let narrators = names(
        f.book
            .map(|b| b.narrators.iter().map(|a| a.name.clone()).collect())
            .filter(|v: &Vec<String>| !v.is_empty())
            .or_else(|| f.product.map(|p| p.narrators.clone()))
            .unwrap_or_default(),
    );
    let catalog_title = f
        .book
        .map(|b| b.title.clone())
        .or_else(|| f.product.map(|p| p.title.clone()));
    let series = f.book.and_then(|b| b.series_primary.clone());
    let year = f
        .book
        .and_then(AudnexusBook::year)
        .or_else(|| f.product.and_then(|p| p.year));
    let summary = f.book.and_then(AudnexusBook::plain_summary);

    if f.swapped || f.replace {
        if let Some(t) = &catalog_title {
            sqlx::query("UPDATE media_items SET title = $2, sort_title = $3 WHERE id = $1")
                .bind(item_id)
                .bind(t)
                .bind(t.to_lowercase())
                .execute(pool)
                .await
                .map_err(|e| PrismError::Database(format!("rename audiobook: {e}")))?;
        }
    }
    // An edition-specific value (narrator, ASIN, publisher, year, cover, chapters) only when the
    // edition is certain.
    let certain = f.certain;
    sqlx::query(
        "UPDATE audiobook_details
         SET author = CASE WHEN $2 OR COALESCE(author, '') = '' THEN COALESCE($3, author)
                           ELSE author END,
             narrator = CASE WHEN ($10 OR COALESCE(narrator, '') = '') AND $4
                             THEN COALESCE($5, CASE WHEN $10 THEN NULL ELSE narrator END)
                             ELSE narrator END,
             series_name = CASE WHEN $10 OR COALESCE(series_name, '') = '' THEN $6
                                ELSE series_name END,
             series_index = CASE WHEN $10 THEN $7
                                 WHEN COALESCE(series_name, '') = '' OR series_index IS NULL
                                 THEN COALESCE($7, series_index) ELSE series_index END,
             asin = CASE WHEN ($10 OR COALESCE(asin, '') = '') AND $4 THEN $8 ELSE asin END,
             publisher = CASE WHEN ($10 OR COALESCE(publisher, '') = '') AND $4 THEN $9
                              ELSE publisher END
         WHERE item_id = $1",
    )
    .bind(item_id)
    .bind(f.swapped || f.replace)
    .bind(&authors)
    .bind(certain)
    .bind(&narrators)
    .bind(series.as_ref().map(|s| s.name.clone()))
    .bind(series.as_ref().and_then(|s| s.index()))
    .bind(f.asin)
    .bind(f.book.and_then(|b| b.publisher_name.clone()))
    .bind(f.replace)
    .execute(pool)
    .await
    .map_err(|e| PrismError::Database(format!("fill audiobook details: {e}")))?;
    sqlx::query(
        "UPDATE media_items
         SET year = CASE WHEN $2 AND $6 THEN COALESCE($3, year)
                         WHEN $2 THEN COALESCE(year, $3) ELSE year END,
             overview = CASE WHEN $6 OR COALESCE(overview, '') = '' THEN COALESCE($4, overview)
                             ELSE overview END,
             external_ids = external_ids || $5
         WHERE id = $1",
    )
    .bind(item_id)
    .bind(certain)
    .bind(year)
    .bind(&summary)
    .bind(if certain {
        json!({ "audible": f.asin })
    } else {
        json!({})
    })
    .bind(f.replace)
    .execute(pool)
    .await
    .map_err(|e| PrismError::Database(format!("fill audiobook item: {e}")))?;

    if certain && (f.replace || !row.has_cover) {
        if let Some(url) = f.book.and_then(|b| b.image.clone()) {
            let fingerprint = format!("audnexus:cover:{}", f.asin);
            set_cover(state, item_id, &fingerprint, &url, f.replace).await;
        }
    }
    // A single file with no chapters of its own takes Audnexus's when the lengths agree.
    if certain && row.parts == 1 && row.chapters <= 1 {
        if let Some(duration) = row.duration_ms.filter(|d| *d > 0) {
            if let Some(ch) = build_audnexus_client(state).chapters(f.asin).await? {
                let runtime = ch.runtime_length_ms.unwrap_or(0);
                let close = (runtime - duration).abs() <= (duration / 100).max(60_000);
                if close && ch.chapters.len() > 1 {
                    let inputs: Vec<phase2_repo::ChapterInput> = ch
                        .chapters
                        .iter()
                        .enumerate()
                        .map(|(i, c)| phase2_repo::ChapterInput {
                            media_file_id: None,
                            chapter_index: i as i32,
                            title: c.title.clone(),
                            start_ms: c.start_offset_ms,
                            end_ms: (c.start_offset_ms + c.length_ms).min(duration),
                            file_offset_ms: 0,
                        })
                        .collect();
                    phase2_repo::replace_media_chapters(pool, item_id, &inputs).await?;
                    sqlx::query(
                        "UPDATE audiobook_details SET total_chapters = $2 WHERE item_id = $1",
                    )
                    .bind(item_id)
                    .bind(inputs.len() as i32)
                    .execute(pool)
                    .await
                    .map_err(|e| PrismError::Database(format!("count chapters: {e}")))?;
                }
            }
        }
    }

    emit_changed(state, item_id).await;
    Ok(())
}

/// Open Library for a book Audible doesn't know: its author, year and cover, under the same
/// rule (the same title, by a shared author or, without one, by the only author it has).
async fn open_library_fallback(
    state: &WorkerState,
    item_id: Uuid,
    row: &BookRow,
    author: Option<&str>,
) -> Result<()> {
    let ol = build_openlibrary_client(state);
    let works = ol.find_books(None, &row.title, author).await?;
    let as_products: Vec<AudibleProduct> = works
        .iter()
        .map(|w| AudibleProduct {
            asin: w.work_id.clone(),
            title: w.title.clone(),
            subtitle: None,
            authors: w.authors.clone(),
            narrators: Vec::new(),
            runtime_min: None,
            year: w.year,
        })
        .collect();
    let q = AudiobookQuery {
        title: row.title.clone(),
        author: author.map(str::to_string),
        duration_ms: None,
    };
    let Some(m) = judge_audiobooks(&q, &as_products) else {
        return Ok(());
    };
    let work = works
        .iter()
        .find(|w| w.work_id == m.product.asin)
        .cloned()
        .ok_or_else(|| PrismError::Internal("matched work vanished".into()))?;
    let pool = state.db.pool();
    sqlx::query(
        "UPDATE audiobook_details SET author = $2
         WHERE item_id = $1 AND COALESCE(author, '') = ''",
    )
    .bind(item_id)
    .bind(work.authors.first())
    .execute(pool)
    .await
    .map_err(|e| PrismError::Database(format!("fill audiobook author: {e}")))?;
    sqlx::query(
        "UPDATE media_items SET year = COALESCE(year, $2), external_ids = external_ids || $3
         WHERE id = $1",
    )
    .bind(item_id)
    .bind(work.year)
    .bind(json!({ "openlibrary": work.work_id }))
    .execute(pool)
    .await
    .map_err(|e| PrismError::Database(format!("fill audiobook from Open Library: {e}")))?;
    if !row.has_cover {
        if let Some(url) = &work.cover_url {
            set_cover(
                state,
                item_id,
                &format!("openlibrary:cover:{}", work.work_id),
                url,
                false,
            )
            .await;
        }
    }
    emit_changed(state, item_id).await;
    Ok(())
}

/// Tells open pages the item changed.
async fn emit_changed(state: &WorkerState, item_id: Uuid) {
    let row: Option<(Uuid, String)> =
        sqlx::query_as("SELECT library_id, title FROM media_items WHERE id = $1")
            .bind(item_id)
            .fetch_optional(state.db.pool())
            .await
            .ok()
            .flatten();
    if let Some((library_id, title)) = row {
        state.emit(prism_protocol::ServerEvent::ItemIdentified {
            item_id,
            library_id,
            title,
        });
    }
}

/// Gives the item this artwork when it has none. The image is downloaded once per `fingerprint`;
/// a failed download leaves the item as it is.
async fn set_cover(
    state: &WorkerState,
    item_id: Uuid,
    fingerprint: &str,
    url: &str,
    replace: bool,
) {
    let existing: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM content_artifacts WHERE content_fingerprint = $1 AND artifact_kind = $2",
    )
    .bind(fingerprint)
    .bind(ArtifactKind::Poster.as_str())
    .fetch_optional(state.db.pool())
    .await
    .ok()
    .flatten();
    let artifact = match existing {
        Some(id) => Ok(id),
        None => match prism_media::web::download_image(&prism_media::web::client(), url).await {
            Ok((bytes, mime)) => {
                cache_inline_artwork(state, fingerprint, ArtifactKind::Poster, &mime, &bytes).await
            }
            Err(e) => Err(e),
        },
    };
    match artifact {
        Ok(id) => {
            let _ = sqlx::query(
                "UPDATE media_items
                 SET poster_artifact_id = CASE WHEN $3 THEN $2 ELSE COALESCE(poster_artifact_id, $2) END
                 WHERE id = $1",
            )
            .bind(item_id)
            .bind(id)
            .bind(replace)
            .execute(state.db.pool())
            .await;
        }
        Err(e) => tracing::warn!(%item_id, error = %e, "artwork download failed"),
    }
}

/// A cached directory answer: `Some(answer)` (which may be JSON null for "nothing") when fresh.
async fn cached_lookup(state: &WorkerState, provider: &str, key: &str) -> Result<Option<Value>> {
    let row: Option<(Option<Value>,)> = sqlx::query_as(
        "SELECT result FROM provider_lookups
         WHERE provider = $1 AND lookup_key = $2
           AND fetched_at > NOW() - make_interval(days => $3)",
    )
    .bind(provider)
    .bind(key)
    .bind(LOOKUP_FRESH_DAYS)
    .fetch_optional(state.db.pool())
    .await
    .map_err(|e| PrismError::Database(format!("read provider lookup: {e}")))?;
    Ok(row.map(|(v,)| v.unwrap_or(Value::Null)))
}

async fn store_lookup(
    state: &WorkerState,
    provider: &str,
    key: &str,
    result: &Value,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO provider_lookups (provider, lookup_key, result, fetched_at)
         VALUES ($1, $2, $3, NOW())
         ON CONFLICT (provider, lookup_key) DO UPDATE SET result = EXCLUDED.result,
                                                          fetched_at = NOW()",
    )
    .bind(provider)
    .bind(key)
    .bind((!result.is_null()).then_some(result))
    .execute(state.db.pool())
    .await
    .map_err(|e| PrismError::Database(format!("store provider lookup: {e}")))?;
    Ok(())
}

fn podcast_json(p: &PodcastCandidate) -> Value {
    json!({
        "collection_id": p.collection_id, "name": p.name, "author": p.author,
        "artwork_url": p.artwork_url, "feed_url": p.feed_url, "genre": p.genre,
    })
}

/// Background job for one podcast episode: the show's name and artwork from iTunes.
pub(super) async fn match_podcast(state: &WorkerState, item_id: Uuid) -> Result<()> {
    let pool = state.db.pool();
    let row: Option<(Option<String>, bool)> = sqlx::query_as(
        "SELECT ped.show_name, mi.poster_artifact_id IS NOT NULL
         FROM media_items mi JOIN podcast_episode_details ped ON ped.item_id = mi.id
         WHERE mi.id = $1",
    )
    .bind(item_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| PrismError::Database(format!("load podcast episode: {e}")))?;
    let Some((Some(show), has_cover)) = row else {
        return Ok(());
    };
    let key = normalize_title(&show);
    if key.is_empty() {
        return Ok(());
    }
    let answer = match cached_lookup(state, "itunes_podcast", &key).await? {
        Some(v) => v,
        None => {
            let found = build_itunes_client(state).find_podcasts(&show).await?;
            let v = judge_podcast(&show, &found)
                .map(|p| podcast_json(&p))
                .unwrap_or(Value::Null);
            store_lookup(state, "itunes_podcast", &key, &v).await?;
            // The directory's own name answers the same way, so a renamed episode's next lookup
            // is a cache hit too.
            if let Some(name) = v.get("name").and_then(Value::as_str) {
                let other = normalize_title(name);
                if other != key {
                    store_lookup(state, "itunes_podcast", &other, &v).await?;
                }
            }
            v
        }
    };
    let (Some(name), Some(id)) = (
        answer.get("name").and_then(Value::as_str),
        answer.get("collection_id").and_then(Value::as_u64),
    ) else {
        return Ok(());
    };
    sqlx::query("UPDATE podcast_episode_details SET show_name = $2 WHERE item_id = $1")
        .bind(item_id)
        .bind(name)
        .execute(pool)
        .await
        .map_err(|e| PrismError::Database(format!("name podcast show: {e}")))?;
    sqlx::query(
        "UPDATE media_items SET external_ids = external_ids || $2, updated_at = NOW() WHERE id = $1",
    )
    .bind(item_id)
    .bind(json!({ "itunes_podcast": id.to_string() }))
    .execute(pool)
    .await
    .map_err(|e| PrismError::Database(format!("store podcast id: {e}")))?;
    if !has_cover {
        if let Some(url) = answer.get("artwork_url").and_then(Value::as_str) {
            set_cover(state, item_id, &format!("itunes:podcast:{id}"), url, false).await;
        }
    }
    emit_changed(state, item_id).await;
    Ok(())
}

/// Fix match with an Audible book picked by hand: its details replace the book's own (narrator,
/// series, cover and chapters too, since the reader chose this edition).
pub(crate) async fn apply_chosen_audiobook(
    state: &WorkerState,
    item_id: Uuid,
    asin: &str,
) -> Result<()> {
    let book: BookRow = sqlx::query_as(
        "SELECT mi.title, mi.duration_ms, mi.external_ids,
                mi.poster_artifact_id IS NOT NULL AS has_cover,
                ad.author, ad.asin,
                (SELECT COUNT(*) FROM media_chapters c WHERE c.item_id = mi.id) AS chapters,
                (SELECT COUNT(*) FROM media_files f WHERE f.item_id = mi.id) AS parts
         FROM media_items mi JOIN audiobook_details ad ON ad.item_id = mi.id
         WHERE mi.id = $1",
    )
    .bind(item_id)
    .fetch_optional(state.db.pool())
    .await
    .map_err(|e| PrismError::Database(format!("load audiobook: {e}")))?
    .ok_or_else(|| PrismError::NotFound("audiobook not found".into()))?;
    let nexus = build_audnexus_client(state)
        .book(asin)
        .await?
        .ok_or_else(|| PrismError::NotFound(format!("Audible has no book {asin}")))?;
    apply_audiobook(
        state,
        item_id,
        &book,
        Found {
            asin,
            certain: true,
            swapped: false,
            replace: true,
            product: None,
            book: Some(&nexus),
        },
    )
    .await
}

/// Fix match with a podcast picked by hand: the show's episodes in this library (those filed under
/// `old_show`, or just this one) take its name, and with an iTunes `collection_id` its id and
/// artwork.
pub(crate) async fn apply_chosen_podcast(
    state: &WorkerState,
    item_id: Uuid,
    collection_id: Option<&str>,
    name: &str,
    old_show: Option<&str>,
) -> Result<()> {
    let pool = state.db.pool();
    let library_id: Uuid = sqlx::query_scalar("SELECT library_id FROM media_items WHERE id = $1")
        .bind(item_id)
        .fetch_one(pool)
        .await
        .map_err(|e| PrismError::Database(format!("podcast library: {e}")))?;
    let episodes: Vec<Uuid> = sqlx::query_scalar(
        "SELECT mi.id FROM media_items mi JOIN podcast_episode_details ped ON ped.item_id = mi.id
         WHERE mi.id = $1
            OR (mi.library_id = $2 AND $3::text IS NOT NULL AND LOWER(ped.show_name) = LOWER($3))",
    )
    .bind(item_id)
    .bind(library_id)
    .bind(old_show)
    .fetch_all(pool)
    .await
    .map_err(|e| PrismError::Database(format!("podcast episodes: {e}")))?;
    sqlx::query("UPDATE podcast_episode_details SET show_name = $2 WHERE item_id = ANY($1)")
        .bind(&episodes)
        .bind(name)
        .execute(pool)
        .await
        .map_err(|e| PrismError::Database(format!("rename podcast show: {e}")))?;
    sqlx::query(
        "UPDATE media_items
         SET external_ids = CASE WHEN $2::text IS NULL THEN external_ids - 'itunes_podcast'
                                 ELSE external_ids || jsonb_build_object('itunes_podcast', $2::text) END,
             metadata_locked = TRUE, identification_state = 'manual', updated_at = NOW()
         WHERE id = ANY($1)",
    )
    .bind(&episodes)
    .bind(collection_id)
    .execute(pool)
    .await
    .map_err(|e| PrismError::Database(format!("store podcast id: {e}")))?;
    if let Some(id) = collection_id {
        if let Some(url) = build_itunes_client(state).artwork(id).await? {
            let fingerprint = format!("itunes:podcast:{id}");
            for episode in &episodes {
                set_cover(state, *episode, &fingerprint, &url, true).await;
            }
        }
    }
    for episode in episodes {
        emit_changed(state, episode).await;
    }
    Ok(())
}
