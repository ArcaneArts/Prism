//! Automatic identification of video files: a local `.nfo`, an explicit `{tmdb-…}`, IMDb or
//! TVDB id in the name, or a confident TMDB search on the parsed name (its folder's name and other
//! spellings next). Without a TMDB key, episodes are looked up on TVmaze and movies are filed
//! under their parsed name until a key allows a real match. A file holding several episodes gets
//! an item for each; anime absolute numbers and daily shows' air dates are placed on the show's
//! season list.

use std::path::Path;

use prism_core::{ItemKind, PrismError, ProcessingState, Result};
use prism_db::repos::catalog as catalog_repo;
use prism_media::{
    comparable_title, embedded_release_year, movie_runtime_plausible, parse_nfo_xml,
    parse_video_filename, score_candidate, select_confident_match_for, MediaProbeResult,
    NfoMetadata, ParsedVideoName,
};
use prism_protocol::{IdentifyCandidateDto, IdentifyItemRequest, ServerEvent};
use tracing::{debug, warn};
use uuid::Uuid;

use super::apply::set_content_rating;
use super::sources::VideoSource;
use super::{apply_identification_to_item, build_tmdb_client};
use crate::state::WorkerState;

/// Most names searched for one file: its own, its folder's and their numeral spellings.
const MAX_TITLE_QUERIES: usize = 4;

fn adopt_embedded_release_year(parsed: &mut ParsedVideoName, probe: Option<&MediaProbeResult>) {
    if parsed.year.is_none() {
        parsed.year = probe.and_then(|probe| embedded_release_year(&probe.raw_json));
    }
}

pub(crate) async fn local_nfo(video: &Path) -> Option<NfoMetadata> {
    let sidecar = video.with_extension("nfo");
    if !tokio::fs::symlink_metadata(&sidecar).await.ok()?.is_file() {
        return None;
    }
    let xml = crate::cloud_files::read_small_text(&sidecar).await?;
    parse_nfo_xml(&xml)
}

/// Identifies the object's pending items from TMDB and records the outcome. With `hand_off` (a
/// cloud-only video identified by name only) its content work is then handed to the cloud lane.
pub(super) async fn identify_video(
    state: &WorkerState,
    obj: &catalog_repo::SourceObjectRow,
    local_full: Option<(&prism_storage::LocalFsDriver, &Path)>,
    probe_opt: Option<&MediaProbeResult>,
    pending_items: &[(Uuid, Uuid)],
    hand_off: bool,
) -> Result<()> {
    // Check optional local .nfo sidecar first
    let nfo_meta = if let Some((_, lp)) = local_full {
        local_nfo(lp).await
    } else {
        None
    };

    let mut parsed = parse_video_filename(&obj.filename, Some(&obj.relative_path));
    adopt_embedded_release_year(&mut parsed, probe_opt);
    let tmdb_opt = build_tmdb_client(state).await?;

    let mut matched_any = false;
    // An NFO with a TMDB id, or a `{tmdb-…}` tag, decides the match on its own.
    let mut settled = false;
    if let Some(nfo) = nfo_meta {
        if let Some(tmdb_id) = nfo.tmdb_id.clone() {
            settled = true;
            matched_any = apply_nfo_match(state, &parsed, &nfo, &tmdb_id, pending_items).await?;
        } else {
            adopt_nfo_names(&mut parsed, &nfo);
        }
    }
    // Bonus material belongs to the movie or show in its folder, whatever tags the folder has.
    if !settled && super::extras::is_release_sample(obj) {
        return super::extras::exclude_release_sample(state, obj, pending_items).await;
    }
    if !settled && parsed.looks_like_extra {
        settled = true;
        matched_any = super::extras::attach_extra(state, obj, pending_items).await?;
    }
    if !settled {
        if let Some(ref explicit_id) = parsed.explicit_tmdb_id {
            settled = true;
            if !parsed.looks_like_extra {
                let candidate = IdentifyCandidateDto {
                    provider: "tmdb".into(),
                    external_id: explicit_id.clone(),
                    item_kind: parsed.inferred_kind,
                    title: parsed.clean_title.clone(),
                    year: parsed.year,
                    overview: None,
                    poster_url: None,
                    backdrop_url: None,
                    confidence: 1.0,
                    season_number: None,
                    episode_number: None,
                    episode_title: None,
                    origin_country: Vec::new(),
                    person: None,
                };
                matched_any = if parsed.inferred_kind == ItemKind::Episode {
                    // Tagged episodes need no provider; absolute numbers and dates need TMDB.
                    let source = tmdb_opt.clone().map(VideoSource::Tmdb);
                    apply_candidate(
                        state,
                        obj,
                        source.as_ref(),
                        &parsed,
                        &candidate,
                        pending_items,
                    )
                    .await?
                } else {
                    apply_to_all(state, pending_items, &request_for(&candidate, &parsed)).await
                };
            }
        }
    }
    if !settled && !parsed.looks_ambiguous {
        matched_any = match tmdb_opt {
            Some(ref tmdb) => {
                identify_with_tmdb(state, obj, &parsed, probe_opt, pending_items, tmdb).await?
            }
            None => {
                let duration_ms = probe_opt.and_then(|p| p.duration_ms);
                identify_without_tmdb(state, obj, &parsed, duration_ms, pending_items).await?
            }
        };
    }

    let final_state = if matched_any {
        // Identification can merge versions. Look up the surviving movie through the file.
        if let Some((local, _)) = local_full {
            super::movie_artwork::attach(state, local, std::slice::from_ref(obj), None).await;
        }
        // Extras filed before their movie or show was.
        if !parsed.looks_like_extra {
            if let Err(e) = super::extras::adopt_waiting_extras(state, obj).await {
                warn!(source_object_id = %obj.id, error = %e, "couldn't attach waiting extras");
            }
        }
        ProcessingState::Ready
    } else {
        let ids: Vec<Uuid> = pending_items.iter().map(|(id, _)| *id).collect();
        // A show's extra is never a film, whatever an older run matched it to.
        if parsed.looks_like_extra || in_extras_folder(&obj.relative_path) {
            unfile_automatic_movies(state, &ids).await?;
        }
        // Nothing matched. An item an earlier run matched (seen on a re-identify) keeps that
        // match; an unidentified video reads as its file name, without the extension, dots and
        // underscores.
        let flagged = sqlx::query(
            "UPDATE media_items SET identification_state = 'uncategorized',
                    title = CASE WHEN item_kind = 'unclassified_video' THEN $2 ELSE title END,
                    sort_title = CASE WHEN item_kind = 'unclassified_video' THEN LOWER($2) ELSE sort_title END,
                    updated_at = NOW()
             WHERE id = ANY($1) AND identification_state <> 'matched'",
        )
        .bind(&ids)
        .bind(readable_name(&obj.filename))
        .execute(state.db.pool())
        .await
        .map_err(|e| PrismError::Database(format!("flag unmatched video items failed: {e}")))?;
        if flagged.rows_affected() > 0 {
            ProcessingState::Uncategorized
        } else {
            ProcessingState::Ready
        }
    };

    catalog_repo::update_source_object_processing(
        state.db.pool(),
        obj.id,
        final_state,
        None,
        None,
        None,
    )
    .await?;
    crate::fingerprinting::on_video_ingested(state, obj.id).await?;
    state.emit(ServerEvent::ItemProcessingUpdated {
        source_object_id: obj.id,
        item_id: pending_items.first().map(|(id, _)| *id),
        state: final_state,
    });

    if hand_off {
        // Cataloged by name; probing, hashes and trickplay wait for the cloud lane.
        return Err(PrismError::NeedsCloudDownload(obj.relative_path.clone()));
    }
    Ok(())
}

/// Applies an NFO that names its TMDB id. Its titles and rating win over the provider's.
async fn apply_nfo_match(
    state: &WorkerState,
    parsed: &ParsedVideoName,
    nfo: &NfoMetadata,
    tmdb_id: &str,
    pending_items: &[(Uuid, Uuid)],
) -> Result<bool> {
    let kind = nfo.kind.unwrap_or(parsed.inferred_kind);
    // An episode NFO's `<title>` names the episode; the series comes from `<showtitle>` or,
    // failing that, the parsed file/folder name.
    let (req_title, episode_title) = if kind == ItemKind::Episode {
        let show = nfo.show_title.clone().or_else(|| {
            let t = parsed.clean_title.trim();
            (!t.is_empty()).then(|| t.to_string())
        });
        (show, nfo.title.clone())
    } else {
        (nfo.title.clone(), None)
    };
    let req = IdentifyItemRequest {
        provider: "tmdb".into(),
        external_id: tmdb_id.to_string(),
        item_kind: kind,
        title: req_title,
        year: nfo.year.or(parsed.year),
        season_number: nfo.season_number.or(parsed.season_number),
        episode_number: nfo.episode_number.or(parsed.episode_number),
        person: None,
    };
    let mut matched_any = false;
    for (item_id, _) in pending_items {
        if let Ok(final_id) = apply_identification_to_item(state, *item_id, &req, false).await {
            matched_any = true;
            // Local NFO metadata wins over the provider's (or the "Episode N" fallback).
            if let Some(ref ep_title) = episode_title {
                sqlx::query("UPDATE media_items SET title = $2, updated_at = NOW() WHERE id = $1")
                    .bind(final_id)
                    .bind(ep_title)
                    .execute(state.db.pool())
                    .await
                    .map_err(|e| {
                        PrismError::Database(format!("set NFO episode title failed: {e}"))
                    })?;
            }
            if let Some(ref cert) = nfo.content_rating {
                set_content_rating(state, final_id, cert).await?;
            }
        }
    }
    Ok(matched_any)
}

/// An NFO without a TMDB id still names the film (or the show) and its year, and may carry an
/// IMDb id: those lead the search, and the file's own name becomes the fallback.
fn adopt_nfo_names(parsed: &mut ParsedVideoName, nfo: &NfoMetadata) {
    let episode = parsed.inferred_kind == ItemKind::Episode || nfo.kind == Some(ItemKind::Episode);
    let name = if episode {
        nfo.show_title.clone()
    } else {
        nfo.title.clone()
    };
    if let Some(name) = name.filter(|n| !n.trim().is_empty()) {
        let own = std::mem::replace(&mut parsed.clean_title, name.trim().to_string());
        parsed.alternate_titles.insert(0, own);
        parsed.looks_ambiguous = parsed.looks_like_extra;
    }
    if !episode {
        parsed.year = nfo.year.or(parsed.year);
    }
    if parsed.explicit_imdb_id.is_none() {
        parsed.explicit_imdb_id = nfo.imdb_id.clone();
    }
    if episode && parsed.episode_numbers.is_empty() {
        if let (Some(s), Some(e)) = (nfo.season_number, nfo.episode_number) {
            parsed.inferred_kind = ItemKind::Episode;
            parsed.season_number = Some(s);
            parsed.episode_number = Some(e);
            parsed.episode_numbers = vec![e];
            parsed.absolute_episode = None;
            parsed.air_date = None;
        }
    }
}

/// The best confident result over the parsed name's title queries. When none is confident, the
/// top results' other names (regional, original, romanized titles) are checked against the
/// queries: `Sousou no Frieren` is how many files name "Frieren: Beyond Journey's End".
async fn confident_candidate(
    source: &VideoSource,
    parsed: &ParsedVideoName,
    duration_ms: Option<i64>,
) -> Option<IdentifyCandidateDto> {
    let queries: Vec<String> = parsed
        .title_queries()
        .into_iter()
        .take(MAX_TITLE_QUERIES)
        .collect();
    let mut tops: Vec<IdentifyCandidateDto> = Vec::new();
    for query in &queries {
        let mut candidates = match parsed.inferred_kind {
            ItemKind::Episode => {
                source
                    .search_tv(
                        query,
                        parsed.year,
                        parsed.season_number,
                        parsed.episode_number,
                    )
                    .await
            }
            _ => source.search_movie(query, parsed.year).await,
        };
        if !keep_country(parsed, &mut candidates) {
            continue;
        }
        if parsed.inferred_kind == ItemKind::Episode {
            prefer_show_with_episode(source, parsed, &mut candidates).await;
        }
        if let Some(best) = select_confident_match_for(parsed, query, &candidates) {
            return Some(best.clone());
        }
        if parsed.inferred_kind == ItemKind::Movie {
            if let Some(best) =
                film_by_runtime(source, parsed, query, &candidates, duration_ms).await
            {
                return Some(best);
            }
        }
        if let Some(top) = candidates.first() {
            if !tops.iter().any(|t| t.external_id == top.external_id) {
                tops.push(top.clone());
            }
        }
    }
    // A film without a year is too risky to match on another of its names.
    if parsed.inferred_kind == ItemKind::Movie && parsed.year.is_none() {
        return None;
    }
    let keys: Vec<String> = queries.iter().map(|q| comparable_title(q)).collect();
    for top in tops.iter().take(2) {
        if let (Some(qy), Some(cy)) = (parsed.year, top.year) {
            if (qy - cy).abs() > 1 {
                continue;
            }
        }
        let names = source
            .alternative_titles(top.item_kind, &top.external_id)
            .await;
        let Some(name) = names.iter().find(|n| keys.contains(&comparable_title(n))) else {
            continue;
        };
        let mut found = top.clone();
        found.confidence = score_candidate(name, parsed.year, name, top.year, 0, None);
        if select_confident_match_for(parsed, name, std::slice::from_ref(&found)).is_some() {
            return Some(found);
        }
    }
    None
}

/// A country tag (`The Office (UK)`) drops the shows from elsewhere. Returns false when the
/// results can't be told apart: same-named shows, and the top one says no country.
fn keep_country(parsed: &ParsedVideoName, candidates: &mut Vec<IdentifyCandidateDto>) -> bool {
    let Some(country) = parsed.country.as_deref() else {
        return true;
    };
    candidates
        .retain(|c| c.origin_country.is_empty() || c.origin_country.iter().any(|o| o == country));
    let Some(top) = candidates.first() else {
        return true;
    };
    let key = comparable_title(&top.title);
    let same_name = candidates
        .iter()
        .filter(|c| comparable_title(&c.title) == key)
        .count();
    !(top.origin_country.is_empty() && same_name > 1)
}

/// Shows of the same name (a remake, a foreign original): the only one that has the file's
/// season and episode goes first.
async fn prefer_show_with_episode(
    source: &VideoSource,
    parsed: &ParsedVideoName,
    candidates: &mut Vec<IdentifyCandidateDto>,
) {
    let (Some(season), Some(episode)) = (parsed.season_number, parsed.episode_number) else {
        return;
    };
    let Some(top) = candidates.first() else {
        return;
    };
    let key = comparable_title(&top.title);
    let same_name: Vec<usize> = candidates
        .iter()
        .enumerate()
        .filter(|(_, c)| comparable_title(&c.title) == key)
        .map(|(i, _)| i)
        .take(4)
        .collect();
    if same_name.len() < 2 {
        return;
    }
    let mut having = Vec::new();
    for i in same_name {
        if source
            .has_episode(&candidates[i].external_id, season, episode)
            .await
            == Some(true)
        {
            having.push(i);
        }
    }
    if let [only] = having[..] {
        if only != 0 {
            let mut chosen = candidates.remove(only);
            chosen.confidence = chosen.confidence.max(candidates[0].confidence);
            candidates.insert(0, chosen);
        }
    }
}

/// Films of the same name and no year to tell them apart (`Dune.mkv`): the one whose running
/// time fits the file's, when exactly one does and every one of them has a known running time.
async fn film_by_runtime(
    source: &VideoSource,
    parsed: &ParsedVideoName,
    query: &str,
    candidates: &[IdentifyCandidateDto],
    duration_ms: Option<i64>,
) -> Option<IdentifyCandidateDto> {
    // A feature-length file; anything shorter is no film to choose between.
    let duration = duration_ms.filter(|d| *d >= 40 * 60_000)?;
    if parsed.year.is_some() || parsed.looks_ambiguous || parsed.looks_like_extra {
        return None;
    }
    let key = comparable_title(query);
    let same_name: Vec<&IdentifyCandidateDto> = candidates
        .iter()
        .filter(|c| comparable_title(&c.title) == key)
        .take(4)
        .collect();
    if same_name.len() < 2 {
        return None;
    }
    let mut fits = Vec::new();
    for c in same_name {
        let runtime = source.movie_details(&c.external_id).await?.runtime_ms?;
        // Six percent (a PAL speed-up is four) or four minutes, whichever is more.
        let tolerance = ((runtime as f64) * 0.06).max(4.0 * 60_000.0);
        if ((duration - runtime).abs() as f64) <= tolerance {
            fits.push(c);
        }
    }
    match fits[..] {
        [one] => {
            let mut chosen = one.clone();
            chosen.confidence = chosen.confidence.max(0.9);
            Some(chosen)
        }
        _ => None,
    }
}

/// Identification with a TMDB key: an IMDb or TVDB id, else a confident search.
async fn identify_with_tmdb(
    state: &WorkerState,
    obj: &catalog_repo::SourceObjectRow,
    parsed: &ParsedVideoName,
    probe_opt: Option<&MediaProbeResult>,
    pending_items: &[(Uuid, Uuid)],
    tmdb: &prism_media::TmdbClient,
) -> Result<bool> {
    let source = VideoSource::Tmdb(tmdb.clone());
    let by_id = source
        .find_by_ids(
            parsed.explicit_imdb_id.as_deref(),
            parsed.explicit_tvdb_id.as_deref(),
            parsed.inferred_kind,
        )
        .await;
    let best = match by_id {
        Some(found) => found,
        None => {
            // Never auto-match a non-SxxExx clip as a Movie if it lives in a TV library or
            // alongside SxxExx sibling episodes (e.g. show extras/behind-the-scenes clips).
            if parsed.inferred_kind == ItemKind::Movie
                && is_in_tv_only_library_or_show_folder(
                    state,
                    obj.source_id,
                    &obj.relative_path,
                    pending_items,
                )
                .await
            {
                return Ok(false);
            }
            let duration_ms = probe_opt.and_then(|p| p.duration_ms);
            let Some(best) = confident_candidate(&source, parsed, duration_ms).await else {
                return Ok(false);
            };
            // For automatic Movie matches, verify probed runtime against TMDB's runtime before
            // committing so short extras/featurettes never pollute Movies.
            if best.item_kind == ItemKind::Movie {
                if let Some(probe_ms) = probe_opt.and_then(|p| p.duration_ms) {
                    if let Ok(d) = tmdb.get_movie_details(&best.external_id).await {
                        if !movie_runtime_plausible(
                            Some(probe_ms),
                            d.runtime_ms,
                            parsed.year.is_some(),
                        ) {
                            debug!(
                                source_object_id = %obj.id,
                                filename = %obj.filename,
                                candidate = %best.title,
                                "rejected auto movie match due to runtime mismatch; leaving in Pending"
                            );
                            return Ok(false);
                        }
                    }
                }
            }
            best
        }
    };
    apply_candidate(state, obj, Some(&source), parsed, &best, pending_items).await
}

/// The identification request for a chosen movie or show.
fn request_for(best: &IdentifyCandidateDto, parsed: &ParsedVideoName) -> IdentifyItemRequest {
    IdentifyItemRequest {
        provider: best.provider.clone(),
        external_id: best.external_id.clone(),
        item_kind: best.item_kind,
        title: Some(best.title.clone()),
        year: best.year,
        season_number: parsed.season_number,
        episode_number: parsed.episode_number,
        person: None,
    }
}

async fn apply_to_all(
    state: &WorkerState,
    pending_items: &[(Uuid, Uuid)],
    req: &IdentifyItemRequest,
) -> bool {
    let mut matched = false;
    for (item_id, _) in pending_items {
        if apply_identification_to_item(state, *item_id, req, false)
            .await
            .is_ok()
        {
            matched = true;
        }
    }
    matched
}

/// Files the object as the chosen movie, or as the show's episodes it holds. Without a source,
/// only episodes the name numbers (`S01E03-E04`) can be placed.
async fn apply_candidate(
    state: &WorkerState,
    obj: &catalog_repo::SourceObjectRow,
    source: Option<&VideoSource>,
    parsed: &ParsedVideoName,
    best: &IdentifyCandidateDto,
    pending_items: &[(Uuid, Uuid)],
) -> Result<bool> {
    if best.item_kind == ItemKind::Movie {
        return Ok(apply_to_all(state, pending_items, &request_for(best, parsed)).await);
    }
    let episodes = resolve_episodes(source, parsed, &best.external_id).await;
    if episodes.is_empty() {
        debug!(
            source_object_id = %obj.id,
            show = %best.title,
            "the show has no episode for the parsed number or date; leaving in Pending"
        );
        return Ok(false);
    }
    apply_episodes(state, obj, pending_items, best, &episodes).await
}

/// The `(season, episode)` pairs the file holds on the chosen show.
async fn resolve_episodes(
    source: Option<&VideoSource>,
    parsed: &ParsedVideoName,
    show_id: &str,
) -> Vec<(i32, i32)> {
    if let Some(ref date) = parsed.air_date {
        let Some(source) = source else {
            return Vec::new();
        };
        return source
            .episode_on_date(show_id, date)
            .await
            .into_iter()
            .collect();
    }
    if let Some(absolute) = parsed.absolute_episode {
        let Some(source) = source else {
            return Vec::new();
        };
        return source
            .episode_for_absolute(show_id, absolute)
            .await
            .into_iter()
            .collect();
    }
    match parsed.season_number {
        Some(season) => parsed
            .episode_numbers
            .iter()
            .map(|e| (season, *e))
            .collect(),
        None => Vec::new(),
    }
}

/// Files the object's items as `episodes` of the show, in each library it is in: the pending
/// items take the episodes (an item already filed as one of them keeps it), and an episode with no
/// item yet gets one of its own on the same file.
async fn apply_episodes(
    state: &WorkerState,
    obj: &catalog_repo::SourceObjectRow,
    pending_items: &[(Uuid, Uuid)],
    best: &IdentifyCandidateDto,
    episodes: &[(i32, i32)],
) -> Result<bool> {
    let mut libraries: Vec<Uuid> = Vec::new();
    for (_, lib) in pending_items {
        if !libraries.contains(lib) {
            libraries.push(*lib);
        }
    }
    let mut matched = false;
    for library_id in libraries {
        // Every item on this file in this library, with the episode it is filed as.
        let linked: Vec<(Uuid, Option<i32>, Option<i32>)> = sqlx::query_as(
            r#"
            SELECT mi.id, ed.season_number, ed.episode_number
            FROM media_files mf
            JOIN media_items mi ON mi.id = mf.item_id
            LEFT JOIN episode_details ed ON ed.item_id = mi.id
            WHERE mf.source_object_id = $1 AND mi.library_id = $2
            ORDER BY mi.added_at, mi.id
            "#,
        )
        .bind(obj.id)
        .bind(library_id)
        .fetch_all(state.db.pool())
        .await
        .map_err(|e| PrismError::Database(format!("list the file's items failed: {e}")))?;
        let pending: Vec<Uuid> = pending_items
            .iter()
            .filter(|(_, l)| *l == library_id)
            .map(|(id, _)| *id)
            .collect();

        let mut slots: Vec<Option<Uuid>> = vec![None; episodes.len()];
        let mut free: Vec<Uuid> = Vec::new();
        for id in &pending {
            let filed_as = linked
                .iter()
                .find(|(lid, _, _)| lid == id)
                .and_then(|(_, s, e)| Some(((*s)?, (*e)?)));
            match filed_as.and_then(|se| episodes.iter().position(|x| *x == se)) {
                Some(i) if slots[i].is_none() => slots[i] = Some(*id),
                _ => free.push(*id),
            }
        }
        let mut free = free.into_iter();
        for (i, slot) in slots.iter_mut().enumerate() {
            if slot.is_some() {
                continue;
            }
            if let Some(id) = free.next() {
                *slot = Some(id);
                continue;
            }
            // An item outside this run (manual, locked or already matched) holds the episode.
            let held = linked.iter().any(|(id, s, e)| {
                !pending.contains(id) && (*s, *e) == (Some(episodes[i].0), Some(episodes[i].1))
            });
            if !held {
                *slot = Some(
                    catalog_repo::add_item_for_object(
                        state.db.pool(),
                        library_id,
                        obj.id,
                        &obj.filename,
                    )
                    .await?,
                );
            }
        }

        for (slot, (season, episode)) in slots.iter().zip(episodes) {
            let Some(item_id) = slot else { continue };
            let req = IdentifyItemRequest {
                provider: best.provider.clone(),
                external_id: best.external_id.clone(),
                item_kind: ItemKind::Episode,
                title: Some(best.title.clone()),
                year: best.year,
                season_number: Some(*season),
                episode_number: Some(*episode),
                person: None,
            };
            if apply_identification_to_item(state, *item_id, &req, false)
                .await
                .is_ok()
            {
                matched = true;
            }
        }
    }
    Ok(matched)
}

/// Identification without a TMDB key. An episode is matched on TVmaze with the same confidence
/// rules as TMDB. A movie (not a show's extra) is filed as a movie under its parsed title and
/// year, so it reads like a film rather than a file name; once a TMDB key is set, re-identify
/// upgrades it to a real match.
async fn identify_without_tmdb(
    state: &WorkerState,
    obj: &catalog_repo::SourceObjectRow,
    parsed: &ParsedVideoName,
    duration_ms: Option<i64>,
    pending_items: &[(Uuid, Uuid)],
) -> Result<bool> {
    match parsed.inferred_kind {
        ItemKind::Episode => {
            let Some(tvmaze) = VideoSource::for_provider(state, "tvmaze").await else {
                return Ok(false);
            };
            let by_id = tvmaze
                .find_by_ids(
                    parsed.explicit_imdb_id.as_deref(),
                    parsed.explicit_tvdb_id.as_deref(),
                    ItemKind::Episode,
                )
                .await;
            let best = match by_id {
                Some(found) => found,
                None => match confident_candidate(&tvmaze, parsed, duration_ms).await {
                    Some(best) => best,
                    None => return Ok(false),
                },
            };
            apply_candidate(state, obj, Some(&tvmaze), parsed, &best, pending_items).await
        }
        ItemKind::Movie => {
            let title = display_title(&parsed.clean_title);
            // A clip with no year that is shorter than a feature, or anything in an extras
            // folder, is not filed as a film.
            let short_clip =
                parsed.year.is_none() && duration_ms.is_some_and(|ms| ms < 40 * 60_000);
            if title.is_empty()
                || short_clip
                || in_extras_folder(&obj.relative_path)
                || is_in_tv_only_library_or_show_folder(
                    state,
                    obj.source_id,
                    &obj.relative_path,
                    pending_items,
                )
                .await
            {
                return Ok(false);
            }
            let req = IdentifyItemRequest {
                provider: "name".into(),
                external_id: format!(
                    "{}|{}",
                    prism_media::normalize_title(&title),
                    parsed.year.unwrap_or(0)
                ),
                item_kind: ItemKind::Movie,
                title: Some(title),
                year: parsed.year,
                season_number: None,
                episode_number: None,
                person: None,
            };
            Ok(apply_to_all(state, pending_items, &req).await)
        }
        _ => Ok(false),
    }
}

/// Turns automatic movie matches back into unidentified videos: details, genres, automatic
/// collection membership and artwork go, the file stays. A movie holding other files (versions) is left as
/// it is, and so is anything identified by hand.
async fn unfile_automatic_movies(state: &WorkerState, item_ids: &[Uuid]) -> Result<()> {
    let pool = state.db.pool();
    let movies: Vec<Uuid> = sqlx::query_scalar(
        "SELECT i.id FROM media_items i
         WHERE i.id = ANY($1) AND i.item_kind = 'movie' AND i.identification_state = 'matched'
           AND i.metadata_locked = FALSE
           AND (SELECT COUNT(*) FROM media_files mf WHERE mf.item_id = i.id) = 1",
    )
    .bind(item_ids)
    .fetch_all(pool)
    .await
    .map_err(|e| PrismError::Database(format!("find movies to unfile: {e}")))?;
    if movies.is_empty() {
        return Ok(());
    }
    for sql in [
        "DELETE FROM movie_details WHERE item_id = ANY($1)",
        "DELETE FROM media_tags WHERE item_id = ANY($1)",
        // Only the automatic TMDB collection it was grouped into; people's own collections stay.
        "DELETE FROM collection_items ci USING collections c
         WHERE ci.collection_id = c.id AND c.kind = 'tmdb' AND ci.item_id = ANY($1)",
    ] {
        sqlx::query(sql)
            .bind(&movies)
            .execute(pool)
            .await
            .map_err(|e| PrismError::Database(format!("unfile movie: {e}")))?;
    }
    sqlx::query(
        "UPDATE media_items
         SET item_kind = 'unclassified_video', client_tab = 'pending',
             identification_state = 'uncategorized', external_ids = '{}'::jsonb,
             original_title = NULL, overview = NULL, release_date = NULL, year = NULL,
             rating_community = NULL, poster_artifact_id = NULL, backdrop_artifact_id = NULL,
             updated_at = NOW()
         WHERE id = ANY($1)",
    )
    .bind(&movies)
    .execute(pool)
    .await
    .map_err(|e| PrismError::Database(format!("unfile movie: {e}")))?;
    debug!(
        count = movies.len(),
        "show extras filed as movies were unfiled"
    );
    Ok(())
}

/// True when a folder on the path holds extras (`Featurettes/`, `Behind the Scenes/`, ...).
pub(super) fn in_extras_folder(relative_path: &str) -> bool {
    const EXTRAS: [&str; 10] = [
        "featurettes",
        "featurette",
        "extras",
        "behind the scenes",
        "deleted scenes",
        "interviews",
        "trailers",
        "shorts",
        "bonus",
        "specials",
    ];
    let mut folders: Vec<&str> = relative_path.split('/').collect();
    folders.pop();
    folders
        .iter()
        .any(|f| EXTRAS.contains(&f.trim().to_lowercase().as_str()))
}

/// `mystery_clip_01.mp4` → `mystery clip 01`; `Clip #16.mkv` → `Clip #16`.
fn readable_name(filename: &str) -> String {
    let stem = crate::ingest::file_stem_title(filename).replace(['_', '.'], " ");
    let words: Vec<&str> = stem.split_whitespace().collect();
    if words.is_empty() {
        filename.to_string()
    } else {
        words.join(" ")
    }
}

/// A parsed title as a person would write it: an all-lowercase name (`avatar`) is capitalized.
fn display_title(clean: &str) -> String {
    let t = clean.trim();
    if t.chars().any(|c| c.is_uppercase()) {
        return t.to_string();
    }
    t.split_whitespace()
        .map(|w| {
            let mut cs = w.chars();
            match cs.next() {
                Some(f) => f.to_uppercase().chain(cs).collect(),
                None => String::new(),
            }
        })
        .collect::<Vec<String>>()
        .join(" ")
}

/// Returns true when a non-`SxxExx` video should NOT be auto-matched as a Movie because either:
/// - every library it belongs to is a TV-only library (`content_type = 'tv'`), or
/// - sibling video files in the same folder tree are TV episodes (`SxxExx` / `NxNN`), as happens
///   with behind-the-scenes clips and disc extras sitting next to a show's episodes.
async fn is_in_tv_only_library_or_show_folder(
    state: &WorkerState,
    source_id: Uuid,
    relative_path: &str,
    pending_items: &[(Uuid, Uuid)],
) -> bool {
    let lib_ids: Vec<Uuid> = pending_items.iter().map(|(_, lib_id)| *lib_id).collect();
    if !lib_ids.is_empty() {
        if let Ok(types) =
            sqlx::query_scalar::<_, String>("SELECT content_type FROM libraries WHERE id = ANY($1)")
                .bind(&lib_ids)
                .fetch_all(state.db.pool())
                .await
        {
            if !types.is_empty() && types.iter().all(|t| t == "tv") {
                return true;
            }
        }
    }

    // Check immediate parent directory (if any) for sibling SxxExx video episodes.
    if let Some((parent, _)) = relative_path.rsplit_once('/') {
        if !parent.is_empty() {
            let prefix = format!("{parent}/%");
            if let Ok(siblings) = sqlx::query_as::<_, (String, String)>(
                r#"
                SELECT filename, relative_path
                FROM source_objects
                WHERE source_id = $1
                  AND detected_kind = 'video'
                  AND relative_path LIKE $2
                  AND relative_path <> $3
                LIMIT 50
                "#,
            )
            .bind(source_id)
            .bind(&prefix)
            .bind(relative_path)
            .fetch_all(state.db.pool())
            .await
            {
                // A numbered episode (`S01E02`, `1x02`, a bare number in a season folder); a
                // dated recording or anime-style number next to it says less.
                if siblings.iter().any(|(fname, rel)| {
                    let p = parse_video_filename(fname, Some(rel));
                    p.inferred_kind == ItemKind::Episode
                        && p.season_number.is_some()
                        && !p.looks_ambiguous
                }) {
                    return true;
                }
            }
        }
    }

    false
}

#[cfg(test)]
mod tests {
    use super::adopt_embedded_release_year;
    use super::{display_title, in_extras_folder, readable_name};
    use prism_media::{parse_video_filename, MediaProbeResult};
    use serde_json::json;

    #[test]
    fn unidentified_videos_read_without_extension_or_separators() {
        assert_eq!(readable_name("mystery_clip_01.mp4"), "mystery clip 01");
        assert_eq!(readable_name("Clip #16.mkv"), "Clip #16");
        assert_eq!(
            readable_name("The Vampire Report - Special Edition.mkv"),
            "The Vampire Report - Special Edition"
        );
    }

    #[test]
    fn lowercase_names_are_capitalized() {
        assert_eq!(display_title("avatar"), "Avatar");
        assert_eq!(display_title("the dark knight"), "The Dark Knight");
        assert_eq!(display_title("WALL-E"), "WALL-E");
    }

    #[test]
    fn extras_folders_are_recognized() {
        assert!(in_extras_folder(
            "TV Shows/Trueblood/Featurettes/Making Of.mkv"
        ));
        assert!(!in_extras_folder("Movies/avatar.mp4"));
    }

    #[test]
    fn embedded_release_year_fills_missing_video_year_without_overwriting_filename_year() {
        let probe = MediaProbeResult {
            raw_json: json!({"format": {"tags": {"release_date": "2009-10-23"}}}),
            ..Default::default()
        };
        let mut missing = parse_video_filename("Moon.mkv", None);
        adopt_embedded_release_year(&mut missing, Some(&probe));
        assert_eq!(missing.year, Some(2009));

        let mut named = parse_video_filename("Moon.2010.mkv", None);
        adopt_embedded_release_year(&mut named, Some(&probe));
        assert_eq!(named.year, Some(2010));
    }
}
