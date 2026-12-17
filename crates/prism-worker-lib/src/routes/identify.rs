use std::path::Path;

use axum::extract::{Path as AxumPath, Query, State};
use axum::Json;
use prism_core::{DetectedKind, ItemKind, PrismError};
use prism_db::repos::{catalog as catalog_repo, users as users_repo};
use prism_media::{
    classify_owned_media, parse_video_filename, select_confident_match, MusicBrainzClient,
    OpenLibraryClient, OwnedMediaClassification,
};
use prism_protocol::{
    IdentifyCandidateDto, IdentifyItemRequest, IdentifyProbeRequest, IdentifyProbeResponse,
};
use serde::Deserialize;
use uuid::Uuid;

use crate::auth::AuthUser;
use crate::error::AppResult;
use crate::identifier::{apply_identification_to_item, build_tmdb_client};
use crate::state::WorkerState;

pub(crate) fn build_musicbrainz_client(state: &WorkerState) -> MusicBrainzClient {
    MusicBrainzClient::new(
        state.config.musicbrainz_api_base_url.clone(),
        state.config.coverart_api_base_url.clone(),
    )
}

pub(crate) fn build_openlibrary_client(state: &WorkerState) -> OpenLibraryClient {
    OpenLibraryClient::new(state.config.openlibrary_api_base_url.clone())
}

pub(crate) fn build_audible_client(state: &WorkerState) -> prism_media::AudibleClient {
    prism_media::AudibleClient::new(state.config.audible_api_base_url.clone())
}

pub(crate) fn build_audnexus_client(state: &WorkerState) -> prism_media::AudnexusClient {
    prism_media::AudnexusClient::new(state.config.audnexus_api_base_url.clone())
}

pub(crate) fn build_lrclib_client(state: &WorkerState) -> prism_media::LrclibClient {
    prism_media::LrclibClient::new(state.config.lrclib_api_base_url.clone())
}

pub(crate) fn build_deezer_client(state: &WorkerState) -> prism_media::deezer::DeezerClient {
    prism_media::deezer::DeezerClient::new(state.config.deezer_api_base_url.clone())
}

pub(crate) fn build_itunes_client(state: &WorkerState) -> prism_media::itunes::ITunesClient {
    prism_media::itunes::ITunesClient::new(state.config.itunes_api_base_url.clone())
}

pub(crate) fn build_tvmaze_client(state: &WorkerState) -> prism_media::tvmaze::TvMazeClient {
    prism_media::tvmaze::TvMazeClient::new(state.config.tvmaze_api_base_url.clone())
}

fn clean_media_stem(filename: &str) -> String {
    let stem = Path::new(filename)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(filename);
    // Strip leading track numbers like "01 - " or "02. "
    let trimmed = stem.trim_start_matches(|c: char| {
        c.is_ascii_digit() || c == ' ' || c == '-' || c == '.' || c == '_'
    });
    let candidate = if trimmed.is_empty() { stem } else { trimmed };
    candidate.replace(['.', '_'], " ").trim().to_string()
}

/// Pre-upload identification endpoint used by the unified 6-type "Import All" wizard BEFORE uploading bytes.
pub async fn probe_identify(
    State(state): State<WorkerState>,
    _auth: AuthUser,
    Json(req): Json<IdentifyProbeRequest>,
) -> AppResult<Json<IdentifyProbeResponse>> {
    let ext = Path::new(&req.filename)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("");
    let detected = DetectedKind::from_extension(ext);
    let path_str = req.relative_path.as_deref().unwrap_or(&req.filename);
    let cls = classify_owned_media(path_str, detected, None, None);

    let effective_kind = req.hint_kind.unwrap_or_else(|| cls.item_kind());
    let clean_query = clean_media_stem(&req.filename);

    // Hold ambiguous / generic filenames (e.g. "mystery_clip_01", "track01", "book1") for visual user search!
    let lower_q = clean_query.to_ascii_lowercase();
    if lower_q.is_empty()
        || lower_q.starts_with("mystery")
        || lower_q.starts_with("unknown")
        || lower_q.starts_with("untitled")
        || lower_q.len() < 3
    {
        return Ok(Json(IdentifyProbeResponse {
            confident_match: None,
            candidates: vec![],
        }));
    }

    match effective_kind {
        ItemKind::Track | ItemKind::Album => {
            let mb = build_musicbrainz_client(&state);
            let candidates = if effective_kind == ItemKind::Album {
                mb.search_releases(&clean_query, None)
                    .await
                    .unwrap_or_default()
            } else {
                mb.search_recordings(&clean_query, None)
                    .await
                    .unwrap_or_default()
            };
            let confident_match = candidates.first().filter(|c| c.confidence >= 0.72).cloned();
            return Ok(Json(IdentifyProbeResponse {
                confident_match,
                candidates,
            }));
        }
        ItemKind::Ebook | ItemKind::Audiobook => {
            let ol = build_openlibrary_client(&state);
            let candidates = ol
                .search_books(&clean_query, effective_kind)
                .await
                .unwrap_or_default();
            let confident_match = candidates.first().filter(|c| c.confidence >= 0.72).cloned();
            return Ok(Json(IdentifyProbeResponse {
                confident_match,
                candidates,
            }));
        }
        ItemKind::PodcastEpisode | ItemKind::PodcastShow => {
            let show_name = Path::new(path_str)
                .parent()
                .and_then(|p| p.file_name())
                .and_then(|s| s.to_str())
                .unwrap_or("Owned Podcast");
            let is_video = matches!(cls, OwnedMediaClassification::VideoPodcast);
            let cand = IdentifyCandidateDto {
                provider: "prism_podcast".into(),
                external_id: format!("pod:{}", clean_query.to_ascii_lowercase().replace(' ', "-")),
                item_kind: ItemKind::PodcastEpisode,
                title: clean_query,
                year: None,
                overview: Some(format!(
                    "{} Podcast — {show_name}",
                    if is_video { "Video" } else { "Audio" }
                )),
                poster_url: None,
                backdrop_url: None,
                confidence: 0.85,
                season_number: None,
                episode_number: None,
                episode_title: None,
                origin_country: Vec::new(),
            };
            return Ok(Json(IdentifyProbeResponse {
                confident_match: Some(cand.clone()),
                candidates: vec![cand],
            }));
        }
        _ => {}
    }

    // Movies & TV Shows (TMDB)
    let parsed = parse_video_filename(&req.filename, req.relative_path.as_deref());
    let target_kind = req.hint_kind.unwrap_or(parsed.inferred_kind);

    if parsed.looks_ambiguous {
        return Ok(Json(IdentifyProbeResponse {
            confident_match: None,
            candidates: vec![],
        }));
    }

    let Some(tmdb) = build_tmdb_client(&state).await? else {
        return Ok(Json(IdentifyProbeResponse {
            confident_match: None,
            candidates: vec![],
        }));
    };

    let candidates = match target_kind {
        ItemKind::Episode | ItemKind::Series => tmdb
            .search_tv(
                &parsed.clean_title,
                parsed.year,
                parsed.season_number,
                parsed.episode_number,
            )
            .await
            .unwrap_or_default(),
        _ => tmdb
            .search_movie(&parsed.clean_title, parsed.year)
            .await
            .unwrap_or_default(),
    };

    let confident_match = select_confident_match(&parsed, &candidates).cloned();

    Ok(Json(IdentifyProbeResponse {
        confident_match,
        candidates,
    }))
}

#[derive(Debug, Deserialize)]
pub struct IdentifySearchQuery {
    pub kind: Option<String>,
    pub q: String,
    /// Artist (music) or author (books) to narrow the search, e.g. parsed from the file name.
    pub artist: Option<String>,
    pub year: Option<i32>,
    pub season: Option<i32>,
    pub episode: Option<i32>,
}

/// Interactive cover-art + synopsis metadata search across TMDB, MusicBrainz, OpenLibrary & Owned Podcasts.
pub async fn search_identify(
    State(state): State<WorkerState>,
    _auth: AuthUser,
    Query(query): Query<IdentifySearchQuery>,
) -> AppResult<Json<Vec<IdentifyCandidateDto>>> {
    let q = query.q.trim();
    if q.is_empty() {
        return Ok(Json(vec![]));
    }
    let artist = query
        .artist
        .as_deref()
        .map(str::trim)
        .filter(|a| !a.is_empty());
    // OpenLibrary searches free text, so an author just joins the query.
    let book_query = match artist {
        Some(a) => format!("{q} {a}"),
        None => q.to_string(),
    };
    match query.kind.as_deref().unwrap_or("movie") {
        "music" | "album" => {
            let mb = build_musicbrainz_client(&state);
            Ok(Json(mb.search_releases(q, artist).await?))
        }
        "track" => {
            let mb = build_musicbrainz_client(&state);
            Ok(Json(mb.search_recordings(q, artist).await?))
        }
        "ebook" | "epub" | "pdf" | "book" => {
            let ol = build_openlibrary_client(&state);
            Ok(Json(ol.search_books(&book_query, ItemKind::Ebook).await?))
        }
        "audiobook" => {
            let ol = build_openlibrary_client(&state);
            Ok(Json(
                ol.search_books(&book_query, ItemKind::Audiobook).await?,
            ))
        }
        "podcast" | "podcast_episode" | "video_podcast" | "audio_podcast" => {
            Ok(Json(vec![IdentifyCandidateDto {
                provider: "prism_podcast".into(),
                external_id: format!("pod:{}", q.to_ascii_lowercase().replace(' ', "-")),
                item_kind: ItemKind::PodcastEpisode,
                title: q.to_string(),
                year: query.year,
                overview: Some("Owned podcast episode stored on your Prism worker".into()),
                poster_url: None,
                backdrop_url: None,
                confidence: 0.9,
                season_number: query.season,
                episode_number: query.episode,
                episode_title: None,
                origin_country: Vec::new(),
            }]))
        }
        "tv" | "series" | "episode" => {
            let tmdb = build_tmdb_client(&state).await?.ok_or_else(|| {
                PrismError::BadRequest("TMDB API key is not configured on this worker".into())
            })?;
            Ok(Json(
                tmdb.search_tv(q, query.year, query.season, query.episode)
                    .await?,
            ))
        }
        _ => {
            let tmdb = build_tmdb_client(&state).await?.ok_or_else(|| {
                PrismError::BadRequest("TMDB API key is not configured on this worker".into())
            })?;
            Ok(Json(tmdb.search_movie(q, query.year).await?))
        }
    }
}

/// Manually identify or re-classify any item in the database (zero file movement).
pub async fn identify_item(
    State(state): State<WorkerState>,
    auth: AuthUser,
    AxumPath(item_id): AxumPath<Uuid>,
    Json(req): Json<IdentifyItemRequest>,
) -> AppResult<Json<serde_json::Value>> {
    let item = catalog_repo::get_media_item(state.db.pool(), item_id)
        .await?
        .ok_or_else(|| PrismError::NotFound("item not found".into()))?;
    if !users_repo::check_library_access(state.db.pool(), &auth.user, item.library_id, true).await?
    {
        return Err(
            PrismError::Forbidden("write permission required to identify items".into()).into(),
        );
    }
    let updated_id = apply_identification_to_item(&state, item_id, &req, true).await?;
    // A movie or show named by hand takes the extras waiting in its folder.
    if matches!(
        req.item_kind,
        ItemKind::Movie | ItemKind::Episode | ItemKind::Series
    ) {
        for file in catalog_repo::list_media_files_for_item(state.db.pool(), updated_id).await? {
            if let Some(obj) =
                catalog_repo::get_source_object(state.db.pool(), file.source_object_id).await?
            {
                if let Err(e) = crate::identifier::adopt_waiting_extras(&state, &obj).await {
                    tracing::warn!(%item_id, error = %e, "couldn't attach waiting extras");
                }
            }
        }
    }
    Ok(Json(
        serde_json::json!({ "item_id": updated_id, "identified": true }),
    ))
}
