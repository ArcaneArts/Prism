//! Review tools: editing an item's details and artwork, and acting on many Pending files at once.

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use prism_core::ItemKind;

/// `PATCH /api/v1/items/{id}/metadata`. Absent fields stay; `null` clears one that can be empty.
/// Fields that don't belong to the item's kind are refused.
///
/// Saving locks the item (`metadata_locked`), so rescans and online matching leave it alone,
/// unless `locked` says otherwise. A request with only `locked` just sets the lock.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ToSchema)]
pub struct UpdateItemMetadataRequest {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default, deserialize_with = "crate::double_option")]
    #[schema(value_type = Option<i32>, nullable)]
    pub year: Option<Option<i32>>,
    #[serde(default, deserialize_with = "crate::double_option")]
    #[schema(value_type = Option<String>, nullable)]
    pub overview: Option<Option<String>>,
    /// Films and shows.
    #[serde(default, deserialize_with = "crate::double_option")]
    #[schema(value_type = Option<String>, nullable)]
    pub original_title: Option<Option<String>>,
    /// Audiobooks and ebooks.
    #[serde(default, deserialize_with = "crate::double_option")]
    #[schema(value_type = Option<String>, nullable)]
    pub author: Option<Option<String>>,
    /// Audiobooks.
    #[serde(default, deserialize_with = "crate::double_option")]
    #[schema(value_type = Option<String>, nullable)]
    pub narrator: Option<Option<String>>,
    /// Audiobooks and ebooks.
    #[serde(default, deserialize_with = "crate::double_option")]
    #[schema(value_type = Option<String>, nullable)]
    pub series_name: Option<Option<String>>,
    #[serde(default, deserialize_with = "crate::double_option")]
    #[schema(value_type = Option<f32>, nullable)]
    pub series_index: Option<Option<f32>>,
    /// Songs and albums.
    #[serde(default, deserialize_with = "crate::double_option")]
    #[schema(value_type = Option<String>, nullable)]
    pub artist: Option<Option<String>>,
    /// Songs.
    #[serde(default, deserialize_with = "crate::double_option")]
    #[schema(value_type = Option<i32>, nullable)]
    pub track_number: Option<Option<i32>>,
    #[serde(default, deserialize_with = "crate::double_option")]
    #[schema(value_type = Option<i32>, nullable)]
    pub disc_number: Option<Option<i32>>,
    /// Podcast episodes.
    #[serde(default, deserialize_with = "crate::double_option")]
    #[schema(value_type = Option<String>, nullable)]
    pub show_name: Option<Option<String>>,
    #[serde(default, deserialize_with = "crate::double_option")]
    #[schema(value_type = Option<i32>, nullable)]
    pub season_number: Option<Option<i32>>,
    #[serde(default, deserialize_with = "crate::double_option")]
    #[schema(value_type = Option<i32>, nullable)]
    pub episode_number: Option<Option<i32>>,
    /// A stored picture (`POST /api/v1/images` or `POST /api/v1/items/{id}/artwork`).
    #[serde(default, deserialize_with = "crate::double_option")]
    #[schema(value_type = Option<Uuid>, nullable)]
    pub poster_artifact_id: Option<Option<Uuid>>,
    #[serde(default, deserialize_with = "crate::double_option")]
    #[schema(value_type = Option<Uuid>, nullable)]
    pub backdrop_artifact_id: Option<Option<Uuid>>,
    #[serde(default)]
    pub locked: Option<bool>,
}

/// Whether a picture is the cover (portrait or square) or the wide backdrop.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ArtworkSlot {
    Poster,
    Backdrop,
}

/// Artwork a catalog offers for an item (`GET /api/v1/items/{id}/artwork`).
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ArtworkCandidateDto {
    pub slot: ArtworkSlot,
    pub url: String,
    /// The catalog: "TMDB", "TVmaze", "Cover Art Archive", "Open Library", "Audible", "iTunes",
    /// "Deezer".
    pub source: String,
    #[serde(default)]
    pub width: Option<i32>,
    #[serde(default)]
    pub height: Option<i32>,
}

/// `POST /api/v1/items/{id}/artwork`: stores one of the item's candidates (the URL must be one
/// the last `GET` offered) and returns its picture id, to set with the metadata `PATCH`.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct FetchArtworkRequest {
    pub url: String,
}

/// One Pending file and the suggestion to accept for it.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct SuggestionPickDto {
    pub source_object_id: Uuid,
    pub suggestion_id: Uuid,
}

/// `POST /api/v1/pending/apply-suggestions`.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ApplySuggestionsRequest {
    pub picks: Vec<SuggestionPickDto>,
}

/// `POST /api/v1/pending/identify-group`: names every file of a group (one show's episodes) as
/// one title. Each episode keeps the season and episode its name gave it.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct IdentifyGroupRequest {
    pub source_object_ids: Vec<Uuid>,
    pub provider: String,
    pub external_id: String,
    pub item_kind: ItemKind,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub year: Option<i32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct BulkFailureDto {
    pub source_object_id: Uuid,
    pub error: String,
}

/// What a bulk action did: the files it identified and the ones it couldn't, with why.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ToSchema)]
pub struct BulkResultDto {
    pub identified: Vec<Uuid>,
    pub failed: Vec<BulkFailureDto>,
}
