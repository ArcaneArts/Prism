//! Listen > Music shelves: album artists (with their photos) and the playlists the caller used
//! most recently, plus one artist's albums and tracks.

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::Json;
use prism_core::PrismError;
use prism_db::repos::{catalog as catalog_repo, playlists as pl_repo};
use prism_protocol::{ArtistDetailResponse, ArtistSummaryDto, PlaylistShelfDto};
use serde::Deserialize;
use uuid::Uuid;

use crate::auth::AuthUser;
use crate::error::AppResult;
use crate::routes::catalog::enrich_summary;
use crate::routes::playlists::{playlist_dto, smart_item_ids, Viewer};
use crate::state::WorkerState;

/// Artists the shelf shows at most.
const ARTIST_LIMIT: i64 = 30;
/// Playlists the shelf shows at most.
const PLAYLIST_LIMIT: usize = 12;
/// Album artists that are not people.
const NOT_ARTISTS: [&str; 2] = ["various artists", "unknown artist"];

/// The fingerprint an artist's photo is cached under, in SQL over `d.artist_name`; matching
/// writes it in `online_match::music::artist_photo`.
const ARTIST_SQL_KEY: &str = "'artist:' || md5(lower(btrim(d.artist_name)))";

#[derive(sqlx::FromRow)]
struct ArtistRow {
    name: String,
    album_count: i64,
    track_count: i64,
    picture_artifact_id: Option<Uuid>,
    cover_artifact_id: Option<Uuid>,
}

impl From<ArtistRow> for ArtistSummaryDto {
    fn from(r: ArtistRow) -> Self {
        Self {
            name: r.name,
            album_count: r.album_count,
            track_count: r.track_count,
            picture_artifact_id: r.picture_artifact_id,
            cover_artifact_id: r.cover_artifact_id,
        }
    }
}

/// Album artists in these libraries, `only` one of them when given.
async fn artist_rows(
    state: &WorkerState,
    libraries: &[Uuid],
    only: Option<&str>,
) -> AppResult<Vec<ArtistRow>> {
    let rows = sqlx::query_as::<_, ArtistRow>(&format!(
        "SELECT MIN(d.artist_name) AS name,
                COUNT(DISTINCT a.id) AS album_count,
                COUNT(t.id) AS track_count,
                (SELECT ca.id FROM content_artifacts ca
                  WHERE ca.content_fingerprint = MIN({ARTIST_SQL_KEY}) AND ca.artifact_kind = 'poster')
                  AS picture_artifact_id,
                (ARRAY_AGG(a.poster_artifact_id ORDER BY a.added_at DESC)
                   FILTER (WHERE a.poster_artifact_id IS NOT NULL))[1] AS cover_artifact_id
         FROM media_items a
         JOIN music_album_details d ON d.item_id = a.id
         LEFT JOIN media_items t ON t.parent_id = a.id AND t.item_kind = 'track'
         WHERE a.item_kind = 'album' AND a.library_id = ANY($1)
           AND btrim(d.artist_name) <> '' AND NOT (lower(btrim(d.artist_name)) = ANY($2))
           AND ($3::text IS NULL OR lower(btrim(d.artist_name)) = lower(btrim($3)))
         GROUP BY lower(btrim(d.artist_name))
         ORDER BY COUNT(t.id) DESC, MAX(a.added_at) DESC
         LIMIT $4"
    ))
    .bind(libraries)
    .bind(NOT_ARTISTS.map(String::from).to_vec())
    .bind(only)
    .bind(ARTIST_LIMIT)
    .fetch_all(state.db.pool())
    .await
    .map_err(|e| PrismError::Database(format!("list artists: {e}")))?;
    Ok(rows)
}

/// The artists shelf for these libraries.
pub(crate) async fn artists(
    state: &WorkerState,
    libraries: &[Uuid],
) -> AppResult<Vec<ArtistSummaryDto>> {
    Ok(artist_rows(state, libraries, None)
        .await?
        .into_iter()
        .map(Into::into)
        .collect())
}

/// Up to four distinct covers of these items, in order: their own art, else their album's.
async fn covers_of(state: &WorkerState, item_ids: &[Uuid]) -> AppResult<Vec<Uuid>> {
    let arts: Vec<Option<Uuid>> = sqlx::query_scalar(
        "SELECT COALESCE(i.poster_artifact_id, p.poster_artifact_id)
         FROM UNNEST($1::uuid[]) WITH ORDINALITY u(id, ord)
         JOIN media_items i ON i.id = u.id
         LEFT JOIN media_items p ON p.id = i.parent_id
         ORDER BY u.ord",
    )
    .bind(item_ids)
    .fetch_all(state.db.pool())
    .await
    .map_err(|e| PrismError::Database(format!("playlist covers: {e}")))?;
    let mut out: Vec<Uuid> = Vec::new();
    for art in arts.into_iter().flatten() {
        if !out.contains(&art) {
            out.push(art);
        }
        if out.len() == 4 {
            break;
        }
    }
    Ok(out)
}

/// The caller's playlists and the ones they collaborate on or played, most recently played or
/// changed first.
pub(crate) async fn recent_playlists(
    state: &WorkerState,
    auth: &AuthUser,
) -> AppResult<Vec<PlaylistShelfDto>> {
    let pool = state.db.pool();
    let user_id = auth.user.id;
    let ranked: Vec<Uuid> = sqlx::query_scalar(
        "SELECT p.id FROM playlists p
         LEFT JOIN playlist_plays pp ON pp.playlist_id = p.id AND pp.user_id = $1
         WHERE p.owner_user_id = $1 OR pp.user_id IS NOT NULL
            OR EXISTS (SELECT 1 FROM playlist_collaborators c WHERE c.playlist_id = p.id AND c.user_id = $1)
         ORDER BY GREATEST(p.updated_at, COALESCE(pp.played_at, p.updated_at)) DESC
         LIMIT $2",
    )
    .bind(user_id)
    .bind(PLAYLIST_LIMIT as i64)
    .fetch_all(pool)
    .await
    .map_err(|e| PrismError::Database(format!("recent playlists: {e}")))?;
    if ranked.is_empty() {
        return Ok(Vec::new());
    }
    let viewer = Viewer::load(state, auth).await?;
    let mut out = Vec::with_capacity(ranked.len());
    for id in ranked {
        let access = pl_repo::playlist_access(pool, id, user_id).await?;
        if !access.can_view() {
            continue;
        }
        let Some(row) = pl_repo::get_playlist(pool, id).await? else {
            continue;
        };
        let playlist = playlist_dto(state, &viewer, &row, access).await?;
        let mut covers: Vec<Uuid> = row.cover_artifact_id.into_iter().collect();
        if covers.is_empty() {
            let items: Vec<Uuid> = if row.kind == "smart" {
                smart_item_ids(state, &viewer, &row).await?
            } else {
                pl_repo::list_entries(pool, row.id)
                    .await?
                    .into_iter()
                    .map(|e| e.item_id)
                    .collect()
            };
            covers = covers_of(state, &items).await?;
        }
        out.push(PlaylistShelfDto {
            playlist,
            cover_artifact_ids: covers,
        });
    }
    Ok(out)
}

/// `POST /api/v1/playlists/{playlist_id}/played`: the caller started playing this playlist.
pub async fn mark_playlist_played(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path(playlist_id): Path<Uuid>,
) -> AppResult<StatusCode> {
    let pool = state.db.pool();
    if !pl_repo::playlist_access(pool, playlist_id, auth.user.id)
        .await?
        .can_view()
    {
        return Err(PrismError::NotFound("playlist not found".into()).into());
    }
    sqlx::query(
        "INSERT INTO playlist_plays (playlist_id, user_id) VALUES ($1, $2)
         ON CONFLICT (playlist_id, user_id) DO UPDATE SET played_at = NOW()",
    )
    .bind(playlist_id)
    .bind(auth.user.id)
    .execute(pool)
    .await
    .map_err(|e| PrismError::Database(format!("record playlist play: {e}")))?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Deserialize)]
pub struct ArtistQuery {
    pub name: String,
    pub library_id: Option<Uuid>,
}

/// `GET /api/v1/listen/artist?name=…`: one album artist's albums (newest first) and their tracks.
pub async fn get_artist(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Query(q): Query<ArtistQuery>,
) -> AppResult<Json<ArtistDetailResponse>> {
    let mut libraries = state.accessible_library_ids(&auth.user).await?;
    if let Some(only) = q.library_id {
        libraries.retain(|l| *l == only);
    }
    let artist = artist_rows(&state, &libraries, Some(&q.name))
        .await?
        .into_iter()
        .next()
        .ok_or_else(|| PrismError::NotFound("artist not found".into()))?;
    let pool = state.db.pool();
    let album_ids: Vec<Uuid> = sqlx::query_scalar(
        "SELECT a.id FROM media_items a JOIN music_album_details d ON d.item_id = a.id
         WHERE a.item_kind = 'album' AND a.library_id = ANY($1)
           AND lower(btrim(d.artist_name)) = lower(btrim($2))
         ORDER BY a.year DESC NULLS LAST, a.added_at DESC",
    )
    .bind(&libraries)
    .bind(&artist.name)
    .fetch_all(pool)
    .await
    .map_err(|e| PrismError::Database(format!("artist albums: {e}")))?;
    let viewer = Viewer::load(&state, &auth).await?;
    let mut albums = Vec::with_capacity(album_ids.len());
    let mut tracks = Vec::new();
    for album_id in album_ids {
        let Some(album) = catalog_repo::get_media_item(pool, album_id).await? else {
            continue;
        };
        if !viewer.can_see(&state, &album).await? {
            continue;
        }
        albums.push(enrich_summary(&state, auth.user.id, &album).await?);
        for track in catalog_repo::list_children_items(pool, album_id, &viewer.restrictions).await?
        {
            tracks.push(enrich_summary(&state, auth.user.id, &track).await?);
        }
    }
    Ok(Json(ArtistDetailResponse {
        artist: artist.into(),
        albums,
        tracks,
    }))
}
