//! Phase 3 REST DTOs: profiles, playlists & smart playlists, history/stats, loudness,
//! annotations, bookshelves, reading goals, series progress, collections, markers and
//! opt-in identification helpers.

use chrono::{DateTime, Utc};
use prism_core::smart::{SmartRuleGroup, SmartSort};
use prism_core::ItemKind;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::dto::MediaItemSummaryDto;

// ---- Profiles ----------------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ProfileDto {
    pub id: Uuid,
    pub name: String,
    pub avatar: Option<String>,
    pub is_kids: bool,
    pub max_content_rating: Option<String>,
    pub allow_unrated: bool,
    pub max_bitrate_bps: Option<i64>,
    pub has_pin: bool,
    pub auto_skip_intro: bool,
    pub auto_skip_credits: bool,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct UpsertProfileRequest {
    pub name: String,
    pub avatar: Option<String>,
    #[serde(default)]
    pub is_kids: bool,
    pub max_content_rating: Option<String>,
    pub allow_unrated: Option<bool>,
    pub max_bitrate_bps: Option<i64>,
    /// 4–8 digit PIN; empty string clears it. Omit to leave unchanged.
    pub pin: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct SelectProfileRequest {
    /// `None` switches back to the account's main (unrestricted) profile.
    pub profile_id: Option<Uuid>,
    pub pin: Option<String>,
    /// Account password: required to leave a restricted profile for a less restricted one
    /// that has no PIN of its own (e.g. back to the main profile).
    #[serde(default)]
    pub password: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ProfileListResponse {
    pub active_profile_id: Option<Uuid>,
    pub profiles: Vec<ProfileDto>,
}

/// Restrictions in force for the current request (for UI hints; enforcement is server-side).
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct EffectiveRestrictionsDto {
    pub profile_id: Option<Uuid>,
    pub max_content_rating: Option<String>,
    pub allow_unrated: bool,
    pub max_bitrate_bps: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PlaybackPreferencesDto {
    pub auto_skip_intro: bool,
    pub auto_skip_credits: bool,
    /// `track`, `album` or `off`.
    pub normalization: String,
}

/// Per-user, per-item playback overrides (e.g. audiobook speed and skip silence).
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct UserItemPrefsDto {
    pub playback_rate: Option<f64>,
    pub skip_silence: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub audio_language: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subtitle_language: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct UpdateUserItemPrefsRequest {
    pub playback_rate: Option<f64>,
    pub skip_silence: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub audio_language: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subtitle_language: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expected_profile_key: Option<Uuid>,
}

// ---- Playlists ---------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum PlaylistKind {
    Manual,
    Smart,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum PlaylistVisibility {
    /// Owner and explicit collaborators only.
    Private,
    /// Same as private but listed as shared (collaborators can see it in their library).
    Shared,
    /// Every user on the worker can view it.
    Public,
}

impl PlaylistVisibility {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Private => "private",
            Self::Shared => "shared",
            Self::Public => "public",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "shared" => Self::Shared,
            "public" => Self::Public,
            _ => Self::Private,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PlaylistCollaboratorDto {
    pub user_id: Uuid,
    pub username: String,
    pub display_name: String,
    pub can_edit: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PlaylistDto {
    pub id: Uuid,
    pub owner_user_id: Uuid,
    pub owner_display_name: String,
    pub name: String,
    pub description: Option<String>,
    pub kind: PlaylistKind,
    pub visibility: PlaylistVisibility,
    pub smart_rules: Option<SmartRuleGroup>,
    pub smart_sort: Option<SmartSort>,
    pub smart_limit: Option<u32>,
    pub can_edit: bool,
    pub is_owner: bool,
    pub item_count: i64,
    pub total_duration_ms: i64,
    pub collaborators: Vec<PlaylistCollaboratorDto>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PlaylistEntryDto {
    /// Entry id (manual playlists); `None` for smart playlist results.
    pub entry_id: Option<Uuid>,
    pub position: i32,
    pub item: MediaItemSummaryDto,
    pub added_by_user_id: Option<Uuid>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PlaylistDetailResponse {
    pub playlist: PlaylistDto,
    pub entries: Vec<PlaylistEntryDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CreatePlaylistRequest {
    pub name: String,
    pub description: Option<String>,
    pub kind: PlaylistKind,
    pub visibility: Option<PlaylistVisibility>,
    pub smart_rules: Option<SmartRuleGroup>,
    pub smart_sort: Option<SmartSort>,
    pub smart_limit: Option<u32>,
    #[serde(default)]
    pub item_ids: Vec<Uuid>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct UpdatePlaylistRequest {
    pub name: Option<String>,
    pub description: Option<String>,
    pub visibility: Option<PlaylistVisibility>,
    pub smart_rules: Option<SmartRuleGroup>,
    pub smart_sort: Option<SmartSort>,
    pub smart_limit: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct AddPlaylistItemsRequest {
    pub item_ids: Vec<Uuid>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ReorderPlaylistRequest {
    pub entry_ids: Vec<Uuid>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct SetCollaboratorRequest {
    /// Username (case-insensitive) of another user on this worker.
    pub username: String,
    pub can_edit: bool,
}

/// Preview a smart rule set without saving it.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct SmartPlaylistPreviewRequest {
    pub rules: SmartRuleGroup,
    pub sort: Option<SmartSort>,
    pub limit: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct SetItemRatingRequest {
    /// 0–5 stars; omit to leave unchanged.
    pub rating: Option<i16>,
    pub favorite: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ItemRatingDto {
    pub rating: Option<i16>,
    pub favorite: bool,
}

// ---- History & stats ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PlayHistoryEntryDto {
    pub id: Uuid,
    pub item: MediaItemSummaryDto,
    pub context: String,
    pub started_at: DateTime<Utc>,
    pub ended_at: DateTime<Utc>,
    pub played_ms: i64,
    pub pages_read: i32,
    pub completed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct TopEntryDto {
    pub label: String,
    pub item_id: Option<Uuid>,
    pub play_count: i64,
    pub played_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ListeningStatsResponse {
    /// `week`, `month`, `year` or `all`.
    pub range: String,
    pub since: DateTime<Utc>,
    pub minutes_listened: i64,
    pub tracks_played: i64,
    pub top_artists: Vec<TopEntryDto>,
    pub top_tracks: Vec<TopEntryDto>,
}

// ---- Loudness ----------------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct LoudnessDto {
    /// `tags` (ReplayGain tags) or `r128` (measured by the worker).
    pub method: String,
    pub integrated_lufs: Option<f32>,
    pub true_peak_dbtp: Option<f32>,
    pub track_gain_db: Option<f32>,
    pub album_gain_db: Option<f32>,
}

// ---- Annotations -------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum AnnotationKind {
    Highlight,
    Bookmark,
    Note,
}

impl AnnotationKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Highlight => "highlight",
            Self::Bookmark => "bookmark",
            Self::Note => "note",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "bookmark" => Self::Bookmark,
            "note" => Self::Note,
            _ => Self::Highlight,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct PdfRectDto {
    /// Normalized 0..1 page coordinates.
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// Where an annotation lives inside the media.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AnnotationLocatorDto {
    EpubCfi {
        cfi_range: String,
    },
    PdfPage {
        page_number: i32,
        rects: Vec<PdfRectDto>,
    },
    AudioTime {
        position_ms: i64,
        end_position_ms: Option<i64>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct AnnotationDto {
    pub id: Uuid,
    pub item_id: Uuid,
    pub kind: AnnotationKind,
    pub locator: AnnotationLocatorDto,
    pub chapter_title: Option<String>,
    pub selected_text: Option<String>,
    pub note_markdown: Option<String>,
    pub color: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    /// Set for tombstones returned by incremental (`since`) sync.
    pub deleted_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CreateAnnotationRequest {
    /// Stable ID for a new annotation. Reuse only when retrying the same save.
    pub client_id: Option<Uuid>,
    /// Profile that authored the save, or the user ID for main.
    pub expected_profile_key: Option<Uuid>,
    pub kind: AnnotationKind,
    pub locator: AnnotationLocatorDto,
    pub chapter_title: Option<String>,
    pub selected_text: Option<String>,
    pub note_markdown: Option<String>,
    pub color: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct UpdateAnnotationRequest {
    /// Edit the revision that the reader saw. A newer revision returns 409.
    pub expected_updated_at: Option<DateTime<Utc>>,
    pub kind: Option<AnnotationKind>,
    pub note_markdown: Option<String>,
    pub color: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct AnnotationListResponse {
    pub annotations: Vec<AnnotationDto>,
    /// Pass back as `since` for incremental sync.
    pub server_time: DateTime<Utc>,
}

// ---- Bookshelves, goals & series ---------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct BookshelfDto {
    pub id: Uuid,
    pub name: String,
    pub description: Option<String>,
    pub item_count: i64,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct BookshelfDetailResponse {
    pub shelf: BookshelfDto,
    pub items: Vec<MediaItemSummaryDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct UpsertBookshelfRequest {
    pub name: String,
    pub description: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct BookshelfItemRequest {
    pub item_id: Uuid,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum GoalMetric {
    Books,
    Pages,
    Minutes,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum GoalPeriod {
    Day,
    Week,
    Month,
    Year,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ReadingGoalDto {
    pub id: Uuid,
    pub metric: GoalMetric,
    pub period: GoalPeriod,
    pub target: i32,
    pub current: i64,
    pub period_start: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct UpsertReadingGoalRequest {
    pub metric: GoalMetric,
    pub period: GoalPeriod,
    pub target: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct SeriesProgressDto {
    pub series_name: String,
    /// `ebook` or `audiobook`.
    pub kind: String,
    pub total_items: i64,
    pub completed_items: i64,
    pub in_progress_items: i64,
    pub next_item_id: Option<Uuid>,
    pub next_item_title: Option<String>,
    pub next_series_index: Option<f32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct RecordReadingSessionRequest {
    pub item_id: Uuid,
    #[serde(default)]
    pub pages_read: i32,
    #[serde(default)]
    pub played_ms: i64,
    #[serde(default)]
    pub completed: bool,
}

// ---- Collections & versions --------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CollectionDto {
    pub id: Uuid,
    pub name: String,
    pub overview: Option<String>,
    /// `manual` or `tmdb`.
    pub kind: String,
    pub tmdb_collection_id: Option<String>,
    pub poster_artifact_id: Option<Uuid>,
    pub backdrop_artifact_id: Option<Uuid>,
    /// Items the caller can see.
    pub item_count: i64,
    /// A picture someone chose; it replaces the 2x2 cover.
    #[serde(default)]
    pub image_artifact_id: Option<Uuid>,
    #[serde(default)]
    pub color: Option<String>,
    /// Who made it (`None` for collections Prism made).
    #[serde(default)]
    pub owner_user_id: Option<Uuid>,
    #[serde(default)]
    pub owner_name: Option<String>,
    /// The first four items the caller can see, in order: the 2x2 cover.
    #[serde(default)]
    pub cover: Vec<CollectionCoverDto>,
    /// The caller may rename, reorder, add to and delete it.
    #[serde(default)]
    pub can_edit: bool,
}

/// One tile of a collection's 2x2 cover.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CollectionCoverDto {
    pub item_id: Uuid,
    pub title: String,
    pub poster_artifact_id: Option<Uuid>,
}

/// `PATCH /api/v1/collections/{id}`: changes what's given; `null` clears a field.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ToSchema)]
pub struct UpdateCollectionRequest {
    pub name: Option<String>,
    #[serde(default, deserialize_with = "crate::double_option")]
    #[schema(value_type = Option<String>, nullable)]
    pub overview: Option<Option<String>>,
    #[serde(default, deserialize_with = "crate::double_option")]
    #[schema(value_type = Option<Uuid>, nullable)]
    pub image_artifact_id: Option<Option<Uuid>>,
    #[serde(default, deserialize_with = "crate::double_option")]
    #[schema(value_type = Option<String>, nullable)]
    pub color: Option<Option<String>>,
}

/// `PUT /api/v1/collections/{id}/order`: these items first, in this order.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ReorderCollectionRequest {
    pub item_ids: Vec<Uuid>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CollectionDetailResponse {
    pub collection: CollectionDto,
    pub items: Vec<MediaItemSummaryDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct UpsertCollectionRequest {
    pub name: String,
    pub overview: Option<String>,
    #[serde(default)]
    pub item_ids: Vec<Uuid>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CollectionItemRequest {
    pub item_id: Uuid,
    pub position: Option<i32>,
}

// ---- Markers -----------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum MarkerType {
    Intro,
    Credits,
    Recap,
    Preview,
}

impl MarkerType {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Intro => "intro",
            Self::Credits => "credits",
            Self::Recap => "recap",
            Self::Preview => "preview",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "intro" => Self::Intro,
            "credits" => Self::Credits,
            "recap" => Self::Recap,
            "preview" => Self::Preview,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct MediaMarkerDto {
    pub marker_type: MarkerType,
    pub start_ms: i64,
    pub end_ms: i64,
    /// `chapter`, `fingerprint` or `manual`.
    pub source: String,
    pub confidence: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct SetMarkerRequest {
    pub marker_type: MarkerType,
    pub start_ms: i64,
    pub end_ms: i64,
}

// ---- Opt-in identification helpers -------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct FeatureSettingsDto {
    /// Pure-Rust Chromaprint fingerprints + AcoustID lookups for unidentified audio.
    pub acoustid_enabled: bool,
    /// Never echoed back by the API (see `acoustid_key_configured`).
    pub acoustid_api_key: Option<String>,
    #[serde(default)]
    pub acoustid_key_configured: bool,
    /// Overrides the AcoustID API base URL (tests / self-hosted mirrors).
    pub acoustid_base_url: Option<String>,
    /// Keyframe perceptual hashing for unidentified video.
    pub keyframe_hashing_enabled: bool,
    pub intro_detection_enabled: bool,
    pub loudness_analysis_enabled: bool,
    pub tmdb_collection_grouping_enabled: bool,
    /// MusicBrainz / OpenLibrary lookups for music and ebooks whose files say too little.
    #[serde(default = "crate::default_true")]
    pub online_metadata_enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct UpdateFeatureSettingsRequest {
    pub acoustid_enabled: Option<bool>,
    /// `""` clears the stored key; omitted keeps it.
    pub acoustid_api_key: Option<String>,
    /// `""` restores the default AcoustID endpoint; omitted keeps it.
    pub acoustid_base_url: Option<String>,
    pub keyframe_hashing_enabled: Option<bool>,
    pub intro_detection_enabled: Option<bool>,
    pub loudness_analysis_enabled: Option<bool>,
    pub tmdb_collection_grouping_enabled: Option<bool>,
    #[serde(default)]
    pub online_metadata_enabled: Option<bool>,
}

/// A queued re-identification of a library's automatically identified items.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ReidentifyLibraryResponse {
    pub job_id: Uuid,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct IdentifySuggestionDto {
    pub id: Uuid,
    /// `acoustid`, `keyframe_hash`, `musicbrainz` or `openlibrary`.
    pub provider: String,
    pub external_id: String,
    pub item_kind: ItemKind,
    pub title: String,
    pub year: Option<i32>,
    pub confidence: f32,
    /// Human-readable reason (e.g. "AcoustID score 0.97", "12/12 keyframes within 6 bits").
    pub evidence: String,
    /// Secondary line, e.g. artist and album, or the library item the keyframes matched.
    #[serde(default)]
    pub detail: Option<String>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct AnalyzeFingerprintsRequest {
    /// One pending object, or every eligible object when omitted.
    #[serde(default)]
    pub source_object_id: Option<Uuid>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct AnalyzeFingerprintsResponse {
    pub queued: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct IdentifySuggestionsResponse {
    pub source_object_id: Uuid,
    pub suggestions: Vec<IdentifySuggestionDto>,
    /// Whether a fingerprint job is queued/running for this object.
    pub analysis_pending: bool,
}
