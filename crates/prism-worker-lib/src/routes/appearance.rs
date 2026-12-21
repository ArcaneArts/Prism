//! Pictures and colors for libraries and users, and the library stats their cards show.

use std::collections::HashMap;

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::Json;
use prism_core::{ArtifactKind, PrismError};
use prism_db::repos::{catalog as catalog_repo, storage as storage_repo, users as users_repo};
use prism_protocol::{
    ImageUploadResponse, ItemKindCountDto, LibraryDto, LibrarySourceStatsDto, LibraryStatsDto,
    UpdateAppearanceRequest, UpdateLibraryRequest, UserDto,
};
use uuid::Uuid;

use crate::auth::{AdminUser, AuthUser};
use crate::error::AppResult;
use crate::ingest::artwork::cache_inline_artwork;
use crate::routes::admin::build_library_dto;
use crate::routes::catalog::parse_item_kind;
use crate::routes::info_auth::user_row_to_dto;
use crate::state::WorkerState;

/// Largest picture accepted (a phone photo fits).
pub const MAX_IMAGE_BYTES: usize = 12 * 1024 * 1024;

/// The image type, read from the file's first bytes (the declared type isn't trusted).
fn sniff_image(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("image/gif")
    } else {
        None
    }
}

/// `#rrggbb`, lowercased; anything else is refused.
fn normalize_color(color: &str) -> prism_core::Result<String> {
    let c = color.trim();
    let hex = c.strip_prefix('#').unwrap_or(c);
    if hex.len() == 6 && hex.chars().all(|ch| ch.is_ascii_hexdigit()) {
        Ok(format!("#{}", hex.to_ascii_lowercase()))
    } else {
        Err(PrismError::BadRequest(format!(
            "color must look like #rrggbb, got '{color}'"
        )))
    }
}

/// Checks a color patch: `None` leaves it, `Some(None)` clears it, `Some(Some(c))` sets it.
pub(crate) fn color_patch(
    color: Option<Option<String>>,
) -> prism_core::Result<Option<Option<String>>> {
    match color {
        Some(Some(c)) if !c.trim().is_empty() => Ok(Some(Some(normalize_color(&c)?))),
        Some(_) => Ok(Some(None)),
        None => Ok(None),
    }
}

/// A picture patch must name a stored picture.
pub(crate) async fn check_picture(
    state: &WorkerState,
    id: Option<Option<Uuid>>,
) -> prism_core::Result<()> {
    if let Some(Some(id)) = id {
        catalog_repo::get_content_artifact(state.db.pool(), id)
            .await?
            .filter(|artifact| !artifact.is_trickplay())
            .ok_or_else(|| PrismError::BadRequest(format!("picture {id} not found")))?;
    }
    Ok(())
}

/// Stores an uploaded picture (PNG, JPEG, WebP or GIF) and returns its artifact id. The same
/// picture uploaded twice is stored once.
pub async fn upload_image(
    State(state): State<WorkerState>,
    _auth: AuthUser,
    body: Bytes,
) -> AppResult<Json<ImageUploadResponse>> {
    if body.is_empty() {
        return Err(PrismError::BadRequest("empty image".into()).into());
    }
    if body.len() > MAX_IMAGE_BYTES {
        return Err(PrismError::BadRequest("image is larger than 12 MB".into()).into());
    }
    let mime = sniff_image(&body)
        .ok_or_else(|| PrismError::BadRequest("not a PNG, JPEG, WebP or GIF image".into()))?;
    let fingerprint = format!("picture:{}", blake3::hash(&body).to_hex());
    let artifact_id =
        cache_inline_artwork(&state, &fingerprint, ArtifactKind::Picture, mime, &body).await?;
    Ok(Json(ImageUploadResponse { artifact_id }))
}

async fn apply_appearance(
    state: &WorkerState,
    user_id: Uuid,
    req: UpdateAppearanceRequest,
) -> AppResult<Json<UserDto>> {
    let name = req.display_name.as_deref().map(str::trim);
    if name == Some("") {
        return Err(PrismError::BadRequest("display name can't be empty".into()).into());
    }
    check_picture(state, req.avatar_artifact_id).await?;
    let color = color_patch(req.color)?;
    let row = users_repo::update_user_appearance(
        state.db.pool(),
        user_id,
        name,
        req.avatar_artifact_id,
        color.as_ref().map(|c| c.as_deref()),
    )
    .await?;
    Ok(Json(user_row_to_dto(&row)))
}

/// The signed-in account's own name, profile picture and color. A kids or parental profile
/// can't change them.
pub async fn update_me(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Json(req): Json<UpdateAppearanceRequest>,
) -> AppResult<Json<UserDto>> {
    if auth.active_profile_id(&state).await?.is_some() {
        return Err(
            PrismError::Forbidden("switch to the main profile to edit the account".into()).into(),
        );
    }
    apply_appearance(&state, auth.user.id, req).await
}

/// An admin sets another user's name, profile picture or color.
pub async fn update_user_appearance(
    State(state): State<WorkerState>,
    _admin: AdminUser,
    Path(user_id): Path<Uuid>,
    Json(req): Json<UpdateAppearanceRequest>,
) -> AppResult<Json<UserDto>> {
    apply_appearance(&state, user_id, req).await
}

pub async fn update_library(
    State(state): State<WorkerState>,
    _admin: AdminUser,
    Path(library_id): Path<Uuid>,
    Json(req): Json<UpdateLibraryRequest>,
) -> AppResult<Json<LibraryDto>> {
    let name = req.name.as_deref().map(str::trim);
    if name == Some("") {
        return Err(PrismError::BadRequest("library name can't be empty".into()).into());
    }
    check_picture(&state, req.image_artifact_id).await?;
    let color = color_patch(req.color)?;
    let description = req
        .description
        .map(|d| d.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()));
    let row = storage_repo::update_library(
        state.db.pool(),
        library_id,
        name,
        req.content_type,
        description.as_ref().map(|d| d.as_deref()),
        req.image_artifact_id,
        color.as_ref().map(|c| c.as_deref()),
    )
    .await?;
    let dto = build_library_dto(
        &state,
        &row,
        Some(prism_core::LibraryAccessLevel::ReadWrite),
    )
    .await?;
    Ok(Json(dto))
}

/// Every library's files, size, items by kind and pending count, for the library cards.
pub async fn library_stats(
    State(state): State<WorkerState>,
    _admin: AdminUser,
) -> AppResult<Json<Vec<LibraryStatsDto>>> {
    let libs = storage_repo::list_all_libraries(state.db.pool()).await?;
    let sources = storage_repo::library_source_stats(state.db.pool()).await?;
    let kinds = storage_repo::library_kind_counts(state.db.pool()).await?;

    let mut out: HashMap<Uuid, LibraryStatsDto> = libs
        .iter()
        .map(|l| {
            (
                l.id,
                LibraryStatsDto {
                    library_id: l.id,
                    file_count: 0,
                    total_bytes: 0,
                    pending_count: 0,
                    items: Vec::new(),
                    sources: Vec::new(),
                },
            )
        })
        .collect();
    for s in sources {
        if let Some(stats) = out.get_mut(&s.library_id) {
            stats.file_count += s.file_count;
            stats.total_bytes += s.total_bytes;
            stats.sources.push(LibrarySourceStatsDto {
                source_id: s.source_id,
                file_count: s.file_count,
                total_bytes: s.total_bytes,
            });
        }
    }
    for k in kinds {
        if let Some(stats) = out.get_mut(&k.library_id) {
            stats.pending_count += k.pending;
            if k.count > 0 {
                stats.items.push(ItemKindCountDto {
                    item_kind: parse_item_kind(&k.item_kind),
                    count: k.count,
                });
            }
        }
    }
    let mut list: Vec<LibraryStatsDto> = libs
        .iter()
        .filter_map(|l| out.remove(&l.id))
        .map(|mut s| {
            s.items.sort_by(|a, b| b.count.cmp(&a.count));
            s
        })
        .collect();
    list.shrink_to_fit();
    Ok(Json(list))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_normalize_or_refuse() {
        assert_eq!(normalize_color("#8B5CF6").unwrap(), "#8b5cf6");
        assert_eq!(normalize_color("1ed760").unwrap(), "#1ed760");
        assert!(normalize_color("#fff").is_err());
        assert!(normalize_color("red").is_err());
        assert!(matches!(
            color_patch(Some(Some(" ".into()))),
            Ok(Some(None))
        ));
        assert!(matches!(color_patch(None), Ok(None)));
    }

    #[test]
    fn images_are_sniffed_by_content() {
        assert_eq!(sniff_image(b"\x89PNG\r\n\x1a\nrest"), Some("image/png"));
        assert_eq!(sniff_image(&[0xFF, 0xD8, 0xFF, 0xE0]), Some("image/jpeg"));
        assert_eq!(sniff_image(b"RIFF\0\0\0\0WEBPVP8 "), Some("image/webp"));
        assert_eq!(sniff_image(b"<svg></svg>"), None);
    }
}
