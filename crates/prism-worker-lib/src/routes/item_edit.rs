//! The metadata editor: `PATCH /api/v1/items/{id}/metadata` changes an item's details and
//! artwork and locks it; `GET /api/v1/items/{id}/artwork` lists what the catalogs offer for it,
//! and `POST /api/v1/items/{id}/artwork` stores the one picked.

use axum::extract::{Path, State};
use axum::Json;
use prism_core::{ArtifactKind, PrismError, Result};
use prism_db::repos::{catalog as catalog_repo, users as users_repo};
use prism_protocol::{
    ArtworkCandidateDto, ArtworkSlot, FetchArtworkRequest, ImageUploadResponse, MediaItemDetailDto,
    ServerEvent, UpdateItemMetadataRequest,
};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::auth::AuthUser;
use crate::error::AppResult;
use crate::identifier::{build_tmdb_client, cache_remote_artwork};
use crate::routes::identify::{
    build_audnexus_client, build_deezer_client, build_itunes_client, build_musicbrainz_client,
    build_openlibrary_client, build_tvmaze_client,
};
use crate::state::WorkerState;

/// `provider_lookups.provider` for the artwork last offered for an item.
const OFFERED: &str = "artwork_offered";

/// The item, if the caller may change it.
async fn writable_item(
    state: &WorkerState,
    auth: &AuthUser,
    item_id: Uuid,
) -> Result<catalog_repo::MediaItemRow> {
    let item = catalog_repo::get_media_item(state.db.pool(), item_id)
        .await?
        .ok_or_else(|| PrismError::NotFound("item not found".into()))?;
    if !users_repo::check_library_access(state.db.pool(), &auth.user, item.library_id, true).await?
    {
        return Err(PrismError::Forbidden(
            "write permission required to edit items".into(),
        ));
    }
    Ok(item)
}

/// Which kinds a field belongs to.
fn check_fields(kind: &str, req: &UpdateItemMetadataRequest) -> Result<()> {
    let fields: [(&str, bool, &[&str]); 11] = [
        (
            "original_title",
            req.original_title.is_some(),
            &["movie", "series"],
        ),
        ("author", req.author.is_some(), &["audiobook", "ebook"]),
        ("narrator", req.narrator.is_some(), &["audiobook"]),
        (
            "series_name",
            req.series_name.is_some(),
            &["audiobook", "ebook"],
        ),
        (
            "series_index",
            req.series_index.is_some(),
            &["audiobook", "ebook"],
        ),
        ("artist", req.artist.is_some(), &["track", "album"]),
        ("track_number", req.track_number.is_some(), &["track"]),
        ("disc_number", req.disc_number.is_some(), &["track"]),
        ("show_name", req.show_name.is_some(), &["podcast_episode"]),
        (
            "season_number",
            req.season_number.is_some(),
            &["podcast_episode"],
        ),
        (
            "episode_number",
            req.episode_number.is_some(),
            &["podcast_episode"],
        ),
    ];
    for (name, present, kinds) in fields {
        if present && !kinds.contains(&kind) {
            return Err(PrismError::BadRequest(format!(
                "{name} isn't a field of {}",
                kind_label(kind)
            )));
        }
    }
    Ok(())
}

fn kind_label(kind: &str) -> &'static str {
    match kind {
        "movie" => "films",
        "series" => "shows",
        "season" => "seasons",
        "episode" => "episodes",
        "extra" => "extras",
        "audiobook" => "audiobooks",
        "ebook" => "books",
        "track" => "songs",
        "album" => "albums",
        "podcast_episode" => "podcast episodes",
        _ => "this kind of item",
    }
}

/// `Some(None)` for a blank string, so an emptied field clears.
fn text(v: &Option<Option<String>>) -> (bool, Option<String>) {
    match v {
        None => (false, None),
        Some(v) => (
            true,
            v.as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string),
        ),
    }
}

fn value<T: Copy>(v: &Option<Option<T>>) -> (bool, Option<T>) {
    match v {
        None => (false, None),
        Some(v) => (true, *v),
    }
}

/// A picture to set must be stored already.
async fn check_artifact(state: &WorkerState, id: Option<Option<Uuid>>) -> Result<()> {
    if let Some(Some(id)) = id {
        catalog_repo::get_content_artifact(state.db.pool(), id)
            .await?
            .ok_or_else(|| PrismError::BadRequest(format!("picture {id} not found")))?;
    }
    Ok(())
}

fn db(what: &'static str) -> impl Fn(sqlx::Error) -> PrismError {
    move |e| PrismError::Database(format!("{what}: {e}"))
}

pub async fn update_metadata(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path(item_id): Path<Uuid>,
    Json(req): Json<UpdateItemMetadataRequest>,
) -> AppResult<Json<MediaItemDetailDto>> {
    let item = writable_item(&state, &auth, item_id).await?;
    check_fields(&item.item_kind, &req)?;
    let title = match &req.title {
        Some(t) if t.trim().is_empty() => {
            return Err(PrismError::BadRequest("the title can't be empty".into()).into())
        }
        Some(t) => Some(t.trim().to_string()),
        None => None,
    };
    if let Some(Some(y)) = req.year {
        if !(1800..=2200).contains(&y) {
            return Err(PrismError::BadRequest(format!("{y} isn't a year")).into());
        }
    }
    check_artifact(&state, req.poster_artifact_id).await?;
    check_artifact(&state, req.backdrop_artifact_id).await?;

    let edits_something = title.is_some()
        || req.year.is_some()
        || req.overview.is_some()
        || req.original_title.is_some()
        || req.author.is_some()
        || req.narrator.is_some()
        || req.series_name.is_some()
        || req.series_index.is_some()
        || req.artist.is_some()
        || req.track_number.is_some()
        || req.disc_number.is_some()
        || req.show_name.is_some()
        || req.season_number.is_some()
        || req.episode_number.is_some()
        || req.poster_artifact_id.is_some()
        || req.backdrop_artifact_id.is_some();
    // An edit locks the item unless the request says otherwise; a bare `locked` just sets it.
    let locked = req.locked.or(edits_something.then_some(true));

    let pool = state.db.pool();
    let mut tx = pool.begin().await.map_err(db("begin edit"))?;
    let (set_year, year) = value(&req.year);
    let (set_overview, overview) = text(&req.overview);
    let (set_original, original) = text(&req.original_title);
    let (set_poster, poster) = value(&req.poster_artifact_id);
    let (set_backdrop, backdrop) = value(&req.backdrop_artifact_id);
    sqlx::query(
        "UPDATE media_items
         SET title = COALESCE($2, title),
             sort_title = COALESCE(LOWER($2), sort_title),
             year = CASE WHEN $3 THEN $4 ELSE year END,
             overview = CASE WHEN $5 THEN $6 ELSE overview END,
             original_title = CASE WHEN $7 THEN $8 ELSE original_title END,
             poster_artifact_id = CASE WHEN $9 THEN $10 ELSE poster_artifact_id END,
             backdrop_artifact_id = CASE WHEN $11 THEN $12 ELSE backdrop_artifact_id END,
             metadata_locked = COALESCE($13, metadata_locked),
             updated_at = NOW()
         WHERE id = $1",
    )
    .bind(item_id)
    .bind(&title)
    .bind(set_year)
    .bind(year)
    .bind(set_overview)
    .bind(&overview)
    .bind(set_original)
    .bind(&original)
    .bind(set_poster)
    .bind(poster)
    .bind(set_backdrop)
    .bind(backdrop)
    .bind(locked)
    .execute(&mut *tx)
    .await
    .map_err(db("edit item"))?;

    match item.item_kind.as_str() {
        "audiobook" | "ebook" => {
            let table = if item.item_kind == "audiobook" {
                "audiobook_details"
            } else {
                "ebook_details"
            };
            let (set_author, author) = text(&req.author);
            let (set_series, series) = text(&req.series_name);
            let (set_index, index) = value(&req.series_index);
            sqlx::query(&format!(
                "UPDATE {table}
                 SET author = CASE WHEN $2 THEN $3 ELSE author END,
                     series_name = CASE WHEN $4 THEN $5 ELSE series_name END,
                     series_index = CASE WHEN $6 THEN $7 ELSE series_index END
                 WHERE item_id = $1"
            ))
            .bind(item_id)
            .bind(set_author)
            .bind(&author)
            .bind(set_series)
            .bind(&series)
            .bind(set_index)
            .bind(index)
            .execute(&mut *tx)
            .await
            .map_err(db("edit book details"))?;
            if item.item_kind == "audiobook" {
                let (set_narrator, narrator) = text(&req.narrator);
                sqlx::query(
                    "UPDATE audiobook_details
                     SET narrator = CASE WHEN $2 THEN $3 ELSE narrator END
                     WHERE item_id = $1",
                )
                .bind(item_id)
                .bind(set_narrator)
                .bind(&narrator)
                .execute(&mut *tx)
                .await
                .map_err(db("edit narrator"))?;
            }
        }
        "track" => {
            let (set_artist, artist) = text(&req.artist);
            let (set_track, track) = value(&req.track_number);
            let (set_disc, disc) = value(&req.disc_number);
            sqlx::query(
                "UPDATE music_track_details
                 SET artist_name = CASE WHEN $2 THEN $3 ELSE artist_name END,
                     track_number = CASE WHEN $4 THEN $5 ELSE track_number END,
                     disc_number = CASE WHEN $6 THEN $7 ELSE disc_number END
                 WHERE item_id = $1",
            )
            .bind(item_id)
            .bind(set_artist)
            .bind(&artist)
            .bind(set_track)
            .bind(track)
            .bind(set_disc)
            .bind(disc)
            .execute(&mut *tx)
            .await
            .map_err(db("edit song details"))?;
        }
        "album" => {
            if let (true, artist) = text(&req.artist) {
                // An album always has an artist; clearing it files it under "Unknown Artist".
                let artist = artist.unwrap_or_else(|| "Unknown Artist".into());
                sqlx::query("UPDATE music_album_details SET artist_name = $2 WHERE item_id = $1")
                    .bind(item_id)
                    .bind(&artist)
                    .execute(&mut *tx)
                    .await
                    .map_err(db("edit album artist"))?;
                // Its songs are listed under the album's artist.
                sqlx::query(
                    "UPDATE music_track_details SET album_artist = $2
                     WHERE item_id IN (SELECT id FROM media_items WHERE parent_id = $1)",
                )
                .bind(item_id)
                .bind(&artist)
                .execute(&mut *tx)
                .await
                .map_err(db("edit album songs' artist"))?;
            }
            if let Some(t) = &title {
                sqlx::query(
                    "UPDATE music_track_details SET album_name = $2
                     WHERE item_id IN (SELECT id FROM media_items WHERE parent_id = $1)",
                )
                .bind(item_id)
                .bind(t)
                .execute(&mut *tx)
                .await
                .map_err(db("edit album songs' album"))?;
            }
        }
        "podcast_episode" => {
            let (set_show, show) = text(&req.show_name);
            let (set_season, season) = value(&req.season_number);
            let (set_episode, episode) = value(&req.episode_number);
            sqlx::query(
                "UPDATE podcast_episode_details
                 SET show_name = CASE WHEN $2 THEN $3 ELSE show_name END,
                     season_number = CASE WHEN $4 THEN $5 ELSE season_number END,
                     episode_number = CASE WHEN $6 THEN $7 ELSE episode_number END
                 WHERE item_id = $1",
            )
            .bind(item_id)
            .bind(set_show)
            .bind(&show)
            .bind(set_season)
            .bind(season)
            .bind(set_episode)
            .bind(episode)
            .execute(&mut *tx)
            .await
            .map_err(db("edit episode details"))?;
        }
        _ => {}
    }
    tx.commit().await.map_err(db("commit edit"))?;

    let title = title.unwrap_or(item.title);
    tracing::info!(%item_id, locked = ?locked, "metadata edited");
    state.emit(ServerEvent::ItemIdentified {
        item_id,
        library_id: item.library_id,
        title,
    });
    crate::routes::catalog::get_item_detail(State(state), auth, Path(item_id)).await
}

/// Catalog ids on the item, and for an album on its songs, as `(key, id)`.
async fn catalog_ids(
    state: &WorkerState,
    item: &catalog_repo::MediaItemRow,
) -> Result<Vec<(String, String)>> {
    let rows: Vec<Value> = sqlx::query_scalar(
        "SELECT external_ids FROM media_items WHERE id = $1
         UNION ALL
         SELECT external_ids FROM media_items WHERE parent_id = $1 AND $2 = 'album'",
    )
    .bind(item.id)
    .bind(&item.item_kind)
    .fetch_all(state.db.pool())
    .await
    .map_err(db("item catalog ids"))?;
    let mut out: Vec<(String, String)> = Vec::new();
    for ids in rows {
        let Some(map) = ids.as_object() else { continue };
        for (k, v) in map {
            let id = match v {
                Value::String(s) => s.clone(),
                Value::Number(n) => n.to_string(),
                _ => continue,
            };
            if !id.is_empty() && !out.iter().any(|(ok, ov)| ok == k && *ov == id) {
                out.push((k.clone(), id));
            }
        }
    }
    let asin: Option<String> =
        sqlx::query_scalar("SELECT NULLIF(asin, '') FROM audiobook_details WHERE item_id = $1")
            .bind(item.id)
            .fetch_optional(state.db.pool())
            .await
            .map_err(db("audiobook asin"))?
            .flatten();
    if let Some(asin) = asin {
        if !out.iter().any(|(k, v)| k == "audible" && *v == asin) {
            out.push(("audible".into(), asin));
        }
    }
    let mbid: Option<String> = sqlx::query_scalar(
        "SELECT NULLIF(musicbrainz_release_id, '') FROM music_album_details WHERE item_id = $1",
    )
    .bind(item.id)
    .fetch_optional(state.db.pool())
    .await
    .map_err(db("album release id"))?
    .flatten();
    if let Some(mbid) = mbid {
        if !out
            .iter()
            .any(|(k, v)| k == "musicbrainz_release" && *v == mbid)
        {
            out.push(("musicbrainz_release".into(), mbid));
        }
    }
    Ok(out)
}

/// What one catalog offers for `key`/`id`. Failures are logged and give nothing.
async fn offered_by(
    state: &WorkerState,
    item_kind: &str,
    key: &str,
    id: &str,
) -> Vec<ArtworkCandidateDto> {
    let poster = |url: String, source: &str| ArtworkCandidateDto {
        slot: ArtworkSlot::Poster,
        url,
        source: source.into(),
        width: None,
        height: None,
    };
    let found: Result<Vec<ArtworkCandidateDto>> = match key {
        "tmdb" if matches!(item_kind, "movie" | "series") => match build_tmdb_client(state).await {
            Ok(Some(tmdb)) => {
                let kind = if item_kind == "movie" {
                    prism_core::ItemKind::Movie
                } else {
                    prism_core::ItemKind::Series
                };
                tmdb.images(kind, id).await
            }
            Ok(None) => Ok(Vec::new()),
            Err(e) => Err(e),
        },
        "tvmaze" if item_kind == "series" => build_tvmaze_client(state).images(id).await,
        "musicbrainz_release" => build_musicbrainz_client(state).release_art(id).await,
        "deezer_release" => build_deezer_client(state)
            .album_cover(id)
            .await
            .map(|u| u.map(|u| poster(u, "Deezer")).into_iter().collect()),
        "itunes_release" | "itunes_podcast" => build_itunes_client(state)
            .artwork(id)
            .await
            .map(|u| u.map(|u| poster(u, "iTunes")).into_iter().collect()),
        "audible" => build_audnexus_client(state).book(id).await.map(|b| {
            b.and_then(|b| b.image)
                .map(|u| poster(u, "Audible"))
                .into_iter()
                .collect()
        }),
        "openlibrary" => build_openlibrary_client(state).work_covers(id).await,
        _ => Ok(Vec::new()),
    };
    found.unwrap_or_else(|e| {
        tracing::warn!(key, id, error = %e, "couldn't list artwork");
        Vec::new()
    })
}

/// `GET /api/v1/items/{id}/artwork`: covers and backdrops the item's catalogs offer.
pub async fn artwork_candidates(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path(item_id): Path<Uuid>,
) -> AppResult<Json<Vec<ArtworkCandidateDto>>> {
    let item = writable_item(&state, &auth, item_id).await?;
    let mut out: Vec<ArtworkCandidateDto> = Vec::new();
    for (key, id) in catalog_ids(&state, &item).await? {
        for c in offered_by(&state, &item.item_kind, &key, &id).await {
            if !out.iter().any(|o| o.url == c.url) {
                out.push(c);
            }
        }
    }
    sqlx::query(
        "INSERT INTO provider_lookups (provider, lookup_key, result, fetched_at)
         VALUES ($1, $2, $3, NOW())
         ON CONFLICT (provider, lookup_key) DO UPDATE SET result = $3, fetched_at = NOW()",
    )
    .bind(OFFERED)
    .bind(item_id.to_string())
    .bind(json!(out
        .iter()
        .map(|c| json!({ "url": c.url, "slot": c.slot }))
        .collect::<Vec<_>>()))
    .execute(state.db.pool())
    .await
    .map_err(db("remember offered artwork"))?;
    Ok(Json(out))
}

/// `POST /api/v1/items/{id}/artwork`: stores a picture the last `GET` offered for this item and
/// returns its id. Only offered pictures are fetched, so the worker never downloads an arbitrary
/// address.
pub async fn fetch_artwork(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path(item_id): Path<Uuid>,
    Json(req): Json<FetchArtworkRequest>,
) -> AppResult<Json<ImageUploadResponse>> {
    writable_item(&state, &auth, item_id).await?;
    let offered: Option<Value> = sqlx::query_scalar(
        "SELECT result FROM provider_lookups
         WHERE provider = $1 AND lookup_key = $2 AND fetched_at > NOW() - INTERVAL '1 day'",
    )
    .bind(OFFERED)
    .bind(item_id.to_string())
    .fetch_optional(state.db.pool())
    .await
    .map_err(db("offered artwork"))?;
    let slot = offered
        .as_ref()
        .and_then(Value::as_array)
        .and_then(|list| {
            list.iter()
                .find(|c| c.get("url").and_then(Value::as_str) == Some(req.url.as_str()))
        })
        .and_then(|c| serde_json::from_value::<ArtworkSlot>(c.get("slot")?.clone()).ok())
        .ok_or_else(|| {
            PrismError::BadRequest("that picture wasn't offered for this item".into())
        })?;
    let kind = match slot {
        ArtworkSlot::Poster => ArtifactKind::Poster,
        ArtworkSlot::Backdrop => ArtifactKind::Backdrop,
    };
    let fingerprint = format!("picked:{}", blake3::hash(req.url.as_bytes()).to_hex());
    let artifact_id = cache_remote_artwork(&state, &fingerprint, kind, &req.url).await?;
    Ok(Json(ImageUploadResponse { artifact_id }))
}
