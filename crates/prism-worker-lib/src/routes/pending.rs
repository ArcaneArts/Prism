//! `GET /api/v1/pending`: files that still need identifying, with what ingest made of them and the
//! strongest suggestion, so Import → Pending can offer a one-click accept. Files that belong
//! together (one show's episodes, one album's songs) carry a group, and the bulk actions accept
//! many suggestions or name a whole group at once.

use std::path::Path;

use axum::extract::State;
use axum::Json;
use prism_core::{ItemKind, PrismError};
use prism_db::repos::{catalog as catalog_repo, fingerprints as fp_repo};
use prism_media::{comparable_title, parse_video_filename};
use prism_protocol::{
    ApplySuggestionsRequest, BulkFailureDto, BulkResultDto, IdentifyGroupRequest,
    IdentifyItemRequest, PendingObjectDto,
};
use uuid::Uuid;

use crate::auth::AuthUser;
use crate::error::AppResult;
use crate::identifier::apply_identification_to_item;
use crate::routes::catalog::{parse_detected_kind, parse_item_kind, parse_processing_state};
use crate::routes::fingerprints::{
    apply_one_suggestion, ensure_object_visible, suggestion_dto, writable_pending_items,
};
use crate::state::WorkerState;

/// Placeholder artists ingest files untagged music under; they say nothing to search with.
const PLACEHOLDER_ARTISTS: [&str; 2] = ["Unknown Artist", "Various Artists"];

/// Most files one bulk request may name.
const MAX_BULK: usize = 500;

/// A file's group: `(key, label, season, episode)`.
struct Group {
    key: String,
    label: String,
    season: Option<i32>,
    episode: Option<i32>,
}

/// One show's episodes share the show's name; one album's songs share the album (by its tag, or
/// else their folder). A song's "album" named after the song itself is a single, or a guess from
/// an untagged file: it groups by folder.
fn group_for(
    detected_kind: &str,
    filename: &str,
    relative_path: &str,
    title: Option<&str>,
    artist: Option<&str>,
    album: Option<&str>,
) -> Option<Group> {
    match detected_kind {
        "video" => {
            let parsed = parse_video_filename(filename, Some(relative_path));
            if parsed.inferred_kind != ItemKind::Episode || parsed.looks_like_extra {
                return None;
            }
            let key = comparable_title(&parsed.clean_title);
            (!key.is_empty()).then(|| Group {
                key: format!("show:{key}"),
                label: parsed.clean_title.clone(),
                season: parsed.season_number,
                episode: parsed.episode_number,
            })
        }
        "audio" => {
            let own_title = title.map(comparable_title);
            if let Some(album) = album
                .map(str::trim)
                .filter(|a| !a.is_empty() && Some(comparable_title(a)) != own_title)
            {
                let by = artist.map(comparable_title).unwrap_or_default();
                return Some(Group {
                    key: format!("album:{}|{by}", comparable_title(album)),
                    label: match artist {
                        Some(a) => format!("{album} · {a}"),
                        None => album.to_string(),
                    },
                    season: None,
                    episode: None,
                });
            }
            let folder = Path::new(relative_path).parent()?;
            let name = folder.file_name()?.to_str()?.trim();
            (!name.is_empty()).then(|| Group {
                key: format!("folder:{}", folder.to_string_lossy().to_lowercase()),
                label: name.to_string(),
                season: None,
                episode: None,
            })
        }
        _ => None,
    }
}

pub async fn list_pending(
    State(state): State<WorkerState>,
    auth: AuthUser,
) -> AppResult<Json<Vec<PendingObjectDto>>> {
    let lib_ids = state.accessible_library_ids(&auth.user).await?;
    if auth.restrictions(&state).await?.is_restricted() {
        return Ok(Json(Vec::new()));
    }
    let pool = state.db.pool();
    let rows = catalog_repo::list_pending_objects_for_libraries(pool, &lib_ids).await?;
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        let top_suggestion = if r.suggestion_count > 0 {
            fp_repo::list_suggestions(pool, r.source_object_id)
                .await?
                .first()
                .map(suggestion_dto)
        } else {
            None
        };
        let guess_artist = r
            .guess_artist
            .filter(|a| !a.trim().is_empty() && !PLACEHOLDER_ARTISTS.contains(&a.as_str()));
        let group = group_for(
            &r.detected_kind,
            &r.filename,
            &r.relative_path,
            r.guess_title.as_deref(),
            guess_artist.as_deref(),
            r.guess_album.as_deref(),
        );
        out.push(PendingObjectDto {
            source_object_id: r.source_object_id,
            item_id: r.item_id,
            library_id: r.library_id,
            source_id: r.source_id,
            filename: r.filename,
            relative_path: r.relative_path,
            size_bytes: r.size_bytes,
            detected_kind: parse_detected_kind(&r.detected_kind),
            processing_state: parse_processing_state(&r.processing_state),
            processing_error: r.processing_error,
            discovered_at: r.discovered_at,
            suggestion_count: r.suggestion_count,
            item_kind: r.item_kind.as_deref().map(parse_item_kind),
            guess_title: r.guess_title,
            guess_artist,
            top_suggestion,
            group_key: group.as_ref().map(|g| g.key.clone()),
            group_label: group.as_ref().map(|g| g.label.clone()),
            season_number: group.as_ref().and_then(|g| g.season),
            episode_number: group.as_ref().and_then(|g| g.episode),
        });
    }
    Ok(Json(out))
}

fn too_many(n: usize) -> AppResult<()> {
    if n > MAX_BULK {
        return Err(PrismError::BadRequest(format!("at most {MAX_BULK} files at once")).into());
    }
    Ok(())
}

/// `POST /api/v1/pending/apply-suggestions`: accepts the named suggestion for each file. A file
/// that fails is reported and the rest go ahead.
pub async fn apply_suggestions(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Json(req): Json<ApplySuggestionsRequest>,
) -> AppResult<Json<BulkResultDto>> {
    too_many(req.picks.len())?;
    let mut result = BulkResultDto::default();
    for pick in req.picks {
        match apply_one_suggestion(&state, &auth, pick.source_object_id, pick.suggestion_id).await {
            Ok(ids) => result.identified.extend(ids),
            Err(e) => result.failed.push(BulkFailureDto {
                source_object_id: pick.source_object_id,
                error: e.0.to_string(),
            }),
        }
    }
    Ok(Json(result))
}

/// `POST /api/v1/pending/identify-group`: names every file as the one title. A show's episodes
/// keep the season and episode their names give (a file with no episode number is reported).
pub async fn identify_group(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Json(req): Json<IdentifyGroupRequest>,
) -> AppResult<Json<BulkResultDto>> {
    too_many(req.source_object_ids.len())?;
    let mut result = BulkResultDto::default();
    for source_object_id in req.source_object_ids.iter().copied() {
        match identify_one(&state, &auth, source_object_id, &req).await {
            Ok(ids) => result.identified.extend(ids),
            Err(e) => result.failed.push(BulkFailureDto {
                source_object_id,
                error: e.0.to_string(),
            }),
        }
    }
    Ok(Json(result))
}

async fn identify_one(
    state: &WorkerState,
    auth: &AuthUser,
    source_object_id: Uuid,
    req: &IdentifyGroupRequest,
) -> AppResult<Vec<Uuid>> {
    ensure_object_visible(state, auth, source_object_id).await?;
    let obj = catalog_repo::get_source_object(state.db.pool(), source_object_id)
        .await?
        .ok_or_else(|| PrismError::NotFound("source object not found".into()))?;
    let episodic = matches!(req.item_kind, ItemKind::Episode | ItemKind::Series);
    let (season, episode) = if episodic {
        let parsed = parse_video_filename(&obj.filename, Some(&obj.relative_path));
        let episode = parsed.episode_number.ok_or_else(|| {
            PrismError::BadRequest(format!("no episode number in {}", obj.filename))
        })?;
        (Some(parsed.season_number.unwrap_or(1)), Some(episode))
    } else {
        (None, None)
    };
    let identify = IdentifyItemRequest {
        provider: req.provider.clone(),
        external_id: req.external_id.clone(),
        item_kind: if episodic {
            ItemKind::Episode
        } else {
            req.item_kind
        },
        title: req.title.clone(),
        year: req.year,
        season_number: season,
        episode_number: episode,
        person: None,
    };
    let mut identified = Vec::new();
    for item_id in writable_pending_items(state, auth, source_object_id).await? {
        identified.push(apply_identification_to_item(state, item_id, &identify, true).await?);
    }
    if matches!(identify.item_kind, ItemKind::Movie | ItemKind::Episode) {
        if let Err(e) = crate::identifier::adopt_waiting_extras(state, &obj).await {
            tracing::warn!(%source_object_id, error = %e, "couldn't attach waiting extras");
        }
    }
    Ok(identified)
}

#[cfg(test)]
mod tests {
    use super::group_for;

    #[test]
    fn episodes_group_by_show_and_songs_by_album_or_folder() {
        let a = group_for(
            "video",
            "Comet Watch S01E02.mkv",
            "TV/Comet Watch/Comet Watch S01E02.mkv",
            None,
            None,
            None,
        )
        .unwrap();
        let b = group_for(
            "video",
            "comet.watch.s02e05.mkv",
            "Downloads/comet.watch.s02e05.mkv",
            None,
            None,
            None,
        )
        .unwrap();
        assert_eq!(a.key, b.key);
        assert_eq!((a.season, a.episode), (Some(1), Some(2)));
        assert_eq!((b.season, b.episode), (Some(2), Some(5)));
        assert!(group_for(
            "video",
            "Heat (1995).mkv",
            "Movies/Heat (1995).mkv",
            None,
            None,
            None
        )
        .is_none());

        let tagged = group_for(
            "audio",
            "01.mp3",
            "Music/x/01.mp3",
            Some("First Light"),
            Some("Lumen Choir"),
            Some("Daybreak"),
        )
        .unwrap();
        assert_eq!(tagged.label, "Daybreak · Lumen Choir");
        let untagged = group_for(
            "audio",
            "01 - One.mp3",
            "Music/Rumours (1977)/01 - One.mp3",
            None,
            None,
            None,
        )
        .unwrap();
        // An untagged single's album is its own title: it goes by folder, with the folder's songs.
        let other = group_for(
            "audio",
            "02 - Two.mp3",
            "Music/Rumours (1977)/02 - Two.mp3",
            Some("Two"),
            None,
            Some("Two"),
        )
        .unwrap();
        assert_eq!(untagged.key, other.key);
        assert_eq!(untagged.label, "Rumours (1977)");
    }
}
