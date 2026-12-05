//! Automatic identification of video files: a local `.nfo`, an explicit `{tmdb-…}` id in the
//! name, or a confident TMDB search on the parsed name. Without a TMDB key, episodes are looked up
//! on TVmaze and movies are filed under their parsed name until a key allows a real match.

use std::path::Path;

use prism_core::{ItemKind, PrismError, ProcessingState, Result};
use prism_db::repos::catalog as catalog_repo;
use prism_media::{
    movie_runtime_plausible, parse_nfo_xml, parse_video_filename, select_confident_match,
    MediaProbeResult,
};
use prism_protocol::{IdentifyItemRequest, ServerEvent};
use tracing::debug;
use uuid::Uuid;

use super::apply::set_content_rating;
use super::sources::VideoSource;
use super::{apply_identification_to_item, build_tmdb_client};
use crate::state::WorkerState;

/// Identifies the object's pending items from TMDB and records the outcome. With `hand_off` (a
/// cloud-only video identified by name only) its content work is then handed to the cloud lane.
pub(super) async fn identify_video(
    state: &WorkerState,
    obj: &catalog_repo::SourceObjectRow,
    local_full: Option<&Path>,
    probe_opt: Option<&MediaProbeResult>,
    pending_items: &[(Uuid, Uuid)],
    hand_off: bool,
) -> Result<()> {
    // Check optional local .nfo sidecar first
    let nfo_meta = if let Some(lp) = local_full {
        crate::cloud_files::read_small_text(&lp.with_extension("nfo"))
            .await
            .and_then(|xml| parse_nfo_xml(&xml))
    } else {
        None
    };

    let parsed = parse_video_filename(&obj.filename, Some(&obj.relative_path));
    let tmdb_opt = build_tmdb_client(state).await?;

    let mut matched_any = false;
    if let Some(nfo) = nfo_meta {
        if let Some(tmdb_id) = nfo.tmdb_id {
            let kind = nfo.kind.unwrap_or(parsed.inferred_kind);
            let nfo_rating = nfo.content_rating.clone();
            // An episode NFO's `<title>` names the episode; the series comes from `<showtitle>`
            // or, failing that, the parsed file/folder name.
            let (req_title, episode_title) = if kind == ItemKind::Episode {
                let show = nfo.show_title.clone().or_else(|| {
                    let t = parsed.clean_title.trim();
                    (!t.is_empty()).then(|| t.to_string())
                });
                (show, nfo.title.clone())
            } else {
                (nfo.title, None)
            };
            let req = IdentifyItemRequest {
                provider: "tmdb".into(),
                external_id: tmdb_id,
                item_kind: kind,
                title: req_title,
                year: nfo.year.or(parsed.year),
                season_number: nfo.season_number.or(parsed.season_number),
                episode_number: nfo.episode_number.or(parsed.episode_number),
            };
            for (item_id, _) in pending_items {
                if let Ok(final_id) =
                    apply_identification_to_item(state, *item_id, &req, false).await
                {
                    matched_any = true;
                    // Local NFO metadata wins over the provider's (or the "Episode N" fallback).
                    if let Some(ref ep_title) = episode_title {
                        sqlx::query(
                            "UPDATE media_items SET title = $2, updated_at = NOW() WHERE id = $1",
                        )
                        .bind(final_id)
                        .bind(ep_title)
                        .execute(state.db.pool())
                        .await
                        .map_err(|e| {
                            PrismError::Database(format!("set NFO episode title failed: {e}"))
                        })?;
                    }
                    if let Some(ref cert) = nfo_rating {
                        set_content_rating(state, final_id, cert).await?;
                    }
                }
            }
        }
    } else if let Some(ref explicit_id) = parsed.explicit_tmdb_id {
        if !parsed.looks_like_extra {
            let req = IdentifyItemRequest {
                provider: "tmdb".into(),
                external_id: explicit_id.clone(),
                item_kind: parsed.inferred_kind,
                title: Some(parsed.clean_title.clone()),
                year: parsed.year,
                season_number: parsed.season_number,
                episode_number: parsed.episode_number,
            };
            for (item_id, _) in pending_items {
                if apply_identification_to_item(state, *item_id, &req, false)
                    .await
                    .is_ok()
                {
                    matched_any = true;
                }
            }
        }
    } else if !parsed.looks_ambiguous && !parsed.looks_like_extra {
        if let Some(ref tmdb) = tmdb_opt {
            // Never auto-match a non-SxxExx clip as a Movie if it lives in a TV library or
            // alongside SxxExx sibling episodes (e.g. show extras/behind-the-scenes clips).
            let blocked_as_tv_extra = if parsed.inferred_kind == ItemKind::Movie {
                is_in_tv_only_library_or_show_folder(
                    state,
                    obj.source_id,
                    &obj.relative_path,
                    pending_items,
                )
                .await
            } else {
                false
            };

            if !blocked_as_tv_extra {
                let candidates = match parsed.inferred_kind {
                    ItemKind::Episode => tmdb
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
                if let Some(best) = select_confident_match(&parsed, &candidates).cloned() {
                    // For automatic Movie matches, verify probed runtime against TMDB's runtime
                    // before committing so short extras/featurettes never pollute Movies.
                    let runtime_ok = if best.item_kind == ItemKind::Movie {
                        let probe_ms = probe_opt.as_ref().and_then(|p| p.duration_ms);
                        if probe_ms.is_some() {
                            match tmdb.get_movie_details(&best.external_id).await {
                                Ok(d) => movie_runtime_plausible(
                                    probe_ms,
                                    d.runtime_ms,
                                    parsed.year.is_some(),
                                ),
                                Err(_) => true,
                            }
                        } else {
                            true
                        }
                    } else {
                        true
                    };

                    if runtime_ok {
                        let req = IdentifyItemRequest {
                            provider: best.provider,
                            external_id: best.external_id,
                            item_kind: best.item_kind,
                            title: Some(best.title),
                            year: best.year,
                            season_number: best.season_number,
                            episode_number: best.episode_number,
                        };
                        for (item_id, _) in pending_items {
                            if apply_identification_to_item(state, *item_id, &req, false)
                                .await
                                .is_ok()
                            {
                                matched_any = true;
                            }
                        }
                    } else {
                        debug!(
                            source_object_id = %obj.id,
                            filename = %obj.filename,
                            candidate = %best.title,
                            "rejected auto movie match due to runtime mismatch; leaving in Pending"
                        );
                    }
                }
            }
        } else {
            let duration_ms = probe_opt.and_then(|p| p.duration_ms);
            matched_any =
                identify_without_tmdb(state, obj, &parsed, duration_ms, pending_items).await?;
        }
    }

    let final_state = if matched_any {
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

/// Identification without a TMDB key. An episode is matched on TVmaze with the same confidence
/// rules as TMDB. A movie (not a show's extra) is filed as a movie under its parsed title and
/// year, so it reads like a film rather than a file name; once a TMDB key is set, re-identify
/// upgrades it to a real match.
async fn identify_without_tmdb(
    state: &WorkerState,
    obj: &catalog_repo::SourceObjectRow,
    parsed: &prism_media::ParsedVideoName,
    duration_ms: Option<i64>,
    pending_items: &[(Uuid, Uuid)],
) -> Result<bool> {
    let req = match parsed.inferred_kind {
        ItemKind::Episode => {
            let Some(tvmaze) = VideoSource::for_provider(state, "tvmaze").await else {
                return Ok(false);
            };
            let candidates = tvmaze
                .search_tv(
                    &parsed.clean_title,
                    parsed.year,
                    parsed.season_number,
                    parsed.episode_number,
                )
                .await;
            let Some(best) = select_confident_match(parsed, &candidates).cloned() else {
                return Ok(false);
            };
            IdentifyItemRequest {
                provider: best.provider,
                external_id: best.external_id,
                item_kind: ItemKind::Episode,
                title: Some(best.title),
                year: best.year,
                season_number: parsed.season_number,
                episode_number: parsed.episode_number,
            }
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
            IdentifyItemRequest {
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
            }
        }
        _ => return Ok(false),
    };
    let mut matched = false;
    for (item_id, _) in pending_items {
        if apply_identification_to_item(state, *item_id, &req, false)
            .await
            .is_ok()
        {
            matched = true;
        }
    }
    Ok(matched)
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
fn in_extras_folder(relative_path: &str) -> bool {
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
                if siblings.iter().any(|(fname, rel)| {
                    parse_video_filename(fname, Some(rel)).inferred_kind == ItemKind::Episode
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
    use super::{display_title, in_extras_folder, readable_name};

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
}
