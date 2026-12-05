//! Listen > Music shelves: artists and recently used playlists.

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::dto::MediaItemSummaryDto;
use crate::phase3::PlaylistDto;

/// An album artist with what the library holds by them.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ArtistSummaryDto {
    pub name: String,
    pub album_count: i64,
    pub track_count: i64,
    /// The artist's photo, when a catalog had one.
    pub picture_artifact_id: Option<Uuid>,
    /// The cover of their newest album: the stand-in when there is no photo.
    pub cover_artifact_id: Option<Uuid>,
}

/// One artist: their albums, newest first, and every track on them.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ArtistDetailResponse {
    pub artist: ArtistSummaryDto,
    pub albums: Vec<MediaItemSummaryDto>,
    pub tracks: Vec<MediaItemSummaryDto>,
}

/// A genre in Listen > Browse, with up to four covers from it.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct GenreSummaryDto {
    pub name: String,
    pub album_count: i64,
    pub track_count: i64,
    pub cover_artifact_ids: Vec<Uuid>,
}

/// A playlist on the Music shelf, with up to four covers of what it holds for its artwork.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PlaylistShelfDto {
    pub playlist: PlaylistDto,
    pub cover_artifact_ids: Vec<Uuid>,
}
