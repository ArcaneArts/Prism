//! Listen > Music shelves: album artists (with their photos) and the playlists the caller used
//! most recently, plus one artist's albums and tracks.

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::Json;
use prism_core::PrismError;
use prism_db::repos::profiles::{rating_predicate, visibility_predicate, ContentRestrictions};
use prism_db::repos::{catalog as catalog_repo, playlists as pl_repo};
use prism_protocol::{
    ArtistDetailResponse, ArtistSummaryDto, GenreSummaryDto, MediaItemSummaryDto, PlaylistShelfDto,
};
use serde::Deserialize;
use uuid::Uuid;

use crate::auth::AuthUser;
use crate::error::AppResult;
use crate::routes::catalog::enrich_summaries;
use crate::routes::playlists::{in_order, playlist_dto, smart_item_ids, Viewer};
use crate::state::WorkerState;

/// Artists the shelf shows at most.
const ARTIST_LIMIT: i64 = 30;
/// Entries a Browse list returns at most.
const BROWSE_LIMIT: i64 = 1000;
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
    restrictions: &ContentRestrictions,
    only: Option<&str>,
    limit: i64,
) -> AppResult<Vec<ArtistRow>> {
    let (rank, unrated) = restrictions.sql_binds();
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
                AND t.library_id = a.library_id AND {visible_track}
         WHERE a.item_kind = 'album' AND a.library_id = ANY($1)
           AND {visible_album}
           AND btrim(d.artist_name) <> '' AND NOT (lower(btrim(d.artist_name)) = ANY($2))
           AND ($3::text IS NULL OR lower(btrim(d.artist_name)) = lower(btrim($3)))
         GROUP BY lower(btrim(d.artist_name))
         ORDER BY COUNT(t.id) DESC, MAX(a.added_at) DESC
         LIMIT $4",
        visible_track = visibility_predicate("t.id", 5),
        visible_album = rating_predicate("a.id", 5)
    ))
    .bind(libraries)
    .bind(NOT_ARTISTS.map(String::from).to_vec())
    .bind(only)
    .bind(limit)
    .bind(rank)
    .bind(unrated)
    .fetch_all(state.db.pool())
    .await
    .map_err(|e| PrismError::Database(format!("list artists: {e}")))?;
    Ok(rows)
}

/// The artists shelf for these libraries.
pub(crate) async fn artists(
    state: &WorkerState,
    libraries: &[Uuid],
    restrictions: &ContentRestrictions,
) -> AppResult<Vec<ArtistSummaryDto>> {
    Ok(
        artist_rows(state, libraries, restrictions, None, ARTIST_LIMIT)
            .await?
            .into_iter()
            .map(Into::into)
            .collect(),
    )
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
    let mut viewer = Viewer::load(&state, &auth).await?;
    if let Some(only) = q.library_id {
        viewer.libraries.retain(|library| *library == only);
    }
    let artist = artist_rows(
        &state,
        &viewer.libraries,
        &viewer.restrictions,
        Some(&q.name),
        1,
    )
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
    .bind(&viewer.libraries)
    .bind(&artist.name)
    .fetch_all(pool)
    .await
    .map_err(|e| PrismError::Database(format!("artist albums: {e}")))?;
    let visible = viewer.visible_items(&state, &album_ids).await?;
    let album_rows = in_order(album_ids, &visible);
    let mut track_rows = Vec::new();
    for album in &album_rows {
        track_rows
            .extend(catalog_repo::list_children_items(pool, album.id, &viewer.restrictions).await?);
    }
    let albums = enrich_summaries(&state, viewer.scope, &album_rows).await?;
    let tracks = enrich_summaries(&state, viewer.scope, &track_rows).await?;
    Ok(Json(ArtistDetailResponse {
        artist: artist.into(),
        albums,
        tracks,
    }))
}

#[derive(Debug, Deserialize)]
pub struct BrowseQuery {
    pub library_id: Option<Uuid>,
    /// `album`, `track`, `audiobook` or `podcast_episode` (items only).
    pub kind: Option<String>,
    /// Only items tagged with this genre (items only).
    pub genre: Option<String>,
}

/// The caller's libraries, or the one they asked for when they may see it.
async fn browse_libraries(
    state: &WorkerState,
    auth: &AuthUser,
    only: Option<Uuid>,
) -> AppResult<Vec<Uuid>> {
    let libraries = state.accessible_library_ids(&auth.user).await?;
    match only {
        Some(id) if !libraries.contains(&id) => {
            Err(PrismError::Forbidden("no access to requested library".into()).into())
        }
        Some(id) => Ok(vec![id]),
        None => Ok(libraries),
    }
}

/// `GET /api/v1/listen/artists`: every album artist, those with the most tracks first.
pub async fn list_artists(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Query(q): Query<BrowseQuery>,
) -> AppResult<Json<Vec<ArtistSummaryDto>>> {
    let libraries = browse_libraries(&state, &auth, q.library_id).await?;
    let restrictions = auth.restrictions(&state).await?;
    let rows = artist_rows(&state, &libraries, &restrictions, None, BROWSE_LIMIT).await?;
    Ok(Json(rows.into_iter().map(Into::into).collect()))
}

#[derive(sqlx::FromRow)]
struct GenreRow {
    name: String,
    album_count: i64,
    track_count: i64,
    covers: Vec<Uuid>,
}

/// `GET /api/v1/listen/genres`: the genres music is tagged with, the biggest first.
pub async fn list_genres(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Query(q): Query<BrowseQuery>,
) -> AppResult<Json<Vec<GenreSummaryDto>>> {
    let libraries = browse_libraries(&state, &auth, q.library_id).await?;
    let (rank, unrated) = auth.restrictions(&state).await?.sql_binds();
    let rows: Vec<GenreRow> = sqlx::query_as(&format!(
        "SELECT MIN(g.name) AS name,
                COUNT(DISTINCT i.id) FILTER (WHERE i.item_kind = 'album') AS album_count,
                COUNT(DISTINCT i.id) FILTER (WHERE i.item_kind = 'track') AS track_count,
                COALESCE((ARRAY_AGG(DISTINCT i.poster_artifact_id)
                   FILTER (WHERE i.poster_artifact_id IS NOT NULL AND i.item_kind = 'album'))[1:4],
                   '{{}}') AS covers
         FROM genres g
         JOIN media_tags t ON t.genre_id = g.id
         JOIN media_items i ON i.id = t.item_id
         WHERE i.library_id = ANY($1) AND i.item_kind IN ('album', 'track') AND {visible}
         GROUP BY lower(g.name)
         ORDER BY COUNT(DISTINCT i.id) FILTER (WHERE i.item_kind = 'track') DESC, MIN(g.name)
         LIMIT $2",
        visible = visibility_predicate("i.id", 3)
    ))
    .bind(&libraries)
    .bind(BROWSE_LIMIT)
    .bind(rank)
    .bind(unrated)
    .fetch_all(state.db.pool())
    .await
    .map_err(|e| PrismError::Database(format!("list genres: {e}")))?;
    Ok(Json(
        rows.into_iter()
            .map(|r| GenreSummaryDto {
                name: r.name,
                album_count: r.album_count,
                track_count: r.track_count,
                cover_artifact_ids: r.covers,
            })
            .collect(),
    ))
}

/// `GET /api/v1/listen/items?kind=…`: every album, song, audiobook or podcast episode, optionally
/// of one genre. Albums, songs and audiobooks by title; episodes newest first.
pub async fn list_items(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Query(q): Query<BrowseQuery>,
) -> AppResult<Json<Vec<MediaItemSummaryDto>>> {
    let scope = auth.scope(&state).await?;
    let kind = q.kind.as_deref().unwrap_or("track");
    if !["album", "track", "audiobook", "podcast_episode"].contains(&kind) {
        return Err(PrismError::BadRequest(format!("unknown kind {kind}")).into());
    }
    let libraries = browse_libraries(&state, &auth, q.library_id).await?;
    let restrictions = auth.restrictions(&state).await?;
    let (rank, unrated) = restrictions.sql_binds();
    let order = if kind == "podcast_episode" {
        "mi.added_at DESC"
    } else {
        "lower(COALESCE(mi.sort_title, mi.title)), mi.added_at DESC"
    };
    let rows = sqlx::query_as::<_, catalog_repo::MediaItemRow>(&format!(
        "SELECT mi.id, mi.library_id, mi.parent_id, mi.item_kind, mi.client_tab, mi.identification_state,
                mi.title, mi.sort_title, mi.original_title, mi.overview, mi.release_date, mi.year, mi.duration_ms,
                mi.rating_community, mi.content_rating, mi.external_ids, mi.poster_artifact_id,
                mi.backdrop_artifact_id, mi.trickplay_vtt_artifact_id, mi.trickplay_sprite_artifact_id,
                mi.metadata_locked, mi.added_at, mi.updated_at
         FROM media_items mi
         WHERE mi.library_id = ANY($1) AND mi.client_tab = 'listen' AND mi.item_kind = $2
           AND ($3::text IS NULL OR EXISTS (
                SELECT 1 FROM media_tags t JOIN genres g ON g.id = t.genre_id
                WHERE t.item_id = mi.id AND lower(g.name) = lower($3)))
           AND {vis}
         ORDER BY {order}
         LIMIT $4",
        vis = visibility_predicate("mi.id", 5)
    ))
    .bind(&libraries)
    .bind(kind)
    .bind(q.genre.as_deref())
    .bind(BROWSE_LIMIT)
    .bind(rank)
    .bind(unrated)
    .fetch_all(state.db.pool())
    .await
    .map_err(|e| PrismError::Database(format!("browse items: {e}")))?;
    Ok(Json(enrich_summaries(&state, scope, &rows).await?))
}

#[derive(Debug, Deserialize)]
pub struct PodcastShowQuery {
    /// The show's name, as its episodes carry it (`podcast_episode_details.show_name`).
    pub show: String,
    pub library_id: Option<Uuid>,
}

/// `GET /api/v1/podcasts/episodes?show=…`: one podcast's episodes, audio and video alike, newest
/// first. Episodes aren't filed under a show item, so their show name groups them.
pub async fn podcast_show_episodes(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Query(q): Query<PodcastShowQuery>,
) -> AppResult<Json<Vec<MediaItemSummaryDto>>> {
    let scope = auth.scope(&state).await?;
    let libraries = browse_libraries(&state, &auth, q.library_id).await?;
    let restrictions = auth.restrictions(&state).await?;
    let (rank, unrated) = restrictions.sql_binds();
    let rows = sqlx::query_as::<_, catalog_repo::MediaItemRow>(&format!(
        "SELECT mi.id, mi.library_id, mi.parent_id, mi.item_kind, mi.client_tab, mi.identification_state,
                mi.title, mi.sort_title, mi.original_title, mi.overview, mi.release_date, mi.year, mi.duration_ms,
                mi.rating_community, mi.content_rating, mi.external_ids, mi.poster_artifact_id,
                mi.backdrop_artifact_id, mi.trickplay_vtt_artifact_id, mi.trickplay_sprite_artifact_id,
                mi.metadata_locked, mi.added_at, mi.updated_at
         FROM media_items mi
         JOIN podcast_episode_details p ON p.item_id = mi.id
         WHERE mi.library_id = ANY($1) AND mi.item_kind = 'podcast_episode'
           AND lower(btrim(p.show_name)) = lower(btrim($2))
           AND {vis}
         ORDER BY p.published_at DESC NULLS LAST, p.season_number DESC NULLS LAST,
                  p.episode_number DESC NULLS LAST, mi.added_at DESC
         LIMIT $3",
        vis = visibility_predicate("mi.id", 4)
    ))
    .bind(&libraries)
    .bind(&q.show)
    .bind(BROWSE_LIMIT)
    .bind(rank)
    .bind(unrated)
    .fetch_all(state.db.pool())
    .await
    .map_err(|e| PrismError::Database(format!("podcast episodes: {e}")))?;
    Ok(Json(enrich_summaries(&state, scope, &rows).await?))
}
