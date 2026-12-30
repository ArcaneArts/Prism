//! Watch > Movies: every movie the caller can see, a page at a time, sorted and filtered on the
//! server so a library of thousands loads as fast as one of ten.

use std::collections::{BTreeMap, HashMap};

use axum::extract::{Query, State};
use axum::Json;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use prism_core::PrismError;
use prism_db::repos::catalog as catalog_repo;
use prism_db::repos::profiles::rating_predicate;
use prism_protocol::{MovieBrowseResponse, MoviePosterPreviewDto};
use serde::Deserialize;
use uuid::Uuid;

use crate::auth::AuthUser;
use crate::error::AppResult;
use crate::ingest::artwork::sniff_image;
use crate::routes::catalog::{item_row_to_summary, progress_to_dto};
use crate::state::WorkerState;

/// Movies a page holds at most.
const MAX_PAGE: i64 = 200;

#[derive(Debug, Deserialize)]
pub struct MovieBrowseQuery {
    /// `title` (default), `year`, `added`, `rating` or `runtime`.
    pub sort: Option<String>,
    /// `asc` or `desc`; titles default to A-Z, everything else to newest, best or longest first.
    pub order: Option<String>,
    /// Only movies the caller hasn't finished.
    #[serde(default)]
    pub unwatched: bool,
    pub genre: Option<String>,
    /// 1990 for the 1990s.
    pub decade: Option<i32>,
    pub library_id: Option<Uuid>,
    pub offset: Option<i64>,
    pub limit: Option<i64>,
}

/// The ORDER BY for a sort, with the title as tie-break.
fn order_by(sort: Option<&str>, order: Option<&str>) -> AppResult<String> {
    let (col, default_desc) = match sort.unwrap_or("title") {
        "title" => ("lower(COALESCE(mi.sort_title, mi.title))", false),
        "year" => ("COALESCE(mi.year, 0)", true),
        "added" => ("mi.added_at", true),
        "rating" => ("COALESCE(mi.rating_community, 0)", true),
        "runtime" => ("COALESCE(mi.duration_ms, 0)", true),
        other => return Err(PrismError::BadRequest(format!("unknown sort `{other}`")).into()),
    };
    let desc = match order {
        None => default_desc,
        Some("asc") => false,
        Some("desc") => true,
        Some(other) => {
            return Err(PrismError::BadRequest(format!("unknown order `{other}`")).into())
        }
    };
    let dir = if desc { "DESC" } else { "ASC" };
    Ok(format!(
        "{col} {dir}, lower(COALESCE(mi.sort_title, mi.title)), mi.id"
    ))
}

fn page_previews(
    poster_ids: &[Uuid],
    mut ready: HashMap<Uuid, (Uuid, Vec<u8>)>,
) -> BTreeMap<Uuid, MoviePosterPreviewDto> {
    poster_ids
        .iter()
        .filter_map(|id| {
            let (thumbnail_artifact_id, jpeg) = ready.remove(id)?;
            if sniff_image(&jpeg) != Some("image/jpeg") || !jpeg.ends_with(&[0xff, 0xd9]) {
                return None;
            }
            Some((
                *id,
                MoviePosterPreviewDto {
                    thumbnail_artifact_id,
                    preview_jpeg: STANDARD.encode(jpeg),
                },
            ))
        })
        .collect()
}

/// `GET /api/v1/watch/movies`.
pub async fn browse_movies(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Query(q): Query<MovieBrowseQuery>,
) -> AppResult<Json<MovieBrowseResponse>> {
    let scope = auth.scope(&state).await?;
    let mut libraries = state.accessible_library_ids(&auth.user).await?;
    if let Some(id) = q.library_id {
        if !libraries.contains(&id) {
            return Err(PrismError::Forbidden("no access to requested library".into()).into());
        }
        libraries = vec![id];
    }
    let order = order_by(q.sort.as_deref(), q.order.as_deref())?;
    let limit = q.limit.unwrap_or(120).clamp(1, MAX_PAGE);
    let offset = q.offset.unwrap_or(0).max(0);
    let restrictions = auth.restrictions(&state).await?;
    let (rank, unrated) = restrictions.sql_binds();
    let pool = state.db.pool();
    let genre = q.genre.as_deref().map(str::trim).filter(|g| !g.is_empty());

    // $1 libraries, $2/$3 restrictions, $4 genre, $5 decade, $6 unwatched, $7 profile key.
    let filtered = format!(
        "FROM media_items mi
         WHERE mi.library_id = ANY($1) AND mi.item_kind = 'movie' AND {vis}
           AND ($4::text IS NULL OR EXISTS (
                SELECT 1 FROM media_tags t JOIN genres g ON g.id = t.genre_id
                WHERE t.item_id = mi.id AND lower(g.name) = lower($4)))
           AND ($5::int IS NULL OR (mi.year >= $5 AND mi.year < $5 + 10))
           AND (NOT $6 OR NOT EXISTS (
                SELECT 1 FROM playback_progress pp
                WHERE pp.profile_key = $7 AND pp.item_id = mi.id AND pp.completed))",
        vis = rating_predicate("mi.id", 2)
    );
    let rows = sqlx::query_as::<_, catalog_repo::MediaItemRow>(&format!(
        "SELECT mi.id, mi.library_id, mi.parent_id, mi.item_kind, mi.client_tab, mi.identification_state,
                mi.title, mi.sort_title, mi.original_title, mi.overview, mi.release_date, mi.year, mi.duration_ms,
                mi.rating_community, mi.content_rating, mi.external_ids, mi.poster_artifact_id,
                mi.backdrop_artifact_id, mi.trickplay_vtt_artifact_id, mi.trickplay_sprite_artifact_id,
                mi.metadata_locked, mi.added_at, mi.updated_at
         {filtered} ORDER BY {order} LIMIT $8 OFFSET $9"
    ))
    .bind(&libraries)
    .bind(rank)
    .bind(unrated)
    .bind(genre)
    .bind(q.decade)
    .bind(q.unwatched)
    .bind(scope.key())
    .bind(limit)
    .bind(offset)
    .fetch_all(pool)
    .await
    .map_err(|e| PrismError::Database(format!("browse movies: {e}")))?;
    let total: i64 = sqlx::query_scalar(&format!("SELECT COUNT(*) {filtered}"))
        .bind(&libraries)
        .bind(rank)
        .bind(unrated)
        .bind(genre)
        .bind(q.decade)
        .bind(q.unwatched)
        .bind(scope.key())
        .fetch_one(pool)
        .await
        .map_err(|e| PrismError::Database(format!("count movies: {e}")))?;

    // Progress for the page in one query, not one per card.
    let ids: Vec<Uuid> = rows.iter().map(|r| r.id).collect();
    let progress: HashMap<Uuid, catalog_repo::ProgressRow> =
        catalog_repo::list_progress_for_items(pool, scope, &ids)
            .await?
            .into_iter()
            .map(|p| (p.item_id, p))
            .collect();
    let items = rows
        .iter()
        .map(|r| item_row_to_summary(r, progress.get(&r.id).map(progress_to_dto), None, None))
        .collect();

    // Look up only posters from the authorized, filtered page. Several movies may share one.
    let mut poster_ids: Vec<_> = rows.iter().filter_map(|r| r.poster_artifact_id).collect();
    poster_ids.sort_unstable();
    poster_ids.dedup();
    let poster_previews = if poster_ids.is_empty() {
        BTreeMap::new()
    } else {
        let ready = crate::movie_thumbnails::for_page(&state, &poster_ids).await;
        page_previews(&poster_ids, ready)
    };

    // What the filter menus offer: everything visible, before filtering.
    let all = format!(
        "FROM media_items mi WHERE mi.library_id = ANY($1) AND mi.item_kind = 'movie' AND {}",
        rating_predicate("mi.id", 2)
    );
    let genres: Vec<String> = sqlx::query_scalar(&format!(
        "SELECT g.name FROM genres g WHERE EXISTS (
            SELECT 1 FROM media_tags t JOIN media_items mi ON mi.id = t.item_id
            WHERE t.genre_id = g.id AND mi.id IN (SELECT mi.id {all}))
         ORDER BY lower(g.name)"
    ))
    .bind(&libraries)
    .bind(rank)
    .bind(unrated)
    .fetch_all(pool)
    .await
    .map_err(|e| PrismError::Database(format!("movie genres: {e}")))?;
    let decades: Vec<i32> = sqlx::query_scalar(&format!(
        "SELECT DISTINCT (mi.year / 10) * 10 AS d {all} AND mi.year IS NOT NULL ORDER BY d DESC"
    ))
    .bind(&libraries)
    .bind(rank)
    .bind(unrated)
    .fetch_all(pool)
    .await
    .map_err(|e| PrismError::Database(format!("movie decades: {e}")))?;

    Ok(Json(MovieBrowseResponse {
        items,
        poster_previews,
        total,
        genres,
        decades,
    }))
}

#[cfg(test)]
mod tests {
    use super::{order_by, page_previews};
    use std::collections::HashMap;
    use uuid::Uuid;

    #[test]
    fn only_ready_posters_on_the_page_get_previews() {
        let poster = Uuid::new_v4();
        let thumbnail = Uuid::new_v4();
        let off_page = Uuid::new_v4();
        let missing = Uuid::new_v4();
        let truncated = Uuid::new_v4();
        let jpeg = vec![0xff, 0xd8, 0xff, 0xe0, 0, 2, 0xff, 0xd9];
        let ready = HashMap::from([
            (poster, (thumbnail, jpeg.clone())),
            (off_page, (Uuid::new_v4(), jpeg)),
            (truncated, (Uuid::new_v4(), vec![0xff, 0xd8, 0xff])),
        ]);
        let previews = page_previews(&[poster, missing, truncated], ready);
        assert_eq!(previews.len(), 1);
        assert_eq!(previews[&poster].thumbnail_artifact_id, thumbnail);
        assert_eq!(previews[&poster].preview_jpeg, "/9j/4AAC/9k=");
    }

    #[test]
    fn sorts_default_to_the_useful_direction() {
        assert!(order_by(None, None)
            .unwrap()
            .starts_with("lower(COALESCE(mi.sort_title, mi.title)) ASC"));
        assert!(order_by(Some("year"), None)
            .unwrap()
            .starts_with("COALESCE(mi.year, 0) DESC"));
        assert!(order_by(Some("added"), Some("asc"))
            .unwrap()
            .starts_with("mi.added_at ASC"));
        assert!(order_by(Some("runtime"), Some("desc")).is_ok());
        assert!(order_by(Some("rating; DROP TABLE x"), None).is_err());
        assert!(order_by(Some("title"), Some("sideways")).is_err());
    }
}
