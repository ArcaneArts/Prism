//! The Listen tree for car head units (Android Auto, CarPlay): `GET /api/v1/car/browse?node=`.
//!
//! Head units show a few short lists, so this is a small fixed tree:
//!
//! ```text
//! root
//! ├── recent                    in-progress tracks, audiobooks and episodes (playable)
//! ├── playlists → playlist:<id> → tracks
//! ├── albums    → album:<id>    → tracks
//! ├── audiobooks                (playable)
//! ├── podcasts  → podcast:<show> → episodes
//! └── downloads                 what `device_id` reported holding offline (playable)
//! ```
//!
//! Everything goes through the asking session's libraries and profile limits, and progress is
//! the signed-in profile's own, so a Kids profile in the car sees the Kids library.

use axum::extract::{Query, State};
use axum::Json;
use prism_core::PrismError;
use prism_db::repos::catalog as catalog_repo;
use prism_db::repos::playlists as pl_repo;
use prism_db::repos::profiles::{self as profiles_repo, visibility_predicate};
use prism_protocol::{CarBrowseResponse, CarNodeDto, MediaItemSummaryDto};
use serde::Deserialize;
use uuid::Uuid;

use crate::auth::AuthUser;
use crate::error::AppResult;
use crate::routes::catalog::enrich_summaries;
use crate::routes::playlists::{smart_item_ids, summaries, Viewer};
use crate::state::WorkerState;

/// Head units scroll poorly; Android Auto itself caps lists at a few hundred.
const LIST_LIMIT: i64 = 100;

const ITEM_COLS: &str = "mi.id, mi.library_id, mi.parent_id, mi.item_kind, mi.client_tab, mi.identification_state,
    mi.title, mi.sort_title, mi.original_title, mi.overview, mi.release_date, mi.year, mi.duration_ms,
    mi.rating_community, mi.content_rating, mi.external_ids, mi.poster_artifact_id,
    mi.backdrop_artifact_id, mi.trickplay_vtt_artifact_id, mi.trickplay_sprite_artifact_id,
    mi.metadata_locked, mi.added_at, mi.updated_at";

/// The root's children, in the order head units show them.
pub const ROOT_NODES: [(&str, &str); 6] = [
    ("recent", "Recent"),
    ("playlists", "Playlists"),
    ("albums", "Albums"),
    ("audiobooks", "Audiobooks"),
    ("podcasts", "Podcasts"),
    ("downloads", "Downloads"),
];

#[derive(Debug, Deserialize)]
pub struct CarBrowseQuery {
    pub node: Option<String>,
    /// The offline device the head unit is attached to, for `downloads`.
    pub device_id: Option<String>,
}

/// A parsed `node` value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CarNode {
    Root,
    Recent,
    Playlists,
    Playlist(Uuid),
    Albums,
    Album(Uuid),
    Audiobooks,
    Podcasts,
    Podcast(String),
    Downloads,
}

impl CarNode {
    pub fn parse(raw: Option<&str>) -> Option<Self> {
        let raw = raw.map(str::trim).unwrap_or("");
        Some(match raw {
            "" | "root" => Self::Root,
            "recent" => Self::Recent,
            "playlists" => Self::Playlists,
            "albums" => Self::Albums,
            "audiobooks" => Self::Audiobooks,
            "podcasts" => Self::Podcasts,
            "downloads" => Self::Downloads,
            _ => {
                let (kind, rest) = raw.split_once(':')?;
                match kind {
                    "playlist" => Self::Playlist(rest.parse().ok()?),
                    "album" => Self::Album(rest.parse().ok()?),
                    "podcast" if !rest.trim().is_empty() => Self::Podcast(rest.to_string()),
                    _ => return None,
                }
            }
        })
    }

    pub fn id(&self) -> String {
        match self {
            Self::Root => "root".into(),
            Self::Recent => "recent".into(),
            Self::Playlists => "playlists".into(),
            Self::Playlist(id) => format!("playlist:{id}"),
            Self::Albums => "albums".into(),
            Self::Album(id) => format!("album:{id}"),
            Self::Audiobooks => "audiobooks".into(),
            Self::Podcasts => "podcasts".into(),
            Self::Podcast(show) => format!("podcast:{show}"),
            Self::Downloads => "downloads".into(),
        }
    }
}

fn artwork(id: Option<Uuid>) -> Option<String> {
    id.map(|a| format!("/api/v1/artifacts/{a}"))
}

fn folder(
    id: String,
    title: impl Into<String>,
    subtitle: Option<String>,
    art: Option<Uuid>,
) -> CarNodeDto {
    CarNodeDto {
        id,
        title: title.into(),
        subtitle,
        artwork_url: artwork(art),
        browsable: true,
        playable: false,
        item_id: None,
        item_kind: None,
        duration_ms: None,
        progress_ms: None,
    }
}

/// A playable leaf: its `id` is the item id, which the app hands to a playback session.
pub fn playable(s: &MediaItemSummaryDto) -> CarNodeDto {
    CarNodeDto {
        id: s.id.to_string(),
        title: s.title.clone(),
        subtitle: s.author_or_artist.clone().or_else(|| s.subtitle.clone()),
        artwork_url: artwork(s.poster_artifact_id),
        browsable: false,
        playable: true,
        item_id: Some(s.id),
        item_kind: Some(s.item_kind),
        duration_ms: s.duration_ms,
        progress_ms: s
            .progress
            .as_ref()
            .filter(|p| !p.completed && p.position_ms > 0)
            .map(|p| p.position_ms),
    }
}

/// Runs an item query whose visibility predicate takes `$3`/`$4` after `$1` (libraries) and `$2`.
async fn items<T>(
    state: &WorkerState,
    auth: &AuthUser,
    sql: &str,
    libraries: &[Uuid],
    second: T,
) -> AppResult<Vec<MediaItemSummaryDto>>
where
    T: for<'a> sqlx::Encode<'a, sqlx::Postgres> + sqlx::Type<sqlx::Postgres> + Send + 'static,
{
    let scope = auth.scope(state).await?;
    let (rank, unrated) = auth.restrictions(state).await?.sql_binds();
    let rows = sqlx::query_as::<_, catalog_repo::MediaItemRow>(sql)
        .bind(libraries.to_vec())
        .bind(second)
        .bind(rank)
        .bind(unrated)
        .fetch_all(state.db.pool())
        .await
        .map_err(|e| PrismError::Database(format!("car browse: {e}")))?;
    enrich_summaries(state, scope, &rows).await
}

/// `GET /api/v1/car/browse?node=&device_id=`.
pub async fn browse(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Query(q): Query<CarBrowseQuery>,
) -> AppResult<Json<CarBrowseResponse>> {
    let scope = auth.scope(&state).await?;
    let node = CarNode::parse(q.node.as_deref()).ok_or_else(|| {
        PrismError::NotFound(format!("no car node {:?}", q.node.unwrap_or_default()))
    })?;
    let libraries = match node {
        CarNode::Downloads => state.downloadable_library_ids(&auth.user).await?,
        _ => state.accessible_library_ids(&auth.user).await?,
    };
    let vis = visibility_predicate("mi.id", 3);

    let (title, children): (String, Vec<CarNodeDto>) = match &node {
        CarNode::Root => (
            "Prism".into(),
            ROOT_NODES
                .iter()
                .map(|(id, title)| folder((*id).into(), *title, None, None))
                .collect(),
        ),
        CarNode::Recent => {
            let sql = format!(
                "SELECT {ITEM_COLS} FROM playback_progress pp JOIN media_items mi ON mi.id = pp.item_id
                 WHERE mi.library_id = ANY($1) AND pp.profile_key = $2 AND pp.completed = FALSE
                   AND pp.position_ms > 0 AND mi.client_tab = 'listen'
                   AND mi.item_kind IN ('track', 'audiobook', 'podcast_episode') AND {vis}
                 ORDER BY pp.last_played_at DESC LIMIT {LIST_LIMIT}"
            );
            let list = items(&state, &auth, &sql, &libraries, scope.key()).await?;
            ("Recent".into(), list.iter().map(playable).collect())
        }
        CarNode::Albums => {
            let sql = format!(
                "SELECT {ITEM_COLS} FROM media_items mi
                 WHERE mi.library_id = ANY($1) AND mi.client_tab = 'listen' AND mi.item_kind = $2 AND {vis}
                 ORDER BY lower(COALESCE(mi.sort_title, mi.title)) LIMIT {LIST_LIMIT}"
            );
            let list = items(&state, &auth, &sql, &libraries, "album").await?;
            let children = list
                .iter()
                .map(|a| {
                    folder(
                        CarNode::Album(a.id).id(),
                        a.title.clone(),
                        a.author_or_artist.clone(),
                        a.poster_artifact_id,
                    )
                })
                .collect();
            ("Albums".into(), children)
        }
        CarNode::Album(album_id) => {
            let sql = format!(
                "SELECT {ITEM_COLS} FROM media_items mi
                 LEFT JOIN music_track_details td ON td.item_id = mi.id
                 WHERE mi.library_id = ANY($1) AND mi.parent_id = $2 AND mi.item_kind = 'track' AND {vis}
                 ORDER BY td.disc_number NULLS FIRST, td.track_number NULLS LAST,
                          lower(COALESCE(mi.sort_title, mi.title)) LIMIT {LIST_LIMIT}"
            );
            let album = catalog_repo::get_media_item(state.db.pool(), *album_id)
                .await?
                .filter(|a| libraries.contains(&a.library_id) && a.item_kind == "album");
            let restrictions = auth.restrictions(&state).await?;
            let album = match album {
                Some(a)
                    if profiles_repo::item_allowed(state.db.pool(), a.id, &restrictions)
                        .await? =>
                {
                    a
                }
                _ => return Err(PrismError::NotFound("album not found".into()).into()),
            };
            let list = items(&state, &auth, &sql, &libraries, *album_id).await?;
            (album.title, list.iter().map(playable).collect())
        }
        CarNode::Audiobooks => {
            let sql = format!(
                "SELECT {ITEM_COLS} FROM media_items mi
                 LEFT JOIN playback_progress pp ON pp.item_id = mi.id AND pp.profile_key = $2
                 WHERE mi.library_id = ANY($1) AND mi.client_tab = 'listen' AND mi.item_kind = 'audiobook' AND {vis}
                 ORDER BY (pp.position_ms > 0 AND NOT pp.completed) IS TRUE DESC, pp.last_played_at DESC NULLS LAST,
                          lower(COALESCE(mi.sort_title, mi.title)) LIMIT {LIST_LIMIT}"
            );
            let list = items(&state, &auth, &sql, &libraries, scope.key()).await?;
            ("Audiobooks".into(), list.iter().map(playable).collect())
        }
        CarNode::Podcasts => {
            let (rank, unrated) = auth.restrictions(&state).await?.sql_binds();
            let shows: Vec<(String, i64, Option<Uuid>)> = sqlx::query_as(&format!(
                "SELECT btrim(p.show_name), COUNT(*),
                        (array_agg(mi.poster_artifact_id ORDER BY p.published_at DESC NULLS LAST)
                           FILTER (WHERE mi.poster_artifact_id IS NOT NULL))[1]
                 FROM media_items mi JOIN podcast_episode_details p ON p.item_id = mi.id
                 WHERE mi.library_id = ANY($1) AND mi.item_kind = 'podcast_episode' AND mi.client_tab = $2
                   AND p.show_name IS NOT NULL AND btrim(p.show_name) <> '' AND {vis}
                 GROUP BY btrim(p.show_name)
                 ORDER BY MAX(p.published_at) DESC NULLS LAST, MAX(mi.added_at) DESC LIMIT {LIST_LIMIT}"
            ))
            .bind(&libraries)
            .bind("listen")
            .bind(rank)
            .bind(unrated)
            .fetch_all(state.db.pool())
            .await
            .map_err(|e| PrismError::Database(format!("car podcasts: {e}")))?;
            let children = shows
                .into_iter()
                .map(|(show, n, art)| {
                    let subtitle = Some(if n == 1 {
                        "1 episode".into()
                    } else {
                        format!("{n} episodes")
                    });
                    folder(CarNode::Podcast(show.clone()).id(), show, subtitle, art)
                })
                .collect();
            ("Podcasts".into(), children)
        }
        CarNode::Podcast(show) => {
            let sql = format!(
                "SELECT {ITEM_COLS} FROM media_items mi JOIN podcast_episode_details p ON p.item_id = mi.id
                 WHERE mi.library_id = ANY($1) AND mi.item_kind = 'podcast_episode' AND mi.client_tab = 'listen'
                   AND lower(btrim(p.show_name)) = lower(btrim($2)) AND {vis}
                 ORDER BY p.published_at DESC NULLS LAST, mi.added_at DESC LIMIT {LIST_LIMIT}"
            );
            let list = items(&state, &auth, &sql, &libraries, show.clone()).await?;
            (show.clone(), list.iter().map(playable).collect())
        }
        CarNode::Playlists => {
            let rows = pl_repo::list_playlists_for_user(state.db.pool(), auth.user.id).await?;
            let children = rows
                .into_iter()
                .take(LIST_LIMIT as usize)
                .map(|p| {
                    folder(
                        CarNode::Playlist(p.id).id(),
                        p.name,
                        p.description,
                        p.cover_artifact_id,
                    )
                })
                .collect();
            ("Playlists".into(), children)
        }
        CarNode::Playlist(playlist_id) => {
            let access =
                pl_repo::playlist_access(state.db.pool(), *playlist_id, auth.user.id).await?;
            let row = if access.can_view() {
                pl_repo::get_playlist(state.db.pool(), *playlist_id).await?
            } else {
                None
            };
            let Some(row) = row else {
                return Err(PrismError::NotFound("playlist not found".into()).into());
            };
            let viewer = Viewer::load(&state, &auth).await?;
            let ids: Vec<Uuid> = if row.kind == "smart" {
                smart_item_ids(&state, &viewer, &row).await?
            } else {
                pl_repo::list_entries(state.db.pool(), row.id)
                    .await?
                    .into_iter()
                    .map(|e| e.item_id)
                    .collect()
            };
            // `summaries` drops what this profile may not see, so a shared playlist with an
            // R-rated track shows a Kids profile everything else.
            let list = summaries(&state, &viewer, &ids).await?;
            let children = list
                .iter()
                .filter(|(_, s)| {
                    matches!(
                        s.item_kind,
                        prism_core::ItemKind::Track
                            | prism_core::ItemKind::Audiobook
                            | prism_core::ItemKind::PodcastEpisode
                    )
                })
                .take(LIST_LIMIT as usize)
                .map(|(_, s)| playable(s))
                .collect();
            (row.name, children)
        }
        CarNode::Downloads => {
            let children = match q.device_id.as_deref().filter(|d| !d.is_empty()) {
                None => Vec::new(),
                Some(device_id) => {
                    let sql = format!(
                        "SELECT DISTINCT ON (mi.id) {ITEM_COLS}
                         FROM offline_device_files f
                         JOIN offline_devices d USING (user_id, device_id)
                         JOIN attached_media_files mf ON mf.id = f.media_file_id
                         JOIN media_items mi ON mi.id = mf.item_id
                         WHERE mi.library_id = ANY($1) AND f.user_id = $5 AND f.device_id = $2
                           AND d.profile_id IS NOT DISTINCT FROM $6
                           AND mi.client_tab = 'listen' AND {vis}
                         ORDER BY mi.id LIMIT {LIST_LIMIT}"
                    );
                    let (rank, unrated) = auth.restrictions(&state).await?.sql_binds();
                    let rows = sqlx::query_as::<_, catalog_repo::MediaItemRow>(&sql)
                        .bind(&libraries)
                        .bind(device_id)
                        .bind(rank)
                        .bind(unrated)
                        .bind(auth.user.id)
                        .bind(scope.profile_id)
                        .fetch_all(state.db.pool())
                        .await
                        .map_err(|e| PrismError::Database(format!("car downloads: {e}")))?;
                    let mut list = enrich_summaries(&state, scope, &rows).await?;
                    list.sort_by_key(|s| s.title.to_lowercase());
                    list.iter().map(playable).collect()
                }
            };
            ("Downloads".into(), children)
        }
    };

    Ok(Json(CarBrowseResponse {
        node: node.id(),
        title,
        children,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn node_ids_round_trip() {
        let id = Uuid::from_u128(42);
        for node in [
            CarNode::Root,
            CarNode::Recent,
            CarNode::Playlists,
            CarNode::Playlist(id),
            CarNode::Albums,
            CarNode::Album(id),
            CarNode::Audiobooks,
            CarNode::Podcasts,
            CarNode::Podcast("Night Shift: Live".into()),
            CarNode::Downloads,
        ] {
            assert_eq!(CarNode::parse(Some(&node.id())), Some(node));
        }
        assert_eq!(CarNode::parse(None), Some(CarNode::Root));
        assert_eq!(CarNode::parse(Some("album:not-a-uuid")), None);
        assert_eq!(CarNode::parse(Some("podcast: ")), None);
        assert_eq!(CarNode::parse(Some("movies")), None);
    }
}
