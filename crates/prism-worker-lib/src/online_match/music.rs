//! Online matching for music. Deezer, then iTunes, then MusicBrainz are asked in turn; the first
//! confident match ([`judge_recordings`]: same title, a shared artist, matching length) wins.
//!
//! * A track whose tags don't name it takes the catalog's title, artist and album, moves onto
//!   that album (created on first sight) and gets its cover. Its old album goes once empty.
//! * A track whose tags name it keeps its names; it only gains a missing album, year and cover.
//! * Without a confident match, related entries become suggestions and the track goes to
//!   Pending; a track with a known artist and no artwork at least shows that artist's picture.
//!
//! A catalog that cannot be reached is skipped for a few minutes rather than asked again for
//! every track.

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use prism_core::{ArtifactKind, ItemKind, PrismError, Result};
use prism_db::repos::fingerprints as fp_repo;
use prism_media::metadata_match::{
    judge_recordings, primary_name, search_title, MatchVerdict, RecordingCandidate, TrackQuery,
    MAX_SUGGESTIONS,
};
use prism_protocol::IdentifyItemRequest;
use serde_json::json;
use uuid::Uuid;

use super::ItemForMatch;
use crate::fingerprinting::{flag_for_identification, UNKNOWN_ARTIST};
use crate::ingest::audio::{ensure_music_album, remove_album_if_empty};
use crate::ingest::cache_inline_artwork;
use crate::routes::identify::{build_deezer_client, build_itunes_client, build_musicbrainz_client};
use crate::state::WorkerState;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Catalog {
    Deezer,
    ITunes,
    MusicBrainz,
}

const CATALOGS: [Catalog; 3] = [Catalog::Deezer, Catalog::ITunes, Catalog::MusicBrainz];

/// How long an unreachable catalog is skipped.
const DOWN_FOR: Duration = Duration::from_secs(300);

fn down_until() -> &'static Mutex<HashMap<Catalog, Instant>> {
    static DOWN: OnceLock<Mutex<HashMap<Catalog, Instant>>> = OnceLock::new();
    DOWN.get_or_init(|| Mutex::new(HashMap::new()))
}

fn is_down(c: Catalog) -> bool {
    down_until()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&c)
        .is_some_and(|until| Instant::now() < *until)
}

/// Marks a catalog down when the request never got an answer (refused, unresolvable, timed out).
fn note_failure(c: Catalog, err: &PrismError) {
    let msg = err.to_string();
    if msg.contains("request failed") || msg.contains("error sending request") {
        down_until()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(c, Instant::now() + DOWN_FOR);
    }
}

async fn search(
    state: &WorkerState,
    c: Catalog,
    title: &str,
    artist: Option<&str>,
) -> Result<Vec<RecordingCandidate>> {
    match c {
        Catalog::Deezer => build_deezer_client(state).find_tracks(title, artist).await,
        Catalog::ITunes => build_itunes_client(state).find_songs(title, artist).await,
        Catalog::MusicBrainz => {
            build_musicbrainz_client(state)
                .find_recordings(title, artist)
                .await
        }
    }
}

pub(super) async fn match_track(
    state: &WorkerState,
    item_id: Uuid,
    item: &ItemForMatch,
    tagged: bool,
) -> Result<()> {
    let artist = item
        .artist_name
        .clone()
        .filter(|a| !a.trim().is_empty() && a != UNKNOWN_ARTIST);
    let query = TrackQuery {
        title: item.title.clone(),
        artist,
        duration_ms: item.duration_ms,
    };
    let title = search_title(&query.title);
    let search_artist = query.artist.as_deref().and_then(primary_name);

    let mut suggestions: Vec<(RecordingCandidate, f32)> = Vec::new();
    let mut last_error = None;
    let mut answered = false;
    for catalog in CATALOGS {
        if is_down(catalog) {
            continue;
        }
        let found = match search(state, catalog, &title, search_artist.as_deref()).await {
            Ok(found) => found,
            Err(e) => {
                tracing::debug!(%item_id, ?catalog, error = %e, "music catalog lookup failed");
                note_failure(catalog, &e);
                last_error = Some(e);
                continue;
            }
        };
        answered = true;
        match judge_recordings(&query, &found) {
            MatchVerdict::Confident(mut c) => {
                if catalog == Catalog::Deezer {
                    // Year and album artist live on Deezer's album record.
                    if let Err(e) = build_deezer_client(state).complete(&mut c).await {
                        tracing::debug!(%item_id, error = %e, "Deezer album details failed");
                    }
                }
                apply_match(state, item_id, &c, tagged, false).await?;
                // The album artist's photo, for the Artists shelf.
                if let Some(album_artist) = album_artist_of(state, item_id).await? {
                    artist_photo(state, &album_artist).await?;
                }
                // Some releases have no cover in the catalog; the artist's picture fills in.
                if let Some(artist) = c.artists.first().or(search_artist.as_ref()) {
                    artist_picture_fallback(state, item_id, artist).await?;
                }
                return Ok(());
            }
            MatchVerdict::Suggestions(list) => suggestions.extend(list),
            MatchVerdict::NoMatch => {}
        }
    }
    if !answered {
        if let Some(e) = last_error {
            return Err(e);
        }
    }

    if !tagged {
        if let Some(artist) = &search_artist {
            artist_picture_fallback(state, item_id, artist).await?;
        }
    }
    let Some(so_id) = item.source_object_id else {
        return Ok(());
    };
    if suggestions.is_empty() {
        // A fingerprint may already have suggested something; weigh it on its own.
        return crate::fingerprinting::reconcile(state, so_id).await;
    }
    suggestions.sort_by(|a, b| b.1.total_cmp(&a.1));
    suggestions.truncate(MAX_SUGGESTIONS);
    for (c, score) in &suggestions {
        suggest_recording(state, so_id, c, *score).await?;
    }
    flag_for_identification(state, so_id, &[item_id]).await?;
    crate::fingerprinting::reconcile(state, so_id).await
}

#[derive(sqlx::FromRow)]
struct TrackRow {
    library_id: Uuid,
    parent_id: Option<Uuid>,
    poster_artifact_id: Option<Uuid>,
    album_name: Option<String>,
    album_artist: Option<String>,
}

/// Downloads a catalog cover into the artwork store.
async fn fetch_cover(state: &WorkerState, c: &RecordingCandidate) -> Option<Uuid> {
    let url = c.cover_url.as_deref()?;
    let key = match &c.release_id {
        Some(release) => format!("cover:{}:{release}", c.provider),
        None => format!("cover:{}:{}", c.provider, c.recording_id),
    };
    match prism_media::web::download_image(&prism_media::web::client(), url).await {
        Ok((bytes, mime)) => cache_inline_artwork(state, &key, ArtifactKind::Poster, &mime, &bytes)
            .await
            .map_err(|e| tracing::warn!(error = %e, "store catalog cover failed"))
            .ok(),
        Err(e) => {
            tracing::debug!(%url, error = %e, "catalog cover download failed");
            None
        }
    }
}

/// The catalog entry a person picked in Pending, rebuilt from the stored suggestion.
pub(crate) fn candidate_from_suggestion(
    req: &IdentifyItemRequest,
    payload: &serde_json::Value,
) -> RecordingCandidate {
    let text = |k: &str| payload.get(k).and_then(|v| v.as_str()).map(str::to_string);
    let artist = text("artist").unwrap_or_default();
    RecordingCandidate {
        provider: req.provider.clone(),
        recording_id: req.external_id.clone(),
        title: req.title.clone().unwrap_or_default(),
        artists: vec![artist.clone()],
        artist_credit: artist,
        release_id: text("release_id"),
        release_title: text("album"),
        cover_url: text("cover_url"),
        year: req.year,
        score: 100,
        genres: payload
            .get("genres")
            .and_then(|g| serde_json::from_value(g.clone()).ok())
            .unwrap_or_default(),
        ..Default::default()
    }
}

/// Applies a catalog entry someone picked: like an automatic match, but on a track that is now
/// identified by hand.
pub(crate) async fn apply_chosen(
    state: &WorkerState,
    item_id: Uuid,
    c: &RecordingCandidate,
) -> Result<()> {
    apply_match(state, item_id, c, false, true).await
}

/// Applies a catalog entry the AcoustID fingerprint confirmed ([`crate::fingerprinting::reconcile`]):
/// an automatic match that may rename the track, since the sound itself backs it.
pub(crate) async fn apply_agreed(
    state: &WorkerState,
    item_id: Uuid,
    c: &RecordingCandidate,
) -> Result<()> {
    apply_match(state, item_id, c, false, false).await
}

async fn apply_match(
    state: &WorkerState,
    item_id: Uuid,
    c: &RecordingCandidate,
    tagged: bool,
    chosen: bool,
) -> Result<()> {
    let pool = state.db.pool();
    let Some(track): Option<TrackRow> = sqlx::query_as(
        "SELECT i.library_id, i.parent_id, i.poster_artifact_id, mt.album_name, mt.album_artist
         FROM media_items i LEFT JOIN music_track_details mt ON mt.item_id = i.id
         WHERE i.id = $1 AND (
               $2 OR (i.metadata_locked = FALSE
                      AND i.identification_state IN ('matched', 'uncategorized')))",
    )
    .bind(item_id)
    .bind(chosen)
    .fetch_optional(pool)
    .await
    .map_err(|e| PrismError::Database(format!("load track for catalog match: {e}")))?
    else {
        return Ok(());
    };

    let mut ids = json!({ c.provider.as_str(): c.recording_id });
    if let Some(release) = &c.release_id {
        ids[format!("{}_release", c.provider)] = json!(release);
    }
    let cover = fetch_cover(state, c).await;

    // A tagged track keeps its title, artist and album; it only gains what it lacks.
    let keep_album = tagged && track.album_name.as_deref().is_some_and(|a| !a.is_empty());
    let (title, artist) = if tagged {
        (None, None)
    } else {
        (
            Some(c.title.as_str()).filter(|t| !t.is_empty()),
            Some(c.artist_credit.as_str()).filter(|a| !a.is_empty()),
        )
    };
    if c.release_title.is_none() && chosen {
        // Nothing says which album; the track stays where it is.
        return finish(
            state,
            item_id,
            c,
            title,
            artist,
            cover.or(track.poster_artifact_id),
            &ids,
        )
        .await;
    }
    let album = (!keep_album).then(|| {
        let name = c.release_title.clone().unwrap_or_else(|| c.title.clone());
        let album_artist = c
            .album_artist
            .clone()
            .or_else(|| track.album_artist.clone().filter(|_| tagged))
            // An album is credited to its main artists, without the featured ones.
            .unwrap_or_else(|| search_title(&c.artist_credit));
        (name, album_artist)
    });

    if let Some((album_name, album_artist)) = &album {
        let album_id = ensure_music_album(
            state,
            track.library_id,
            album_name,
            album_artist,
            c.year,
            // Without a release cover a new album starts with the art the track carries.
            cover.or(track.poster_artifact_id),
            item_id,
        )
        .await?;
        if let Some(cover) = cover {
            // The release's own cover beats whatever a web rip carried (often a video frame).
            sqlx::query(
                "UPDATE media_items SET poster_artifact_id = $2, year = COALESCE(year, $3)
                 WHERE id = $1 AND metadata_locked = FALSE",
            )
            .bind(album_id)
            .bind(cover)
            .bind(c.year)
            .execute(pool)
            .await
            .map_err(|e| PrismError::Database(format!("set album cover: {e}")))?;
        }
        sqlx::query(
            "UPDATE music_track_details SET album_name = $2, album_artist = $3,
                    track_number = COALESCE(track_number, $4)
             WHERE item_id = $1",
        )
        .bind(item_id)
        .bind(album_name)
        .bind(album_artist)
        .bind(c.track_number)
        .execute(pool)
        .await
        .map_err(|e| PrismError::Database(format!("set track album: {e}")))?;
        if let Some(old) = track.parent_id.filter(|old| *old != album_id) {
            remove_album_if_empty(state, old).await?;
        }
    } else if let (Some(cover), Some(album_id)) = (cover, track.parent_id) {
        sqlx::query(
            "UPDATE media_items SET poster_artifact_id = COALESCE(poster_artifact_id, $2)
             WHERE id = $1",
        )
        .bind(album_id)
        .bind(cover)
        .execute(pool)
        .await
        .map_err(|e| PrismError::Database(format!("fill album cover: {e}")))?;
    }

    let poster = if tagged {
        track.poster_artifact_id.or(cover)
    } else {
        cover.or(track.poster_artifact_id)
    };
    finish(state, item_id, c, title, artist, poster, &ids).await?;
    // An album still without a cover takes its tracks' art.
    let album: Option<Uuid> = sqlx::query_scalar("SELECT parent_id FROM media_items WHERE id = $1")
        .bind(item_id)
        .fetch_optional(pool)
        .await
        .map_err(|e| PrismError::Database(format!("matched track album: {e}")))?
        .flatten();
    if let Some(album) = album {
        crate::ingest::audio::fill_album_covers(state, Some(album)).await?;
    }
    Ok(())
}

/// Writes the track's own fields: artist, title, year, artwork and catalog ids.
async fn finish(
    state: &WorkerState,
    item_id: Uuid,
    c: &RecordingCandidate,
    title: Option<&str>,
    artist: Option<&str>,
    poster: Option<Uuid>,
    ids: &serde_json::Value,
) -> Result<()> {
    let pool = state.db.pool();
    if let Some(artist) = artist {
        sqlx::query("UPDATE music_track_details SET artist_name = $2 WHERE item_id = $1")
            .bind(item_id)
            .bind(artist)
            .execute(pool)
            .await
            .map_err(|e| PrismError::Database(format!("set track artist: {e}")))?;
    }
    // A track flagged for review (untagged, waiting on AcoustID) is identified now.
    sqlx::query(
        "UPDATE media_items SET title = COALESCE($2, title), sort_title = COALESCE(LOWER($2), sort_title),
                year = COALESCE(year, $3), poster_artifact_id = $4,
                external_ids = external_ids || $5,
                identification_state = CASE WHEN identification_state = 'uncategorized'
                                            THEN 'matched' ELSE identification_state END,
                updated_at = NOW()
         WHERE id = $1",
    )
    .bind(item_id)
    .bind(title)
    .bind(c.year)
    .bind(poster)
    .bind(ids)
    .execute(pool)
    .await
    .map_err(|e| PrismError::Database(format!("apply catalog match: {e}")))?;
    sqlx::query(
        "UPDATE source_objects so SET processing_state = 'ready', updated_at = NOW()
         WHERE so.processing_state = 'uncategorized'
           AND so.id IN (SELECT source_object_id FROM media_files WHERE item_id = $1)
           AND NOT EXISTS (SELECT 1 FROM media_files mf JOIN media_items i ON i.id = mf.item_id
                           WHERE mf.source_object_id = so.id
                             AND i.identification_state IN ('pending', 'uncategorized'))",
    )
    .bind(item_id)
    .execute(pool)
    .await
    .map_err(|e| PrismError::Database(format!("mark matched file ready: {e}")))?;
    // The catalog's genres file the track and its album under Listen > Genres.
    if !c.genres.is_empty() {
        crate::identifier::attach_genres(state, item_id, &c.genres).await?;
        let album: Option<Uuid> =
            sqlx::query_scalar("SELECT parent_id FROM media_items WHERE id = $1")
                .bind(item_id)
                .fetch_optional(pool)
                .await
                .map_err(|e| PrismError::Database(format!("track album: {e}")))?
                .flatten();
        if let Some(album) = album {
            crate::identifier::attach_genres(state, album, &c.genres).await?;
        }
    }
    tracing::info!(%item_id, provider = %c.provider, title = %c.title, artist = %c.artist_credit,
        album = ?c.release_title, "track matched online");
    Ok(())
}

/// The album artist a track is filed under.
async fn album_artist_of(state: &WorkerState, item_id: Uuid) -> Result<Option<String>> {
    sqlx::query_scalar(
        "SELECT d.artist_name FROM media_items t JOIN music_album_details d ON d.item_id = t.parent_id
         WHERE t.id = $1",
    )
    .bind(item_id)
    .fetch_optional(state.db.pool())
    .await
    .map_err(|e| PrismError::Database(format!("track album artist: {e}")))
}

/// A track nothing matched, by an artist the catalog knows: the artist's picture stands in for
/// the missing cover on the track and its single.
async fn artist_picture_fallback(state: &WorkerState, item_id: Uuid, artist: &str) -> Result<()> {
    let pool = state.db.pool();
    let row: Option<(Option<Uuid>, Option<Uuid>)> = sqlx::query_as(
        "SELECT i.poster_artifact_id, i.parent_id FROM media_items i WHERE i.id = $1",
    )
    .bind(item_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| PrismError::Database(format!("load track artwork: {e}")))?;
    let Some((None, parent)) = row else {
        return Ok(());
    };
    let Some(picture) = artist_photo(state, artist).await? else {
        return Ok(());
    };
    sqlx::query(
        "UPDATE media_items SET poster_artifact_id = COALESCE(poster_artifact_id, $2)
         WHERE id = $1 OR id = $3",
    )
    .bind(item_id)
    .bind(picture)
    .bind(parent)
    .execute(pool)
    .await
    .map_err(|e| PrismError::Database(format!("set artist picture: {e}")))?;
    Ok(())
}

/// The artist's photo from Deezer, cached once per artist under the key the Artists shelf reads
/// (`artist:` + md5 of the lowercased name). `None` when Deezer has no artist by that name.
pub(crate) async fn artist_photo(state: &WorkerState, artist: &str) -> Result<Option<Uuid>> {
    let pool = state.db.pool();
    let key: String = sqlx::query_scalar("SELECT 'artist:' || md5(lower(btrim($1)))")
        .bind(artist)
        .fetch_one(pool)
        .await
        .map_err(|e| PrismError::Database(format!("artist photo key: {e}")))?;
    let cached: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM content_artifacts WHERE content_fingerprint = $1 AND artifact_kind = $2",
    )
    .bind(&key)
    .bind(ArtifactKind::Poster.as_str())
    .fetch_optional(pool)
    .await
    .map_err(|e| PrismError::Database(format!("look up artist photo: {e}")))?;
    if cached.is_some() || is_down(Catalog::Deezer) || !first_try(&key) {
        return Ok(cached);
    }
    let url = match build_deezer_client(state).artist_picture(artist).await {
        Ok(Some(url)) => url,
        Ok(None) => return Ok(None),
        Err(e) => {
            note_failure(Catalog::Deezer, &e);
            return Ok(None);
        }
    };
    let Ok((bytes, mime)) =
        prism_media::web::download_image(&prism_media::web::client(), &url).await
    else {
        return Ok(None);
    };
    Ok(Some(
        cache_inline_artwork(state, &key, ArtifactKind::Poster, &mime, &bytes).await?,
    ))
}

/// True the first time this process asks Deezer for an artist's photo, so an artist Deezer does
/// not know is not asked about again for every one of their tracks.
fn first_try(key: &str) -> bool {
    static ASKED: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    let mut asked = ASKED
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if asked.len() > 10_000 {
        asked.clear();
    }
    asked.insert(key.to_string())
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
        provider: c.provider.clone(),
        external_id: c.recording_id.clone(),
        item_kind: ItemKind::Track,
        title: Some(c.title.clone()),
        year: c.year,
        season_number: None,
        episode_number: None,
        person: None,
    };
    let source = match c.provider.as_str() {
        "musicbrainz" => "MusicBrainz",
        "deezer" => "Deezer",
        "itunes" => "iTunes",
        other => other,
    };
    fp_repo::upsert_suggestion(
        state.db.pool(),
        source_object_id,
        &c.provider,
        &c.recording_id,
        ItemKind::Track.as_str(),
        &c.title,
        c.year,
        score,
        &json!({
            "evidence": format!("{source}, {}% alike", (score * 100.0).round()),
            "base_score": score,
            "length_ms": c.length_ms,
            "detail": detail,
            "artist": (!c.artist_credit.is_empty()).then_some(&c.artist_credit),
            "album": c.release_title,
            "release_id": c.release_id,
            "cover_url": c.cover_url,
            "genres": c.genres,
            "identify": identify,
        }),
    )
    .await?;
    Ok(())
}
