use axum::body::Body;
use axum::extract::{FromRequestParts, Path, Query, Request, State};
use axum::http::{header, HeaderMap, Method, StatusCode};
use axum::response::Response;
use axum::Json;
use prism_core::{
    ClientTab, DetectedKind, IdentificationState, ItemKind, LibraryAccessLevel, MediaFileRole,
    PrismError, ProcessingState,
};
use prism_db::repos::profiles::{
    self as profiles_repo, rating_predicate, visibility_for_kind, visibility_predicate,
    ContentRestrictions, ProfileScope,
};
use prism_db::repos::{
    catalog as catalog_repo, phase2 as phase2_repo, storage as storage_repo, users as users_repo,
};
use prism_protocol::{
    AudioTrackMetaDto, AudiobookMetaDto, BookCountsDto, ChapterDto, EbookLocatorDto, EbookMetaDto,
    LibraryDto, ListenHomeResponse, MediaFileDto, MediaItemDetailDto, MediaItemSummaryDto,
    PodcastEpisodeMetaDto, ProgressDto, ReadHomeResponse, ServerEvent, TocEntryDto,
    UpdateProgressRequest, WatchHomeResponse,
};
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

use crate::auth::AuthUser;
use crate::error::AppResult;
use crate::relay_client::{RelayFileOffset, MAX_RESPONSE_BODY_BYTES};
use crate::routes::admin::library_dto;
use crate::routes::music_shelves::{browse_libraries, ALBUM_ARTIST_PREDICATE};
use crate::state::WorkerState;

/// 404 (not 403, so restricted titles are not even confirmed to exist) when the caller's active
/// profile / account limits exclude the item.
pub(crate) async fn ensure_item_allowed(
    state: &WorkerState,
    auth: &AuthUser,
    item_id: Uuid,
) -> AppResult<ContentRestrictions> {
    ensure_item_allowed_for_scope(state, auth.scope(state).await?, item_id).await
}

async fn ensure_item_allowed_for_scope(
    state: &WorkerState,
    scope: ProfileScope,
    item_id: Uuid,
) -> AppResult<ContentRestrictions> {
    let restrictions =
        profiles_repo::resolve_restrictions(state.db.pool(), scope.user_id, scope.profile_id)
            .await?;
    if !profiles_repo::item_allowed(state.db.pool(), item_id, &restrictions).await? {
        return Err(PrismError::NotFound("media item not found".into()).into());
    }
    Ok(restrictions)
}

/// Unidentified objects carry no rating, so restricted profiles never see the pending queue.
async fn visible_pending_count<'db>(
    executor: impl sqlx::PgExecutor<'db>,
    restrictions: &ContentRestrictions,
    lib_ids: &[Uuid],
) -> AppResult<i64> {
    if restrictions.is_restricted() {
        return Ok(0);
    }
    Ok(catalog_repo::count_pending_objects_for_libraries(executor, lib_ids).await?)
}

pub(crate) fn parse_item_kind(s: &str) -> ItemKind {
    match s {
        "movie" => ItemKind::Movie,
        "series" => ItemKind::Series,
        "season" => ItemKind::Season,
        "episode" => ItemKind::Episode,
        "artist" => ItemKind::Artist,
        "album" => ItemKind::Album,
        "track" => ItemKind::Track,
        "audiobook" => ItemKind::Audiobook,
        "podcast_show" => ItemKind::PodcastShow,
        "podcast_episode" => ItemKind::PodcastEpisode,
        "ebook" => ItemKind::Ebook,
        "extra" => ItemKind::Extra,
        "unclassified_video" => ItemKind::UnclassifiedVideo,
        "unclassified_audio" => ItemKind::UnclassifiedAudio,
        "unclassified_ebook" => ItemKind::UnclassifiedEbook,
        _ => ItemKind::Unknown,
    }
}

fn parse_client_tab(s: &str) -> ClientTab {
    match s {
        "watch" => ClientTab::Watch,
        "listen" => ClientTab::Listen,
        "read" => ClientTab::Read,
        _ => ClientTab::Pending,
    }
}

fn parse_identification_state(s: &str) -> IdentificationState {
    match s {
        "matched" => IdentificationState::Matched,
        "uncategorized" => IdentificationState::Uncategorized,
        "manual" => IdentificationState::Manual,
        _ => IdentificationState::Pending,
    }
}

pub(crate) fn parse_detected_kind(s: &str) -> DetectedKind {
    match s {
        "video" => DetectedKind::Video,
        "audio" => DetectedKind::Audio,
        "ebook" => DetectedKind::Ebook,
        "subtitle" => DetectedKind::Subtitle,
        "artwork" => DetectedKind::Artwork,
        "sidecar" => DetectedKind::Sidecar,
        "other" => DetectedKind::Other,
        _ => DetectedKind::Unknown,
    }
}

pub(crate) fn parse_processing_state(s: &str) -> ProcessingState {
    match s {
        "probing" => ProcessingState::Probing,
        "identifying" => ProcessingState::Identifying,
        "ready" => ProcessingState::Ready,
        "uncategorized" => ProcessingState::Uncategorized,
        "failed" => ProcessingState::Failed,
        _ => ProcessingState::Discovered,
    }
}

fn parse_media_file_role(s: &str) -> MediaFileRole {
    match s {
        "version" => MediaFileRole::Version,
        "audiobook_part" => MediaFileRole::AudiobookPart,
        "subtitle" => MediaFileRole::Subtitle,
        "artwork" => MediaFileRole::Artwork,
        "sidecar" => MediaFileRole::Sidecar,
        _ => MediaFileRole::Primary,
    }
}

pub fn progress_to_dto(p: &catalog_repo::ProgressRow) -> ProgressDto {
    let ebook_locator = p
        .ebook_locator
        .as_ref()
        .and_then(|v| serde_json::from_value::<EbookLocatorDto>(v.clone()).ok());
    ProgressDto {
        position_ms: p.position_ms,
        percent_complete: p.percent_complete,
        playback_rate: p.playback_rate,
        completed: p.completed,
        play_count: p.play_count,
        selected_audio_stream: p.selected_audio_stream,
        selected_subtitle_stream: p.selected_subtitle_stream,
        ebook_locator,
        last_played_at: Some(p.last_played_at),
        client_updated_at: Some(p.client_updated_at),
        stale: false,
    }
}

pub fn item_row_to_summary(
    row: &catalog_repo::MediaItemRow,
    progress: Option<ProgressDto>,
    season_number: Option<i32>,
    episode_number: Option<i32>,
) -> MediaItemSummaryDto {
    MediaItemSummaryDto {
        id: row.id,
        library_id: row.library_id,
        parent_id: row.parent_id,
        item_kind: parse_item_kind(&row.item_kind),
        client_tab: parse_client_tab(&row.client_tab),
        identification_state: parse_identification_state(&row.identification_state),
        title: row.title.clone(),
        year: row.year,
        overview: row.overview.clone(),
        duration_ms: row.duration_ms,
        rating_community: row.rating_community,
        poster_artifact_id: row.poster_artifact_id,
        backdrop_artifact_id: row.backdrop_artifact_id,
        season_number,
        episode_number,
        author_or_artist: None,
        // An extra says what kind it is ("Trailer", "Featurette").
        subtitle: (row.item_kind == "extra")
            .then(|| {
                row.external_ids
                    .get("extra_label")?
                    .as_str()
                    .map(str::to_owned)
            })
            .flatten(),
        is_video_podcast: None,
        ebook_format: None,
        has_drm: None,
        progress,
        added_at: row.added_at,
    }
}

#[derive(Debug, Deserialize)]
pub struct LibrariesQuery {
    pub browse: Option<String>,
}

const CONTINUE_WATCHING: &str = "NOT pp.completed AND pp.position_ms > 0
    AND mi.client_tab = 'watch'
    AND mi.item_kind IN ('movie', 'episode', 'unclassified_video', 'podcast_episode')";

/// A library belongs to a section if one of its visible titles can appear in that list.
/// The configured library type is only a hint for ingest.
async fn libraries_in_section(
    state: &WorkerState,
    auth: &AuthUser,
    libraries: &[Uuid],
    section: &str,
) -> AppResult<HashSet<Uuid>> {
    let (tab, kinds): (&str, &[&str]) = match section {
        "watch" => ("watch", &["movie", "series", "podcast_episode"]),
        "movies" => ("watch", &["movie"]),
        "shows" => ("watch", &["series"]),
        "video_podcasts" => ("watch", &["podcast_episode"]),
        "listen" => (
            "listen",
            &["album", "track", "audiobook", "podcast_episode"],
        ),
        "albums" | "artists" => ("listen", &["album"]),
        "songs" => ("listen", &["track"]),
        "genres" => ("listen", &["album", "track"]),
        "audiobooks" => ("listen", &["audiobook"]),
        "audio_podcasts" => ("listen", &["podcast_episode"]),
        "read" => ("read", &["ebook"]),
        _ => return Err(PrismError::BadRequest(format!("unknown browse scope {section}")).into()),
    };
    let join = match section {
        "artists" => {
            format!("JOIN music_album_details d ON d.item_id = mi.id AND {ALBUM_ARTIST_PREDICATE}")
        }
        "genres" => "JOIN media_tags t ON t.item_id = mi.id".into(),
        _ => String::new(),
    };
    let visible = if kinds.contains(&"track") {
        visibility_predicate("mi.id", 4)
    } else {
        rating_predicate("mi.id", 4)
    };
    let restrictions = auth.restrictions(state).await?;
    let (rank, unrated) = restrictions.sql_binds();
    // Keep visibility correlated to each candidate. Without the scalar SELECT PostgreSQL
    // can hash effective ratings for the whole catalog before finding the first match.
    let mut sql = format!(
        "SELECT lib.id FROM unnest($1::uuid[]) AS lib(id)
         WHERE EXISTS (
             SELECT 1 FROM media_items mi {join}
             WHERE mi.library_id = lib.id AND mi.client_tab = $2
               AND mi.item_kind = ANY($3) AND (SELECT {visible})
         )"
    );
    // Start from this profile's progress instead of searching every episode in the library.
    if section == "watch" {
        sql.push_str(&format!(
            " UNION SELECT mi.library_id FROM playback_progress pp
              JOIN media_items mi ON mi.id = pp.item_id
              WHERE pp.profile_key = $6 AND mi.library_id = ANY($1)
                AND {CONTINUE_WATCHING} AND (SELECT {visible})"
        ));
    }
    let mut query = sqlx::query_scalar::<_, Uuid>(&sql)
        .bind(libraries)
        .bind(tab)
        .bind(kinds)
        .bind(rank)
        .bind(unrated);
    if section == "watch" {
        query = query.bind(ProfileScope::new(auth.user.id, restrictions.profile_id).key());
    }
    let ids = query
        .fetch_all(state.db.pool())
        .await
        .map_err(|e| PrismError::Database(format!("list libraries in section: {e}")))?;
    Ok(ids.into_iter().collect())
}

pub async fn list_libraries(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Query(q): Query<LibrariesQuery>,
) -> AppResult<Json<Vec<LibraryDto>>> {
    let pool = state.db.pool();
    let libraries = storage_repo::list_all_libraries(pool).await?;
    let mut access: HashMap<_, _> = if auth.user.is_admin || auth.user.is_owner {
        libraries
            .iter()
            .map(|l| (l.id, LibraryAccessLevel::ReadWrite))
            .collect()
    } else {
        users_repo::list_user_library_permissions(pool, auth.user.id)
            .await?
            .into_iter()
            .map(|p| (p.library_id, p.parsed_access_level()))
            .collect()
    };
    if let Some(section) = q.browse {
        let ids: Vec<_> = access.keys().copied().collect();
        let visible = libraries_in_section(&state, &auth, &ids, &section).await?;
        access.retain(|id, _| visible.contains(id));
    }
    let ids: Vec<_> = access.keys().copied().collect();
    let mut sources = HashMap::new();
    for source in storage_repo::list_sources_for_libraries(pool, &ids).await? {
        sources
            .entry(source.library_id)
            .or_insert_with(Vec::new)
            .push(source);
    }
    let out = libraries
        .iter()
        .filter_map(|lib| {
            let level = *access.get(&lib.id)?;
            Some(library_dto(
                lib,
                Some(level),
                sources.remove(&lib.id).unwrap_or_default(),
            ))
        })
        .collect();
    Ok(Json(out))
}

#[derive(Debug, Deserialize)]
pub struct LibraryItemsQuery {
    pub tab: Option<String>,
    pub kind: Option<String>,
}

pub async fn list_library_items(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path(library_id): Path<Uuid>,
    Query(q): Query<LibraryItemsQuery>,
) -> AppResult<Json<Vec<MediaItemSummaryDto>>> {
    let scope = auth.scope(&state).await?;
    if !users_repo::check_library_access(state.db.pool(), &auth.user, library_id, false).await? {
        return Err(PrismError::Forbidden("no access to library".into()).into());
    }
    let restrictions = auth.restrictions(&state).await?;
    let rows = catalog_repo::list_items_for_library(
        state.db.pool(),
        library_id,
        q.tab.as_deref(),
        q.kind.as_deref(),
        &restrictions,
    )
    .await?;
    Ok(Json(enrich_summaries(&state, scope, &rows).await?))
}

#[derive(Debug, Deserialize)]
pub struct WatchHomeQuery {
    pub library_id: Option<Uuid>,
}

pub async fn watch_home(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Query(q): Query<WatchHomeQuery>,
) -> AppResult<Json<WatchHomeResponse>> {
    let scope = auth.scope(&state).await?;
    let mut lib_ids = state.accessible_library_ids(&auth.user).await?;
    if let Some(filter_id) = q.library_id {
        if !lib_ids.contains(&filter_id) {
            return Err(PrismError::Forbidden("no access to requested library".into()).into());
        }
        lib_ids = vec![filter_id];
    }

    let restrictions = auth.restrictions(&state).await?;
    let (rank, unrated) = restrictions.sql_binds();
    let pending_count = visible_pending_count(state.db.pool(), &restrictions, &lib_ids).await?;

    if lib_ids.is_empty() {
        return Ok(Json(WatchHomeResponse {
            featured: None,
            continue_watching: vec![],
            up_next: vec![],
            recent_movies: vec![],
            recent_series: vec![],
            recent_video_podcasts: vec![],
            pending_count,
            collections: vec![],
        }));
    }

    let recent_movies_rows = sqlx::query_as::<_, catalog_repo::MediaItemRow>(&format!(
        r#"
        SELECT id, library_id, parent_id, item_kind, client_tab, identification_state,
               title, sort_title, original_title, overview, release_date, year, duration_ms,
               rating_community, content_rating, external_ids, poster_artifact_id,
               backdrop_artifact_id, trickplay_vtt_artifact_id, trickplay_sprite_artifact_id,
               metadata_locked, added_at, updated_at
        FROM media_items
        WHERE library_id = ANY($1) AND item_kind = 'movie' AND {vis}
        ORDER BY added_at DESC
        LIMIT 30
        "#,
        vis = rating_predicate("media_items.id", 2)
    ))
    .bind(&lib_ids)
    .bind(rank)
    .bind(unrated)
    .fetch_all(state.db.pool())
    .await
    .map_err(|e| PrismError::Database(format!("watch_home movies failed: {e}")))?;

    let recent_series_rows = sqlx::query_as::<_, catalog_repo::MediaItemRow>(&format!(
        r#"
        SELECT id, library_id, parent_id, item_kind, client_tab, identification_state,
               title, sort_title, original_title, overview, release_date, year, duration_ms,
               rating_community, content_rating, external_ids, poster_artifact_id,
               backdrop_artifact_id, trickplay_vtt_artifact_id, trickplay_sprite_artifact_id,
               metadata_locked, added_at, updated_at
        FROM media_items
        WHERE library_id = ANY($1) AND item_kind = 'series' AND {vis}
        ORDER BY added_at DESC
        LIMIT 30
        "#,
        vis = rating_predicate("media_items.id", 2)
    ))
    .bind(&lib_ids)
    .bind(rank)
    .bind(unrated)
    .fetch_all(state.db.pool())
    .await
    .map_err(|e| PrismError::Database(format!("watch_home series failed: {e}")))?;

    let mut continue_rows = sqlx::query_as::<_, catalog_repo::MediaItemRow>(&format!(
        r#"
        SELECT mi.id, mi.library_id, mi.parent_id, mi.item_kind, mi.client_tab, mi.identification_state,
               mi.title, mi.sort_title, mi.original_title, mi.overview, mi.release_date, mi.year, mi.duration_ms,
               mi.rating_community, mi.content_rating, mi.external_ids, mi.poster_artifact_id,
               mi.backdrop_artifact_id, mi.trickplay_vtt_artifact_id, mi.trickplay_sprite_artifact_id,
               mi.metadata_locked, mi.added_at, mi.updated_at
        FROM playback_progress pp
        JOIN media_items mi ON mi.id = pp.item_id
        WHERE pp.profile_key = $1
          AND mi.library_id = ANY($2)
          AND {CONTINUE_WATCHING}
          AND {vis}
        ORDER BY pp.last_played_at DESC
        LIMIT 20
        "#,
        vis = rating_predicate("mi.id", 3)
    ))
    .bind(scope.key())
    .bind(&lib_ids)
    .bind(rank)
    .bind(unrated)
    .fetch_all(state.db.pool())
    .await
    .map_err(|e| PrismError::Database(format!("watch_home continue failed: {e}")))?;

    let recent_series: Vec<MediaItemSummaryDto> = recent_series_rows
        .iter()
        .map(|r| item_row_to_summary(r, None, None, None))
        .collect();

    let recent_video_podcast_rows = sqlx::query_as::<_, catalog_repo::MediaItemRow>(&format!(
        r#"
        SELECT id, library_id, parent_id, item_kind, client_tab, identification_state,
               title, sort_title, original_title, overview, release_date, year, duration_ms,
               rating_community, content_rating, external_ids, poster_artifact_id,
               backdrop_artifact_id, trickplay_vtt_artifact_id, trickplay_sprite_artifact_id,
               metadata_locked, added_at, updated_at
        FROM media_items
        WHERE library_id = ANY($1) AND item_kind = 'podcast_episode' AND client_tab = 'watch' AND {vis}
        ORDER BY added_at DESC
        LIMIT 30
        "#,
        vis = rating_predicate("media_items.id", 2)
    ))
    .bind(&lib_ids)
    .bind(rank)
    .bind(unrated)
    .fetch_all(state.db.pool())
    .await
    .map_err(|e| PrismError::Database(format!("watch_home video podcasts failed: {e}")))?;

    let up_next_rows =
        catalog_repo::list_up_next(state.db.pool(), scope, &lib_ids, &restrictions, 20).await?;

    // A movie may appear on both shelves. Read the same profile progress once for both.
    let up_next_start = continue_rows.len();
    continue_rows.extend(up_next_rows);
    let movie_start = continue_rows.len();
    continue_rows.extend(recent_movies_rows);
    let podcast_start = continue_rows.len();
    continue_rows.extend(recent_video_podcast_rows);
    let mut continue_watching = enrich_summaries(&state, scope, &continue_rows).await?;
    let recent_video_podcasts = continue_watching.split_off(podcast_start);
    let recent_movies = continue_watching.split_off(movie_start);
    // An episode's own title doesn't say which show it is from.
    let episode_ids: Vec<Uuid> = continue_watching.iter().map(|i| i.id).collect();
    let mut shows: std::collections::HashMap<Uuid, String> =
        catalog_repo::list_show_titles(state.db.pool(), &episode_ids, &restrictions)
            .await?
            .into_iter()
            .collect();
    for episode in &mut continue_watching {
        episode.subtitle = shows.remove(&episode.id).or(episode.subtitle.take());
    }
    let up_next = continue_watching.split_off(up_next_start);

    let collections =
        crate::routes::collections::visible_collections(&state, &auth, &lib_ids, false).await?;

    let featured = recent_movies
        .first()
        .cloned()
        .or_else(|| recent_series.first().cloned())
        .or_else(|| recent_video_podcasts.first().cloned());

    Ok(Json(WatchHomeResponse {
        featured,
        continue_watching,
        up_next,
        recent_movies,
        recent_series,
        recent_video_podcasts,
        pending_count,
        collections,
    }))
}

pub(crate) async fn enrich_summary(
    state: &WorkerState,
    scope: ProfileScope,
    row: &catalog_repo::MediaItemRow,
) -> AppResult<MediaItemSummaryDto> {
    let mut out = enrich_summaries(state, scope, std::slice::from_ref(row)).await?;
    Ok(out.remove(0))
}

/// Summaries with progress, the Listen/Read fields (artist, author, show, format) and season and
/// episode numbers, for a whole list in two queries whatever its length. The output keeps the
/// input order.
pub(crate) async fn enrich_summaries(
    state: &WorkerState,
    scope: ProfileScope,
    rows: &[catalog_repo::MediaItemRow],
) -> AppResult<Vec<MediaItemSummaryDto>> {
    if rows.is_empty() {
        return Ok(Vec::new());
    }
    let ids: Vec<Uuid> = rows.iter().map(|r| r.id).collect();
    let (progress, details) = tokio::try_join!(
        catalog_repo::list_progress_for_items(state.db.pool(), scope, &ids),
        phase2_repo::list_summary_details(state.db.pool(), &ids),
    )?;
    // The same item can sit in two shelves of one batch, so look up rather than take.
    let progress: std::collections::HashMap<Uuid, ProgressDto> = progress
        .iter()
        .map(|p| (p.item_id, progress_to_dto(p)))
        .collect();
    let details: std::collections::HashMap<Uuid, phase2_repo::SummaryDetailsRow> =
        details.into_iter().map(|d| (d.item_id, d)).collect();
    Ok(rows
        .iter()
        .map(|row| {
            let mut dto = item_row_to_summary(row, progress.get(&row.id).cloned(), None, None);
            // A detail row only counts for its own kind, as the per-kind lookups did.
            if let Some(d) = details.get(&row.id).filter(|d| d.kind == row.item_kind) {
                apply_summary_details(&mut dto, d.clone());
            }
            dto
        })
        .collect())
}

fn apply_summary_details(dto: &mut MediaItemSummaryDto, d: phase2_repo::SummaryDetailsRow) {
    match d.kind.as_str() {
        "album" => dto.author_or_artist = d.artist,
        "track" => {
            dto.author_or_artist = d.artist.or(d.artist_fallback);
            dto.subtitle = d.subtitle;
            dto.episode_number = d.episode_number;
            dto.season_number = d.season_number;
        }
        "audiobook" => {
            dto.author_or_artist = d.artist;
            dto.subtitle = d.subtitle;
        }
        "podcast_episode" => {
            dto.author_or_artist = d.artist;
            dto.is_video_podcast = d.is_video;
            dto.season_number = d.season_number;
            dto.episode_number = d.episode_number;
        }
        "ebook" => {
            dto.author_or_artist = d.artist;
            dto.subtitle = d.subtitle;
            dto.ebook_format = d.ebook_format;
            dto.has_drm = d.has_drm;
        }
        "season" => dto.season_number = d.season_number,
        "episode" => {
            dto.season_number = d.season_number;
            dto.episode_number = d.episode_number;
        }
        _ => {}
    }
}

pub async fn listen_home(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Query(q): Query<WatchHomeQuery>,
) -> AppResult<Json<ListenHomeResponse>> {
    let scope = auth.scope(&state).await?;
    let mut lib_ids = state.accessible_library_ids(&auth.user).await?;
    if let Some(filter_id) = q.library_id {
        if !lib_ids.contains(&filter_id) {
            return Err(PrismError::Forbidden("no access to requested library".into()).into());
        }
        lib_ids = vec![filter_id];
    }

    let restrictions = auth.restrictions(&state).await?;
    let (rank, unrated) = restrictions.sql_binds();
    if lib_ids.is_empty() {
        return Ok(Json(ListenHomeResponse {
            continue_listening: vec![],
            recent_albums: vec![],
            recent_tracks: vec![],
            recent_audiobooks: vec![],
            recent_audio_podcasts: vec![],
            pending_count: 0,
            recent_playlists: crate::routes::music_shelves::recent_playlists(&state, &auth).await?,
            artists: vec![],
        }));
    }

    let mut snapshot = state
        .db
        .pool()
        .begin_with("BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .await
        .map_err(|error| PrismError::Database(format!("start Listen snapshot: {error}")))?;
    let pending_count = visible_pending_count(&mut *snapshot, &restrictions, &lib_ids).await?;
    let continue_rows = sqlx::query_as::<_, catalog_repo::MediaItemRow>(&format!(
        r#"
        WITH ranked AS (
            SELECT pp.item_id, pp.last_played_at,
                   ROW_NUMBER() OVER (PARTITION BY mi.item_kind ORDER BY pp.last_played_at DESC, mi.id) AS position
            FROM playback_progress pp
            JOIN media_items mi ON mi.id = pp.item_id
            WHERE pp.profile_key = $1
              AND mi.library_id = ANY($2)
              AND pp.completed = FALSE
              AND pp.position_ms > 0
              AND mi.client_tab = 'listen'
              AND {vis}
        )
        SELECT mi.id, mi.library_id, mi.parent_id, mi.item_kind, mi.client_tab, mi.identification_state,
               mi.title, mi.sort_title, mi.original_title, mi.overview, mi.release_date, mi.year, mi.duration_ms,
               mi.rating_community, mi.content_rating, mi.external_ids, mi.poster_artifact_id,
               mi.backdrop_artifact_id, mi.trickplay_vtt_artifact_id, mi.trickplay_sprite_artifact_id,
               mi.metadata_locked, mi.added_at, mi.updated_at
        FROM ranked
        JOIN media_items mi ON mi.id = ranked.item_id
        WHERE ranked.position <= 20
        ORDER BY ranked.last_played_at DESC, mi.id
        "#,
        vis = visibility_predicate("mi.id", 3)
    ))
    .bind(scope.key())
    .bind(&lib_ids)
    .bind(rank)
    .bind(unrated)
    .fetch_all(&mut *snapshot)
    .await
    .map_err(|e| PrismError::Database(format!("listen_home continue failed: {e}")))?;

    let album_rows = fetch_tab_items(
        &mut *snapshot,
        &lib_ids,
        &TabItems::newest("listen", "album", 40),
        &restrictions,
    )
    .await?;
    let track_rows = fetch_tab_items(
        &mut *snapshot,
        &lib_ids,
        &TabItems::newest("listen", "track", 60),
        &restrictions,
    )
    .await?;
    let audiobook_rows = fetch_tab_items(
        &mut *snapshot,
        &lib_ids,
        &TabItems::newest("listen", "audiobook", 40),
        &restrictions,
    )
    .await?;
    let podcast_rows = fetch_tab_items(
        &mut *snapshot,
        &lib_ids,
        &TabItems::newest("listen", "podcast_episode", 40),
        &restrictions,
    )
    .await?;

    let artists =
        crate::routes::music_shelves::artists(&mut *snapshot, &lib_ids, &restrictions).await?;
    snapshot
        .commit()
        .await
        .map_err(|error| PrismError::Database(format!("finish Listen snapshot: {error}")))?;

    // One enrichment pass over every shelf, then split back by shelf length.
    let shelves = [
        &continue_rows,
        &album_rows,
        &track_rows,
        &audiobook_rows,
        &podcast_rows,
    ];
    let all: Vec<catalog_repo::MediaItemRow> = shelves
        .iter()
        .flat_map(|rows| rows.iter().cloned())
        .collect();
    let mut all = enrich_summaries(&state, scope, &all).await?.into_iter();
    let mut take = |n: usize| -> Vec<MediaItemSummaryDto> { all.by_ref().take(n).collect() };
    let continue_listening = take(continue_rows.len());
    let recent_albums = take(album_rows.len());
    let recent_tracks = take(track_rows.len());
    let recent_audiobooks = take(audiobook_rows.len());
    let recent_audio_podcasts = take(podcast_rows.len());

    Ok(Json(ListenHomeResponse {
        continue_listening,
        recent_albums,
        recent_tracks,
        recent_audiobooks,
        recent_audio_podcasts,
        pending_count,
        recent_playlists: crate::routes::music_shelves::recent_playlists(&state, &auth).await?,
        artists,
    }))
}

pub async fn read_home(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Query(q): Query<WatchHomeQuery>,
) -> AppResult<Json<ReadHomeResponse>> {
    let scope = auth.scope(&state).await?;
    let mut lib_ids = state.accessible_library_ids(&auth.user).await?;
    if let Some(filter_id) = q.library_id {
        if !lib_ids.contains(&filter_id) {
            return Err(PrismError::Forbidden("no access to requested library".into()).into());
        }
        lib_ids = vec![filter_id];
    }

    let restrictions = auth.restrictions(&state).await?;
    let pending_count = visible_pending_count(state.db.pool(), &restrictions, &lib_ids).await?;
    if lib_ids.is_empty() {
        return Ok(Json(ReadHomeResponse {
            currently_reading: vec![],
            recent_epubs: vec![],
            recent_pdfs: vec![],
            all_books: vec![],
            pending_count,
            book_counts: BookCountsDto::default(),
        }));
    }

    let newest = TabItems::newest("read", "ebook", 100);
    let (book_rows, reading_rows, book_counts) = tokio::try_join!(
        fetch_tab_items(state.db.pool(), &lib_ids, &newest, &restrictions),
        fetch_reading(state.db.pool(), scope, &lib_ids, &restrictions),
        count_books(state.db.pool(), &lib_ids, &restrictions),
    )?;
    let mut rows = book_rows;
    let newest = rows.len();
    rows.extend(reading_rows);
    let mut all_books = enrich_summaries(&state, scope, &rows).await?;
    let currently_reading = all_books.split_off(newest);
    let of_format = |format: &str| -> Vec<MediaItemSummaryDto> {
        all_books
            .iter()
            .filter(|b| b.ebook_format.as_deref() == Some(format))
            .cloned()
            .collect()
    };

    Ok(Json(ReadHomeResponse {
        currently_reading,
        recent_epubs: of_format("epub"),
        recent_pdfs: of_format("pdf"),
        all_books,
        pending_count,
        book_counts,
    }))
}

/// The books the profile is part way through, most recently read first. Opening a book at its
/// first page is a place too.
async fn fetch_reading(
    pool: &sqlx::PgPool,
    scope: ProfileScope,
    lib_ids: &[Uuid],
    restrictions: &ContentRestrictions,
) -> AppResult<Vec<catalog_repo::MediaItemRow>> {
    let (rank, unrated) = restrictions.sql_binds();
    let rows = sqlx::query_as::<_, catalog_repo::MediaItemRow>(&format!(
        r#"
        SELECT mi.id, mi.library_id, mi.parent_id, mi.item_kind, mi.client_tab, mi.identification_state,
               mi.title, mi.sort_title, mi.original_title, mi.overview, mi.release_date, mi.year, mi.duration_ms,
               mi.rating_community, mi.content_rating, mi.external_ids, mi.poster_artifact_id,
               mi.backdrop_artifact_id, mi.trickplay_vtt_artifact_id, mi.trickplay_sprite_artifact_id,
               mi.metadata_locked, mi.added_at, mi.updated_at
        FROM playback_progress pp
        JOIN media_items mi ON mi.id = pp.item_id
        WHERE pp.profile_key = $1
          AND mi.library_id = ANY($2)
          AND mi.client_tab = 'read' AND mi.item_kind = 'ebook'
          AND NOT pp.completed
          AND (pp.percent_complete > 0 OR jsonb_typeof(pp.ebook_locator) = 'object')
          AND {vis}
        ORDER BY pp.last_played_at DESC, mi.id
        LIMIT 100
        "#,
        vis = rating_predicate("mi.id", 3)
    ))
    .bind(scope.key())
    .bind(lib_ids)
    .bind(rank)
    .bind(unrated)
    .fetch_all(pool)
    .await
    .map_err(|e| PrismError::Database(format!("read_home reading failed: {e}")))?;
    Ok(rows)
}

/// File formats Read calls comics.
const COMIC_FORMATS: [&str; 3] = ["cbz", "cbr", "cb7"];

async fn count_books(
    pool: &sqlx::PgPool,
    lib_ids: &[Uuid],
    restrictions: &ContentRestrictions,
) -> AppResult<BookCountsDto> {
    let (rank, unrated) = restrictions.sql_binds();
    let (all, epub, pdf, comic) = sqlx::query_as(&format!(
        "SELECT COUNT(*), COUNT(*) FILTER (WHERE d.format = 'epub'),
                COUNT(*) FILTER (WHERE d.format = 'pdf'), COUNT(*) FILTER (WHERE d.format = ANY($2))
         FROM media_items mi LEFT JOIN ebook_details d ON d.item_id = mi.id
         WHERE mi.library_id = ANY($1) AND mi.client_tab = 'read' AND mi.item_kind = 'ebook' AND {}",
        rating_predicate("mi.id", 3)
    ))
    .bind(lib_ids)
    .bind(COMIC_FORMATS)
    .bind(rank)
    .bind(unrated)
    .fetch_one(pool)
    .await
    .map_err(|e| PrismError::Database(format!("count books: {e}")))?;
    Ok(BookCountsDto {
        all,
        epub,
        pdf,
        comic,
    })
}

#[derive(Debug, Deserialize)]
pub struct WatchItemsQuery {
    /// `series` or `podcast_episode`.
    pub kind: String,
    pub library_id: Option<Uuid>,
    pub offset: Option<i64>,
    pub limit: Option<i64>,
}

/// `GET /api/v1/watch/items?kind=…`: every show or video podcast episode, newest first, a page at
/// a time. Movies have their own list (`/watch/movies`), sorted and filtered.
pub async fn watch_items(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Query(q): Query<WatchItemsQuery>,
) -> AppResult<Json<Vec<MediaItemSummaryDto>>> {
    if !["series", "podcast_episode"].contains(&q.kind.as_str()) {
        return Err(PrismError::BadRequest(format!("unknown kind {}", q.kind)).into());
    }
    let list = TabItems::newest("watch", &q.kind, MAX_PAGE).page(q.offset, q.limit);
    list_tab_items(&state, &auth, q.library_id, &list).await
}

#[derive(Debug, Deserialize)]
pub struct ReadItemsQuery {
    /// `epub`, `pdf` or `comic`; every book without it.
    pub format: Option<String>,
    pub library_id: Option<Uuid>,
    pub offset: Option<i64>,
    pub limit: Option<i64>,
}

/// `GET /api/v1/read/items`: every book, or those of one format, newest first, a page at a time.
pub async fn read_items(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Query(q): Query<ReadItemsQuery>,
) -> AppResult<Json<Vec<MediaItemSummaryDto>>> {
    let formats: Option<&[&str]> = match q.format.as_deref() {
        None => None,
        Some("epub") => Some(&["epub"]),
        Some("pdf") => Some(&["pdf"]),
        Some("comic") => Some(&COMIC_FORMATS),
        Some(other) => return Err(PrismError::BadRequest(format!("unknown format {other}")).into()),
    };
    let list = TabItems {
        formats,
        ..TabItems::newest("read", "ebook", MAX_PAGE).page(q.offset, q.limit)
    };
    list_tab_items(&state, &auth, q.library_id, &list).await
}

/// The most entries a list returns at once, and what it returns without a `limit`.
pub(crate) const MAX_PAGE: i64 = 1000;

/// `offset` and `limit` as a list's query gave them, within bounds.
pub(crate) fn page_bounds(offset: Option<i64>, limit: Option<i64>) -> (i64, i64) {
    (
        offset.unwrap_or(0).max(0),
        limit.unwrap_or(MAX_PAGE).clamp(1, MAX_PAGE),
    )
}

/// Which of a tab's items of one kind a list wants.
#[derive(Debug, Clone, Copy)]
pub(crate) struct TabItems<'a> {
    pub tab: &'a str,
    pub kind: &'a str,
    /// Only items tagged with this genre.
    pub genre: Option<&'a str>,
    /// Only books in these file formats.
    pub formats: Option<&'a [&'a str]>,
    /// By title rather than newest first.
    pub by_title: bool,
    /// One page of several: ties go by id, so none repeats or skips a title. A shelf has only the
    /// one, and stops at its last row however many titles a scan added in the same moment.
    pub paged: bool,
    pub offset: i64,
    pub limit: i64,
}

impl<'a> TabItems<'a> {
    pub(crate) fn newest(tab: &'a str, kind: &'a str, limit: i64) -> Self {
        Self {
            tab,
            kind,
            genre: None,
            formats: None,
            by_title: false,
            paged: false,
            offset: 0,
            limit,
        }
    }

    pub(crate) fn page(self, offset: Option<i64>, limit: Option<i64>) -> Self {
        let (offset, limit) = page_bounds(offset, limit);
        Self {
            paged: true,
            offset,
            limit,
            ..self
        }
    }
}

/// One page of a tab's list for the caller, from all their libraries or the `library` asked for.
pub(crate) async fn list_tab_items(
    state: &WorkerState,
    auth: &AuthUser,
    library: Option<Uuid>,
    list: &TabItems<'_>,
) -> AppResult<Json<Vec<MediaItemSummaryDto>>> {
    let scope = auth.scope(state).await?;
    let libraries = browse_libraries(state, auth, library).await?;
    let restrictions = auth.restrictions(state).await?;
    let rows = fetch_tab_items(state.db.pool(), &libraries, list, &restrictions).await?;
    Ok(Json(enrich_summaries(state, scope, &rows).await?))
}

async fn fetch_tab_items<'db>(
    executor: impl sqlx::PgExecutor<'db>,
    lib_ids: &[Uuid],
    list: &TabItems<'_>,
    restrictions: &ContentRestrictions,
) -> AppResult<Vec<catalog_repo::MediaItemRow>> {
    let (rank, unrated) = restrictions.sql_binds();
    let order = match (list.by_title, list.paged) {
        (true, _) => "lower(COALESCE(mi.sort_title, mi.title)), mi.added_at DESC, mi.id",
        (false, true) => "mi.added_at DESC, mi.id",
        (false, false) => "mi.added_at DESC",
    };
    let rows = sqlx::query_as::<_, catalog_repo::MediaItemRow>(&format!(
        r#"
        SELECT mi.id, mi.library_id, mi.parent_id, mi.item_kind, mi.client_tab, mi.identification_state,
               mi.title, mi.sort_title, mi.original_title, mi.overview, mi.release_date, mi.year, mi.duration_ms,
               mi.rating_community, mi.content_rating, mi.external_ids, mi.poster_artifact_id,
               mi.backdrop_artifact_id, mi.trickplay_vtt_artifact_id, mi.trickplay_sprite_artifact_id,
               mi.metadata_locked, mi.added_at, mi.updated_at
        FROM media_items mi
        WHERE mi.library_id = ANY($1) AND mi.client_tab = $2 AND mi.item_kind = $3
          AND ($4::text IS NULL OR EXISTS (
               SELECT 1 FROM media_tags t JOIN genres g ON g.id = t.genre_id
               WHERE t.item_id = mi.id AND lower(g.name) = lower($4)))
          AND ($5::text[] IS NULL OR EXISTS (
               SELECT 1 FROM ebook_details d WHERE d.item_id = mi.id AND d.format = ANY($5)))
          AND {vis}
        ORDER BY {order}
        LIMIT $6 OFFSET $7
        "#,
        vis = visibility_for_kind("mi.id", 8, Some(list.kind))
    ))
    .bind(lib_ids)
    .bind(list.tab)
    .bind(list.kind)
    .bind(list.genre)
    .bind(list.formats)
    .bind(list.limit)
    .bind(list.offset)
    .bind(rank)
    .bind(unrated)
    .fetch_all(executor)
    .await
    .map_err(|e| PrismError::Database(format!("fetch_tab_items failed: {e}")))?;
    Ok(rows)
}

#[derive(Debug, Deserialize)]
pub struct SearchQuery {
    pub q: String,
    pub tab: Option<String>,
}

pub async fn search(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Query(query): Query<SearchQuery>,
) -> AppResult<Json<Vec<MediaItemSummaryDto>>> {
    let scope = auth.scope(&state).await?;
    let lib_ids = state.accessible_library_ids(&auth.user).await?;
    let restrictions = auth.restrictions(&state).await?;
    let found = catalog_repo::search_items(
        state.db.pool(),
        &lib_ids,
        &query.q,
        query.tab.as_deref(),
        &restrictions,
    )
    .await?;
    let (rows, shows): (Vec<_>, Vec<_>) = found
        .into_iter()
        .map(|hit| (hit.item, hit.show_title))
        .unzip();
    let mut items = enrich_summaries(&state, scope, &rows).await?;
    for (item, show) in items.iter_mut().zip(shows) {
        // An episode's own title rarely says which show it belongs to.
        item.subtitle = show.or(item.subtitle.take());
    }
    Ok(Json(items))
}

pub async fn get_item_detail(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path(item_id): Path<Uuid>,
) -> AppResult<Json<MediaItemDetailDto>> {
    let scope = auth.scope(&state).await?;
    let row = catalog_repo::get_media_item(state.db.pool(), item_id)
        .await?
        .ok_or_else(|| PrismError::NotFound("media item not found".into()))?;
    if !users_repo::check_library_access(state.db.pool(), &auth.user, row.library_id, false).await?
    {
        return Err(PrismError::Forbidden("no access to library".into()).into());
    }
    let restrictions = ensure_item_allowed(&state, &auth, item_id).await?;
    let prog = catalog_repo::get_progress(state.db.pool(), scope, item_id)
        .await?
        .map(|p| progress_to_dto(&p));
    let files = catalog_repo::list_media_files_for_item(state.db.pool(), item_id).await?;
    let (rank, unrated) = restrictions.sql_binds();
    let child_count: i64 = sqlx::query_scalar(&format!(
        "SELECT COUNT(*) FROM media_items WHERE parent_id = $1 AND item_kind <> 'extra' AND {}",
        visibility_predicate("media_items.id", 2)
    ))
    .bind(item_id)
    .bind(rank)
    .bind(unrated)
    .fetch_one(state.db.pool())
    .await
    .map_err(|e| PrismError::Database(format!("count children failed: {e}")))?;

    let genres: Vec<String> = sqlx::query_scalar(
        "SELECT g.name FROM genres g JOIN media_tags mt ON mt.genre_id = g.id WHERE mt.item_id = $1 ORDER BY g.name ASC",
    )
    .bind(item_id)
    .fetch_all(state.db.pool())
    .await
    .map_err(|e| PrismError::Database(format!("load genres failed: {e}")))?;

    let chapters: Vec<ChapterDto> = phase2_repo::list_media_chapters(state.db.pool(), item_id)
        .await?
        .into_iter()
        .map(|c| ChapterDto {
            id: c.id,
            chapter_index: c.chapter_index,
            title: c.title,
            start_ms: c.start_ms,
            end_ms: c.end_ms,
            media_file_id: c.media_file_id,
            file_offset_ms: c.file_offset_ms,
        })
        .collect();

    let track_meta = phase2_repo::get_music_track_details(state.db.pool(), item_id)
        .await?
        .map(|t| AudioTrackMetaDto {
            artist_name: t.artist_name,
            album_artist: t.album_artist,
            album_name: t.album_name,
            track_number: t.track_number,
            disc_number: t.disc_number,
            replaygain_track_db: t.replaygain_track_db,
            replaygain_album_db: t.replaygain_album_db,
            lyrics_text: t.lyrics_text,
            lyrics_lrc: t.lyrics_lrc,
            sample_rate: t.sample_rate,
            bit_depth: t.bit_depth,
            channels: t.channels,
            lyrics_source: t.lyrics_source,
        });

    let audiobook_meta = phase2_repo::get_audiobook_details(state.db.pool(), item_id)
        .await?
        .map(|a| AudiobookMetaDto {
            author: a.author,
            narrator: a.narrator,
            series_name: a.series_name,
            series_index: a.series_index,
            publisher: a.publisher,
            isbn: a.isbn,
            asin: a.asin,
            abridged: a.abridged,
            total_chapters: a.total_chapters,
            default_playback_rate: a.default_playback_rate,
        });

    let podcast_meta = phase2_repo::get_podcast_episode_details(state.db.pool(), item_id)
        .await?
        .map(|p| PodcastEpisodeMetaDto {
            show_name: p.show_name,
            episode_number: p.episode_number,
            season_number: p.season_number,
            published_at: p.published_at,
            is_video: p.is_video,
            show_notes: p.show_notes,
        });

    let ebook_meta = phase2_repo::get_ebook_details(state.db.pool(), item_id)
        .await?
        .map(|e| EbookMetaDto {
            format: e.format,
            author: e.author,
            series_name: e.series_name,
            series_index: e.series_index,
            publisher: e.publisher,
            isbn: e.isbn,
            language: e.language,
            page_count: e.page_count,
            spine_count: e.spine_count,
            has_drm: e.has_drm,
            toc: serde_json::from_value::<Vec<TocEntryDto>>(e.toc).unwrap_or_default(),
        });

    let restrictions = auth.restrictions(&state).await?;
    let extra_rows =
        catalog_repo::list_extra_items(state.db.pool(), item_id, &restrictions).await?;
    let extras = enrich_summaries(&state, scope, &extra_rows).await?;
    let next_episode = if row.item_kind == "series" {
        match catalog_repo::next_episode(state.db.pool(), scope, item_id, &restrictions).await? {
            Some(episode) => Some(enrich_summary(&state, scope, &episode).await?),
            None => None,
        }
    } else {
        None
    };

    let mut summary = item_row_to_summary(&row, prog, None, None);
    if let Some(ref t) = track_meta {
        summary.author_or_artist = t.artist_name.clone().or_else(|| t.album_artist.clone());
        summary.subtitle = t.album_name.clone();
    } else if let Some(ref a) = audiobook_meta {
        summary.author_or_artist = a.author.clone();
        summary.subtitle = a.narrator.clone();
    } else if let Some(ref p) = podcast_meta {
        summary.author_or_artist = p.show_name.clone();
        summary.is_video_podcast = Some(p.is_video);
    } else if let Some(ref e) = ebook_meta {
        summary.author_or_artist = e.author.clone();
        summary.ebook_format = Some(e.format.clone());
        summary.has_drm = Some(e.has_drm);
    } else if row.item_kind == "album" {
        if let Some(a) = phase2_repo::get_music_album_details(state.db.pool(), row.id).await? {
            summary.author_or_artist = Some(a.artist_name);
        }
    }

    Ok(Json(MediaItemDetailDto {
        summary,
        original_title: row.original_title,
        release_date: row.release_date,
        content_rating: row.content_rating,
        external_ids: row.external_ids,
        genres,
        people: vec![],
        files: files
            .into_iter()
            .map(|f| MediaFileDto {
                id: f.id,
                source_object_id: f.source_object_id,
                source_id: f.source_id,
                relative_path: f.relative_path,
                filename: f.filename,
                role: parse_media_file_role(&f.role),
                version_label: f.version_label,
                size_bytes: f.size_bytes,
                is_encrypted_s3: f.is_encrypted_s3,
                container: f.container,
                video_codec: f.video_codec,
                audio_codec: f.audio_codec,
                audio_streams: prism_media::probe::audio_streams(&f.probe_data),
                width: f.width,
                height: f.height,
                hdr_format: f.hdr_format,
                bitrate_bps: f.bitrate_bps,
                language: f.language,
                is_default: f.is_default,
                is_forced: f.is_forced,
            })
            .collect(),
        trickplay_vtt_artifact_id: row.trickplay_vtt_artifact_id,
        trickplay_sprite_artifact_id: row.trickplay_sprite_artifact_id,
        child_count,
        chapters,
        track_meta,
        audiobook_meta,
        podcast_meta,
        ebook_meta,
        extras,
        next_episode,
        metadata_locked: row.metadata_locked,
    }))
}

pub async fn get_item_children(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path(item_id): Path<Uuid>,
) -> AppResult<Json<Vec<MediaItemSummaryDto>>> {
    let scope = auth.scope(&state).await?;
    let parent = catalog_repo::get_media_item(state.db.pool(), item_id)
        .await?
        .ok_or_else(|| PrismError::NotFound("item not found".into()))?;
    if !users_repo::check_library_access(state.db.pool(), &auth.user, parent.library_id, false)
        .await?
    {
        return Err(PrismError::Forbidden("no access to library".into()).into());
    }
    let restrictions = ensure_item_allowed(&state, &auth, item_id).await?;
    let children =
        catalog_repo::list_children_items(state.db.pool(), item_id, &restrictions).await?;
    // Album tracks and other Listen/Read children carry their artist, author or show; seasons and
    // episodes carry their numbers.
    let out = enrich_summaries(&state, scope, &children).await?;
    Ok(Json(out))
}

/// The aired episodes a show or season doesn't have, from the provider's episode lists.
pub async fn get_missing_episodes(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path(item_id): Path<Uuid>,
) -> AppResult<Json<Vec<prism_protocol::MissingEpisodeDto>>> {
    let item = catalog_repo::get_media_item(state.db.pool(), item_id)
        .await?
        .ok_or_else(|| PrismError::NotFound("item not found".into()))?;
    if !users_repo::check_library_access(state.db.pool(), &auth.user, item.library_id, false)
        .await?
    {
        return Err(PrismError::Forbidden("no access to library".into()).into());
    }
    ensure_item_allowed(&state, &auth, item_id).await?;
    Ok(Json(
        crate::identifier::missing_episodes(&state, item_id).await?,
    ))
}

/// Spoken word is finished with this much left: enough for the closing credits, too little to lose
/// a place in the story.
const SPOKEN_END_MS: i64 = 60_000;

/// How far through `item` a player is, and whether that finishes it.
///
/// Spoken word goes by the time left in the whole book or episode, whatever the player says: 5 % of
/// a 20-hour book is an hour, and a player may know only the part it is on. Everything else keeps
/// the player's word, or its share played.
fn finished_at(item: &catalog_repo::MediaItemRow, req: &UpdateProgressRequest) -> (f32, bool) {
    let percent = req.percent_complete;
    match item.item_kind.as_str() {
        "audiobook" | "podcast_episode" => {
            let played = req.position_ms.max(0) as f64;
            let length = match item.duration_ms {
                Some(known) if known > 0 => known as f64,
                _ if percent > 0.0 && played > 0.0 => played / f64::from(percent),
                _ => return (percent, false),
            };
            let end = (length * 0.05).min(SPOKEN_END_MS as f64);
            ((played / length).min(1.0) as f32, length - played <= end)
        }
        "track" | "unclassified_audio" => (percent, req.completed.unwrap_or(percent >= 0.95)),
        _ => (percent, req.completed.unwrap_or(percent >= 0.92)),
    }
}

pub async fn update_progress(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path(item_id): Path<Uuid>,
    Json(req): Json<UpdateProgressRequest>,
) -> AppResult<Json<ProgressDto>> {
    let scope = auth.scope(&state).await?;
    if req.expected_profile_key.is_some_and(|key| key != scope.key()) {
        return Err(PrismError::ProgressOwnerChanged.into());
    }
    let item = catalog_repo::get_media_item(state.db.pool(), item_id)
        .await?
        .ok_or_else(|| PrismError::NotFound("item not found".into()))?;
    if !users_repo::check_library_access(state.db.pool(), &auth.user, item.library_id, false)
        .await?
    {
        return Err(PrismError::Forbidden("no access to library".into()).into());
    }
    ensure_item_allowed_for_scope(&state, scope, item_id).await?;
    let (percent_complete, completed) = finished_at(&item, &req);
    let previous_position = catalog_repo::get_progress(state.db.pool(), scope, item_id)
        .await?
        .map(|p| p.position_ms);
    let locator_json = req
        .ebook_locator
        .as_ref()
        .and_then(|l| serde_json::to_value(l).ok());
    let kept = catalog_repo::upsert_progress(
        state.db.pool(),
        scope,
        item_id,
        &catalog_repo::ProgressWrite {
            position_ms: req.position_ms,
            percent_complete,
            playback_rate: req.playback_rate.unwrap_or(1.0),
            completed,
            selected_audio_stream: req.selected_audio_stream,
            selected_subtitle_stream: req.selected_subtitle_stream,
            ebook_locator: locator_json.as_ref(),
            client_updated_at: req.client_updated_at,
        },
    )
    .await?;
    let row = kept.row;
    if !kept.applied {
        // A late write (a phone or car syncing after going offline) older than what's held: keep
        // the newer one and hand it back so the device moves to it. Nothing was played just now,
        // so no history, heartbeat or event.
        return Ok(Json(ProgressDto {
            stale: true,
            ..progress_to_dto(&row)
        }));
    }

    crate::routes::playlists::record_progress_history(
        &state,
        scope,
        &item,
        previous_position,
        row.position_ms,
        req.playback_rate.unwrap_or(1.0),
        completed,
    )
    .await?;

    state
        .live
        .heartbeat(auth.user.id, item_id, auth.session_id, auth.via_relay);
    let progress = progress_to_dto(&row);
    state.emit_to(
        ServerEvent::ProgressSynced {
            user_id: auth.user.id,
            item_id,
            position_ms: row.position_ms,
            percent_complete: row.percent_complete,
            completed: row.completed,
            ebook_locator: progress.ebook_locator.clone(),
        },
        crate::events::Audience::Profile {
            user_id: auth.user.id,
            profile_id: scope.profile_id,
        },
    );

    Ok(Json(progress))
}

/// Worker HTTP Range stream endpoint (`200 OK` / `206 Partial Content`).
/// Used for raw local drives and fallback worker-decrypted S3 reads.
pub async fn stream_file(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path(file_id): Path<Uuid>,
    request: Request,
) -> AppResult<Response> {
    let file = catalog_repo::get_media_file_joined(state.db.pool(), file_id)
        .await?
        .ok_or_else(|| PrismError::NotFound("media file not found".into()))?;
    let item = catalog_repo::get_media_item(state.db.pool(), file.item_id)
        .await?
        .ok_or_else(|| PrismError::NotFound("media item not found".into()))?;
    if !users_repo::check_library_access(state.db.pool(), &auth.user, item.library_id, false)
        .await?
    {
        return Err(PrismError::Forbidden("no access to library".into()).into());
    }
    let limits = ensure_item_allowed(&state, &auth, item.id).await?;
    let limit = limits
        .max_bitrate_bps
        .map(prism_transcode::BitrateLimit::new)
        .transpose()?;
    super::playback::check_original_bitrate(&file, limit)?;
    file_response(&state, &file, auth.user.id, item.library_id, request).await
}

pub(super) async fn file_response(
    state: &WorkerState,
    file: &catalog_repo::MediaFileJoinedRow,
    user_id: Uuid,
    library_id: Uuid,
    request: Request,
) -> AppResult<Response> {
    let (parts, _) = request.into_parts();
    let source = storage_repo::get_source(state.db.pool(), file.source_id)
        .await?
        .ok_or_else(|| PrismError::NotFound("source not found".into()))?;
    let driver = state.resolve_source_driver(&source).await?;
    let total_size = file.size_bytes as u64;

    let (start, end, is_partial) = parse_range_header(&parts.headers, total_size)?;
    let content_type = guess_mime_from_filename(&file.filename);

    let length = end - start;
    let body = if parts.method == Method::HEAD {
        Body::empty()
    } else {
        let range = match parts.extensions.get::<RelayFileOffset>().copied() {
            Some(RelayFileOffset(relative)) => {
                if relative > length || (relative == length && relative != 0) {
                    return Err(PrismError::BadRequest("Invalid stream offset.".into()).into());
                }
                let cursor = start + relative;
                cursor..cursor.saturating_add(1024 * 1024).min(end)
            }
            None if parts
                .extensions
                .get::<crate::dashboard::ViaRelay>()
                .is_some()
                && length > MAX_RESPONSE_BODY_BYTES as u64 =>
            {
                return Err(
                    PrismError::BadRequest("Update the relay to stream this file.".into()).into(),
                );
            }
            None => start..end,
        };
        crate::file_body::open(state, file, driver, range).await?
    };

    let mut builder = Response::builder()
        .status(if is_partial {
            StatusCode::PARTIAL_CONTENT
        } else {
            StatusCode::OK
        })
        .header(header::CONTENT_TYPE, content_type)
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_LENGTH, length);

    if is_partial {
        builder = builder.header(
            header::CONTENT_RANGE,
            format!("bytes {start}-{}/{total_size}", end.saturating_sub(1)),
        );
    }

    let mut res = builder
        .body(body)
        .map_err(|e| PrismError::Internal(format!("response build failed: {e}")))?;
    // A ranged read is playback; a whole-file read is a download (or a reader loading a book).
    res.extensions_mut().insert(crate::dashboard::TrafficTag {
        user_id: Some(user_id),
        library_id: Some(library_id),
        kind: if is_partial { "stream" } else { "download" },
    });
    Ok(res)
}

pub async fn get_artifact(
    State(state): State<WorkerState>,
    Path(artifact_id): Path<Uuid>,
    request: Request,
) -> AppResult<Response> {
    let row = catalog_repo::get_content_artifact(state.db.pool(), artifact_id)
        .await?
        .ok_or_else(|| PrismError::NotFound("artifact not found".into()))?;
    let (cache_control, user_id) = if row.is_trickplay() {
        let (mut parts, _) = request.into_parts();
        let auth = AuthUser::from_request_parts(&mut parts, &state).await?;
        let libraries = state.accessible_library_ids(&auth.user).await?;
        let restrictions = auth.restrictions(&state).await?;
        if !catalog_repo::can_read_trickplay(state.db.pool(), &row, &libraries, &restrictions)
            .await?
        {
            return Err(PrismError::NotFound("artifact not found".into()).into());
        }
        ("private, no-store", Some(auth.user.id))
    } else {
        ("public, max-age=86400", None)
    };
    let bytes = tokio::fs::read(&row.cache_path)
        .await
        .map_err(|e| PrismError::NotFound(format!("artifact file missing: {e}")))?;
    let mut res = Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, row.mime_type)
        .header(header::CACHE_CONTROL, cache_control)
        .body(Body::from(bytes))
        .map_err(|e| PrismError::Internal(format!("artifact response build failed: {e}")))?;
    res.extensions_mut().insert(crate::dashboard::TrafficTag {
        user_id,
        library_id: None,
        kind: "artwork",
    });
    Ok(res)
}

pub(crate) fn parse_range_header(
    headers: &HeaderMap,
    total_size: u64,
) -> prism_core::Result<(u64, u64, bool)> {
    const MAX_CHUNK_BYTES: u64 = 8 * 1024 * 1024;
    parse_byte_range(headers, total_size, MAX_CHUNK_BYTES)
}

pub(crate) fn parse_byte_range(
    headers: &HeaderMap,
    total_size: u64,
    open_ended_limit: u64,
) -> prism_core::Result<(u64, u64, bool)> {
    let Some(range_val) = headers.get(header::RANGE) else {
        return Ok((0, total_size, false));
    };
    let s = range_val
        .to_str()
        .map_err(|_| PrismError::BadRequest("invalid Range header".into()))?;
    let spec = s
        .strip_prefix("bytes=")
        .ok_or_else(|| PrismError::BadRequest("Range must start with bytes=".into()))?;
    let first = spec.split(',').next().unwrap_or("");
    let (start_str, end_str) = first
        .split_once('-')
        .ok_or_else(|| PrismError::BadRequest("invalid Range syntax".into()))?;

    let (start, end) = if start_str.is_empty() {
        let suffix: u64 = end_str
            .parse()
            .map_err(|_| PrismError::BadRequest("invalid suffix range".into()))?;
        (total_size.saturating_sub(suffix), total_size)
    } else {
        let start: u64 = start_str
            .parse()
            .map_err(|_| PrismError::BadRequest("invalid range start".into()))?;
        let end = if end_str.is_empty() {
            start.saturating_add(open_ended_limit).min(total_size)
        } else {
            let inclusive_end: u64 = end_str
                .parse()
                .map_err(|_| PrismError::BadRequest("invalid range end".into()))?;
            inclusive_end.saturating_add(1).min(total_size)
        };
        (start, end)
    };

    if start >= total_size || start >= end {
        return Err(PrismError::BadRequest("range not satisfiable".into()));
    }
    Ok((start, end, true))
}

pub fn guess_mime_from_filename(name: &str) -> &'static str {
    let ext = name
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "mp4" | "m4v" => "video/mp4",
        "mkv" => "video/x-matroska",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "mp3" => "audio/mpeg",
        "flac" => "audio/flac",
        "m4a" | "m4b" => "audio/mp4",
        "aac" => "audio/aac",
        "caf" => "audio/x-caf",
        "ogg" | "opus" => "audio/ogg",
        "wav" => "audio/wav",
        "epub" => "application/epub+zip",
        "pdf" => "application/pdf",
        "cbz" => "application/vnd.comicbook+zip",
        "cbr" => "application/vnd.comicbook-rar",
        "cb7" => "application/x-cb7",
        "vtt" => "text/vtt; charset=utf-8",
        "srt" => "application/x-subrip; charset=utf-8",
        "ass" | "ssa" => "text/x-ssa; charset=utf-8",
        _ => "application/octet-stream",
    }
}
