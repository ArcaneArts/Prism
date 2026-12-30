use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use prism_core::{
    AccessMode, CipherSuite, ClientTab, ContentType, DeliveryMode, DetectedKind, DriverKind,
    IdentificationState, ItemKind, JobState, JobType, LibraryAccessLevel, MediaFileRole, Platform,
    ProcessingState, S3FilenameMode, UploadState,
};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ApiErrorResponse {
    pub code: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocking_upload: Option<prism_core::BlockingUpload>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ServerInfoResponse {
    pub worker_id: String,
    pub display_name: String,
    pub version: String,
    pub initialized: bool,
    pub relay_enabled: bool,
    pub relay_url: Option<String>,
    pub tmdb_configured: bool,
    #[serde(default)]
    pub supports_audio_channel_limit: bool,
    #[serde(default)]
    pub supports_hdr_tone_mapping: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct BootstrapRequest {
    pub setup_token: Option<String>,
    pub username: String,
    pub display_name: String,
    pub password: String,
    pub worker_display_name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct LoginRequest {
    pub username: String,
    pub password: String,
    pub device_id: String,
    pub device_name: String,
    pub platform: Platform,
}

/// `POST /api/v1/auth/companion`: a second session for the signed-in user (and profile) that a
/// native part of the same app keeps on its own, such as car playback with the app closed.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CompanionSessionRequest {
    pub device_id: String,
    pub device_name: String,
    pub platform: Platform,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct RefreshRequest {
    pub refresh_token: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct RelayLinkageBundle {
    pub key_id: String,
    pub linkage_key: String,
    pub relay_url: String,
    pub worker_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct AuthResponse {
    pub access_token: String,
    pub refresh_token: String,
    pub expires_in_secs: u64,
    pub user: UserDto,
    pub relay_linkage: Option<RelayLinkageBundle>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct UserDto {
    pub id: Uuid,
    pub username: String,
    pub display_name: String,
    pub is_admin: bool,
    pub is_owner: bool,
    pub is_disabled: bool,
    pub max_bitrate_bps: Option<i64>,
    pub content_rating_limit: Option<String>,
    /// Profile picture (an artifact uploaded through `POST /api/v1/images`).
    #[serde(default)]
    pub avatar_artifact_id: Option<Uuid>,
    /// `#rrggbb`; tints the user's page. Without one the page takes the picture's color.
    #[serde(default)]
    pub color: Option<String>,
    pub created_at: DateTime<Utc>,
    /// When any of the user's devices last talked to the server (admin user lists only).
    #[serde(default)]
    pub last_seen_at: Option<DateTime<Utc>>,
    /// What the user is playing right now, from recent progress heartbeats (admin user lists only).
    #[serde(default)]
    pub watching: Option<UserWatchingDto>,
}

/// The title a user is playing right now.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct UserWatchingDto {
    pub item_id: Uuid,
    pub title: String,
    pub item_kind: String,
    /// The last progress heartbeat.
    pub at: DateTime<Utc>,
}

/// One signed-in device: a refresh-token family, however often it has refreshed.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct SessionDto {
    /// The session family; revoking it signs that device out.
    pub id: Uuid,
    pub device_id: String,
    pub device_name: String,
    pub platform: String,
    pub ip_addr: Option<String>,
    pub signed_in_at: DateTime<Utc>,
    pub last_seen_at: DateTime<Utc>,
    /// The sub-profile the device is using, if not the main one.
    pub profile_name: Option<String>,
    /// The device making this request.
    pub current: bool,
}

/// `POST /api/v1/me/password`. Signs out every other device.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ChangePasswordRequest {
    pub current_password: String,
    pub new_password: String,
}

/// Totals over the last 30 days.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ToSchema)]
pub struct UserStatsDto {
    pub since: DateTime<Utc>,
    pub plays: i64,
    /// Movies, episodes and other video.
    pub watch_ms: i64,
    /// Music, audiobooks and podcasts.
    pub listen_ms: i64,
    pub pages_read: i64,
    /// Titles played to the end.
    pub finished: i64,
    pub last_played_at: Option<DateTime<Utc>>,
}

/// A user's recent plays and their totals.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct UserActivityResponse {
    pub stats: UserStatsDto,
    pub history: Vec<crate::PlayHistoryEntryDto>,
}

/// A user's own name, profile picture and color (`PATCH /api/v1/me`, or an admin's
/// `PATCH /api/v1/admin/users/{id}/appearance`). Absent fields stay; `null` clears.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ToSchema)]
pub struct UpdateAppearanceRequest {
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default, deserialize_with = "crate::double_option")]
    #[schema(value_type = Option<Uuid>, nullable)]
    pub avatar_artifact_id: Option<Option<Uuid>>,
    #[serde(default, deserialize_with = "crate::double_option")]
    #[schema(value_type = Option<String>, nullable)]
    pub color: Option<Option<String>>,
}

/// A stored picture, ready to set as a library image or profile picture.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ImageUploadResponse {
    pub artifact_id: Uuid,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CreateUserRequest {
    pub username: String,
    pub display_name: String,
    pub password: String,
    pub is_admin: bool,
    pub max_bitrate_bps: Option<i64>,
    pub content_rating_limit: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct UpdateUserRequest {
    #[serde(default)]
    pub display_name: Option<String>,
    /// A new password; every device the user is signed in on is signed out.
    #[serde(default)]
    pub password: Option<String>,
    #[serde(default)]
    pub is_admin: Option<bool>,
    /// Disabling also signs the user out everywhere.
    #[serde(default)]
    pub is_disabled: Option<bool>,
    /// Absent stays; `null` removes the cap.
    #[serde(default, deserialize_with = "crate::double_option")]
    #[schema(value_type = Option<i64>, nullable)]
    pub max_bitrate_bps: Option<Option<i64>>,
    /// Absent stays; `null` removes the limit.
    #[serde(default, deserialize_with = "crate::double_option")]
    #[schema(value_type = Option<String>, nullable)]
    pub content_rating_limit: Option<Option<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct UserLibraryPermissionDto {
    pub library_id: Uuid,
    pub access_level: LibraryAccessLevel,
    pub can_delete: bool,
    pub can_download: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct SetUserPermissionsRequest {
    pub permissions: Vec<UserLibraryPermissionDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct StorageConnectionDto {
    pub id: Uuid,
    pub name: String,
    pub endpoint_url: Option<String>,
    pub region: String,
    pub bucket: String,
    pub path_style: bool,
    pub presign_public_endpoint_url: Option<String>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CreateStorageConnectionRequest {
    pub name: String,
    pub endpoint_url: Option<String>,
    pub region: String,
    pub bucket: String,
    pub access_key_id: String,
    pub secret_access_key: String,
    pub path_style: bool,
    pub presign_public_endpoint_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct StorageConnectionTestResponse {
    pub ok: bool,
    pub message: String,
    pub recommended_cors_json: serde_json::Value,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct SourceDto {
    pub id: Uuid,
    pub name: String,
    pub driver_kind: DriverKind,
    pub storage_connection_id: Option<Uuid>,
    pub encrypt_s3: bool,
    pub s3_filename_mode: S3FilenameMode,
    pub root_path_or_prefix: String,
    pub canonical_locator: String,
    pub access_mode: AccessMode,
    /// Looks for new files by itself.
    pub watch_enabled: bool,
    /// Seconds between automatic scans. Null is the default, an hour.
    pub scan_interval_secs: Option<i32>,
    pub status: String,
    pub last_error: Option<String>,
    pub last_scanned_at: Option<DateTime<Utc>>,
    /// Cloud-only files (iCloud Drive and similar) are downloaded for analysis, one at a time.
    /// Off, they are identified from their names only.
    #[serde(default = "crate::default_true")]
    pub cloud_download_enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct UpdateSourceRequest {
    #[serde(default)]
    pub cloud_download_enabled: Option<bool>,
    #[serde(default)]
    pub scanning: Option<SourceScanningDto>,
}

/// How storage finds new files.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct SourceScanningDto {
    /// Off, new files wait until someone presses Scan.
    pub automatic: bool,
    /// Seconds between automatic scans, from a minute to a week. Null is the default, an hour.
    #[serde(default)]
    pub interval_secs: Option<i32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CreateSourceRequest {
    pub name: String,
    pub driver_kind: DriverKind,
    pub storage_connection_id: Option<Uuid>,
    pub encrypt_s3: Option<bool>,
    pub s3_filename_mode: Option<S3FilenameMode>,
    pub root_path_or_prefix: String,
    pub access_mode: AccessMode,
    pub watch_enabled: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct BrowseSourceRequest {
    pub prefix: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct BrowseEntryDto {
    pub name: String,
    pub relative_path: String,
    pub is_dir: bool,
    pub size_bytes: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct BrowseSourceResponse {
    pub prefix: String,
    pub entries: Vec<BrowseEntryDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct LibrarySourceAttachmentDto {
    pub source_id: Uuid,
    pub priority: i32,
    pub include_globs: Vec<String>,
    pub exclude_globs: Vec<String>,
    pub allow_uploads: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct LibraryDto {
    pub id: Uuid,
    pub name: String,
    pub content_type: ContentType,
    pub description: Option<String>,
    pub default_upload_source_id: Option<Uuid>,
    pub default_upload_subpath: Option<String>,
    pub sources: Vec<LibrarySourceAttachmentDto>,
    pub user_access: Option<LibraryAccessLevel>,
    /// The library's picture (an artifact uploaded through `POST /api/v1/images`).
    #[serde(default)]
    pub image_artifact_id: Option<Uuid>,
    /// `#rrggbb`; tints the library's card and page. Without one they take the picture's color.
    #[serde(default)]
    pub color: Option<String>,
    pub created_at: DateTime<Utc>,
}

/// Absent fields stay as they are; `null` clears the description, picture or color.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ToSchema)]
pub struct UpdateLibraryRequest {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub content_type: Option<ContentType>,
    #[serde(default, deserialize_with = "crate::double_option")]
    #[schema(value_type = Option<String>, nullable)]
    pub description: Option<Option<String>>,
    #[serde(default, deserialize_with = "crate::double_option")]
    #[schema(value_type = Option<Uuid>, nullable)]
    pub image_artifact_id: Option<Option<Uuid>>,
    #[serde(default, deserialize_with = "crate::double_option")]
    #[schema(value_type = Option<String>, nullable)]
    pub color: Option<Option<String>>,
}

/// What one source holds for a library: its files (missing ones left out) and their size.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct LibrarySourceStatsDto {
    pub source_id: Uuid,
    pub file_count: i64,
    pub total_bytes: i64,
}

/// How many items of one kind a library holds.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ItemKindCountDto {
    pub item_kind: ItemKind,
    pub count: i64,
}

/// A library at a glance: its files and their size across its sources, its items by kind, and
/// how many still wait in Pending.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct LibraryStatsDto {
    pub library_id: Uuid,
    pub file_count: i64,
    pub total_bytes: i64,
    pub pending_count: i64,
    pub items: Vec<ItemKindCountDto>,
    pub sources: Vec<LibrarySourceStatsDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CreateLibraryRequest {
    pub name: String,
    pub content_type: ContentType,
    pub description: Option<String>,
    pub default_upload_source_id: Option<Uuid>,
    pub default_upload_subpath: Option<String>,
    pub sources: Vec<LibrarySourceAttachmentDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct UpdateLibrarySourcesRequest {
    pub sources: Vec<LibrarySourceAttachmentDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct AudioStreamDto {
    pub index: i32,
    pub codec: Option<String>,
    pub channels: Option<i32>,
    pub language: Option<String>,
    pub title: Option<String>,
    pub is_default: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct MediaFileDto {
    pub id: Uuid,
    pub source_object_id: Uuid,
    pub source_id: Uuid,
    pub relative_path: String,
    pub filename: String,
    pub role: MediaFileRole,
    pub version_label: Option<String>,
    pub size_bytes: i64,
    pub is_encrypted_s3: bool,
    pub container: Option<String>,
    pub video_codec: Option<String>,
    pub audio_codec: Option<String>,
    #[serde(default)]
    pub audio_streams: Vec<AudioStreamDto>,
    pub width: Option<i32>,
    pub height: Option<i32>,
    pub hdr_format: Option<String>,
    pub bitrate_bps: Option<i64>,
    pub language: Option<String>,
    pub is_default: bool,
    pub is_forced: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct EbookLocatorDto {
    pub cfi: Option<String>,
    pub page_number: Option<i32>,
    pub total_pages: Option<i32>,
    pub scroll_pct: Option<f32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ProgressDto {
    pub position_ms: i64,
    pub percent_complete: f32,
    pub playback_rate: f32,
    pub completed: bool,
    pub play_count: i32,
    pub selected_audio_stream: Option<i32>,
    pub selected_subtitle_stream: Option<i32>,
    #[serde(default)]
    pub ebook_locator: Option<EbookLocatorDto>,
    pub last_played_at: Option<DateTime<Utc>>,
    /// When the kept write was made on its device.
    #[serde(default)]
    pub client_updated_at: Option<DateTime<Utc>>,
    /// In a response to a progress write: the worker already held a newer write (by device time),
    /// so it kept that one, which is what this carries. The client should adopt it.
    #[serde(default)]
    pub stale: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct UpdateProgressRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_profile_key: Option<Uuid>,
    pub position_ms: i64,
    pub percent_complete: f32,
    pub playback_rate: Option<f32>,
    pub completed: Option<bool>,
    pub selected_audio_stream: Option<i32>,
    pub selected_subtitle_stream: Option<i32>,
    #[serde(default)]
    pub ebook_locator: Option<EbookLocatorDto>,
    /// When the write was made on the device (RFC 3339). Writes queued offline keep their original
    /// time, so a late sync cannot rewind a newer position. Omitted means now.
    #[serde(default)]
    pub client_updated_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ChapterDto {
    pub id: Uuid,
    pub chapter_index: i32,
    pub title: String,
    pub start_ms: i64,
    pub end_ms: i64,
    pub media_file_id: Option<Uuid>,
    pub file_offset_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct TocEntryDto {
    pub title: String,
    pub href: Option<String>,
    pub page_number: Option<i32>,
    pub level: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct AudioTrackMetaDto {
    pub artist_name: Option<String>,
    pub album_artist: Option<String>,
    pub album_name: Option<String>,
    pub track_number: Option<i32>,
    pub disc_number: Option<i32>,
    pub replaygain_track_db: Option<f32>,
    pub replaygain_album_db: Option<f32>,
    pub lyrics_text: Option<String>,
    pub lyrics_lrc: Option<String>,
    pub sample_rate: Option<i32>,
    pub bit_depth: Option<i32>,
    pub channels: Option<i32>,
    /// Where the lyrics came from: `file` (embedded or a `.lrc` beside the track) or `lrclib`.
    #[serde(default)]
    pub lyrics_source: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct AudiobookMetaDto {
    pub author: Option<String>,
    pub narrator: Option<String>,
    pub series_name: Option<String>,
    pub series_index: Option<f32>,
    pub publisher: Option<String>,
    pub isbn: Option<String>,
    pub asin: Option<String>,
    pub abridged: bool,
    pub total_chapters: i32,
    pub default_playback_rate: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PodcastEpisodeMetaDto {
    pub show_name: Option<String>,
    pub episode_number: Option<i32>,
    pub season_number: Option<i32>,
    pub published_at: Option<String>,
    pub is_video: bool,
    pub show_notes: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct EbookMetaDto {
    pub format: String,
    pub author: Option<String>,
    pub series_name: Option<String>,
    pub series_index: Option<f32>,
    pub publisher: Option<String>,
    pub isbn: Option<String>,
    pub language: Option<String>,
    pub page_count: Option<i32>,
    pub spine_count: Option<i32>,
    pub has_drm: bool,
    pub toc: Vec<TocEntryDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct MediaItemSummaryDto {
    pub id: Uuid,
    pub library_id: Uuid,
    pub parent_id: Option<Uuid>,
    pub item_kind: ItemKind,
    pub client_tab: ClientTab,
    pub identification_state: IdentificationState,
    pub title: String,
    pub year: Option<i32>,
    pub overview: Option<String>,
    pub duration_ms: Option<i64>,
    pub rating_community: Option<f32>,
    pub poster_artifact_id: Option<Uuid>,
    pub backdrop_artifact_id: Option<Uuid>,
    pub season_number: Option<i32>,
    pub episode_number: Option<i32>,
    #[serde(default)]
    pub author_or_artist: Option<String>,
    #[serde(default)]
    pub subtitle: Option<String>,
    #[serde(default)]
    pub is_video_podcast: Option<bool>,
    #[serde(default)]
    pub ebook_format: Option<String>,
    #[serde(default)]
    pub has_drm: Option<bool>,
    pub progress: Option<ProgressDto>,
    pub added_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct MediaItemDetailDto {
    pub summary: MediaItemSummaryDto,
    pub original_title: Option<String>,
    pub release_date: Option<String>,
    pub content_rating: Option<String>,
    pub external_ids: serde_json::Value,
    pub genres: Vec<String>,
    pub people: Vec<CreditDto>,
    pub files: Vec<MediaFileDto>,
    pub trickplay_vtt_artifact_id: Option<Uuid>,
    pub trickplay_sprite_artifact_id: Option<Uuid>,
    pub child_count: i64,
    #[serde(default)]
    pub chapters: Vec<ChapterDto>,
    #[serde(default)]
    pub track_meta: Option<AudioTrackMetaDto>,
    #[serde(default)]
    pub audiobook_meta: Option<AudiobookMetaDto>,
    #[serde(default)]
    pub podcast_meta: Option<PodcastEpisodeMetaDto>,
    #[serde(default)]
    pub ebook_meta: Option<EbookMetaDto>,
    /// A movie's or show's bonus material (trailers, featurettes, deleted scenes…), in title
    /// order. Their `subtitle` says what kind each is.
    #[serde(default)]
    pub extras: Vec<MediaItemSummaryDto>,
    /// For a show: the episode its page opens on and plays, across all seasons.
    #[serde(default)]
    pub next_episode: Option<MediaItemSummaryDto>,
    /// Edited or matched by hand: rescans and online matching leave its details alone.
    #[serde(default)]
    pub metadata_locked: bool,
}

/// An aired episode the provider lists that the library doesn't have.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct MissingEpisodeDto {
    pub season_number: i32,
    pub episode_number: i32,
    pub title: Option<String>,
    /// `YYYY-MM-DD`.
    pub air_date: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CreditDto {
    pub name: String,
    pub role: String,
    pub character_or_note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct WatchHomeResponse {
    pub featured: Option<MediaItemSummaryDto>,
    pub continue_watching: Vec<MediaItemSummaryDto>,
    /// The episode after the last finished one of each show, most recently watched show first.
    /// Episodes here and in `continue_watching` have their show's title as `subtitle`.
    pub up_next: Vec<MediaItemSummaryDto>,
    pub recent_movies: Vec<MediaItemSummaryDto>,
    pub recent_series: Vec<MediaItemSummaryDto>,
    #[serde(default)]
    pub recent_video_podcasts: Vec<MediaItemSummaryDto>,
    pub pending_count: i64,
    /// Collections / box sets with at least one title visible to the caller.
    #[serde(default)]
    pub collections: Vec<crate::phase3::CollectionDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct MoviePosterPreviewDto {
    pub thumbnail_artifact_id: Uuid,
    /// Tiny JPEG encoded as standard base64 without a data URL prefix.
    pub preview_jpeg: String,
}

/// One page of Watch > Movies, sorted and filtered, with what the filters can offer.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct MovieBrowseResponse {
    pub items: Vec<MediaItemSummaryDto>,
    /// Ready previews keyed by the original poster_artifact_id of movies on this page.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub poster_previews: BTreeMap<Uuid, MoviePosterPreviewDto>,
    /// Movies matching the filters, across all pages.
    pub total: i64,
    /// Genres among the movies the caller can see (in the chosen library), by name.
    pub genres: Vec<String>,
    /// Decades among them (1990 for the 1990s), newest first.
    pub decades: Vec<i32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ListenHomeResponse {
    pub continue_listening: Vec<MediaItemSummaryDto>,
    pub recent_albums: Vec<MediaItemSummaryDto>,
    pub recent_tracks: Vec<MediaItemSummaryDto>,
    pub recent_audiobooks: Vec<MediaItemSummaryDto>,
    pub recent_audio_podcasts: Vec<MediaItemSummaryDto>,
    pub pending_count: i64,
    /// Playlists the caller played or changed most recently.
    #[serde(default)]
    pub recent_playlists: Vec<crate::music::PlaylistShelfDto>,
    /// Album artists, those with the most tracks first.
    #[serde(default)]
    pub artists: Vec<crate::music::ArtistSummaryDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ReadHomeResponse {
    /// Books in progress however long ago they were added, most recently read first.
    pub currently_reading: Vec<MediaItemSummaryDto>,
    pub recent_epubs: Vec<MediaItemSummaryDto>,
    pub recent_pdfs: Vec<MediaItemSummaryDto>,
    /// The newest books. `GET /api/v1/read/items` pages through every one.
    pub all_books: Vec<MediaItemSummaryDto>,
    pub pending_count: i64,
    #[serde(default)]
    pub book_counts: BookCountsDto,
}

/// Books the caller can see, in all and in each format Read filters by.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ToSchema)]
pub struct BookCountsDto {
    pub all: i64,
    pub epub: i64,
    pub pdf: i64,
    pub comic: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PendingObjectDto {
    pub source_object_id: Uuid,
    pub item_id: Option<Uuid>,
    pub library_id: Option<Uuid>,
    pub source_id: Uuid,
    pub filename: String,
    pub relative_path: String,
    pub size_bytes: i64,
    pub detected_kind: DetectedKind,
    pub processing_state: ProcessingState,
    pub processing_error: Option<String>,
    pub discovered_at: DateTime<Utc>,
    /// Opt-in fingerprint / keyframe-hash identification suggestions waiting for review.
    #[serde(default)]
    pub suggestion_count: i64,
    /// What ingest filed the file as, when it has an item: kind, title (from tags or the file
    /// name) and artist or author. Prefills the Identify search.
    #[serde(default)]
    pub item_kind: Option<ItemKind>,
    #[serde(default)]
    pub guess_title: Option<String>,
    #[serde(default)]
    pub guess_artist: Option<String>,
    /// The strongest suggestion, offered for one-click accept.
    #[serde(default)]
    pub top_suggestion: Option<crate::IdentifySuggestionDto>,
    /// Files that belong together (one show's episodes, one album's songs) share a key, so
    /// Pending can list them as a group and identify them at once.
    #[serde(default)]
    pub group_key: Option<String>,
    /// The group's name: the show, or the album and its artist.
    #[serde(default)]
    pub group_label: Option<String>,
    /// The season and episode the file's name gives, for a show's episodes.
    #[serde(default)]
    pub season_number: Option<i32>,
    #[serde(default)]
    pub episode_number: Option<i32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct IdentifyProbeRequest {
    pub filename: String,
    pub relative_path: Option<String>,
    pub size_bytes: Option<u64>,
    pub opensubtitles_hash: Option<String>,
    pub hint_kind: Option<ItemKind>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct IdentifyCandidateDto {
    pub provider: String,
    pub external_id: String,
    pub item_kind: ItemKind,
    pub title: String,
    pub year: Option<i32>,
    pub overview: Option<String>,
    pub poster_url: Option<String>,
    pub backdrop_url: Option<String>,
    pub confidence: f32,
    pub season_number: Option<i32>,
    pub episode_number: Option<i32>,
    pub episode_title: Option<String>,
    /// Countries the title comes from (ISO 3166-1 codes such as `GB` or `US`), when the provider
    /// says. Tells same-named shows apart (`The Office (UK)` and `The Office (US)`).
    #[serde(default)]
    pub origin_country: Vec<String>,
    /// The artist (music) or author (books), when the catalog names one.
    #[serde(default)]
    pub person: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct IdentifyProbeResponse {
    pub confident_match: Option<IdentifyCandidateDto>,
    pub candidates: Vec<IdentifyCandidateDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct IdentifyItemRequest {
    pub provider: String,
    pub external_id: String,
    pub item_kind: ItemKind,
    pub title: Option<String>,
    pub year: Option<i32>,
    pub season_number: Option<i32>,
    pub episode_number: Option<i32>,
    /// The chosen candidate's artist or author (`IdentifyCandidateDto::person`).
    #[serde(default)]
    pub person: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct TranscodeSettingsDto {
    pub hw_accel_preference: prism_core::EncoderPreference,
    pub encoder_preferences: Vec<prism_core::EncoderPreference>,
    #[schema(minimum = 1, maximum = 32)]
    pub max_concurrent_transcodes: u32,
    #[schema(minimum = 2, maximum = 8)]
    pub hls_segment_duration_secs: u32,
    #[schema(minimum = 1, maximum = 120)]
    pub idle_timeout_minutes: u32,
    #[schema(minimum = 1, maximum = 1048576)]
    pub temp_cache_max_mb: u64,
    #[schema(minimum = 0, maximum = 1048576)]
    pub max_output_mib: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ClientCapabilitiesDto {
    pub video_codecs: Vec<String>,
    #[serde(default)]
    pub requires_sdr: bool,
    pub audio_codecs: Vec<String>,
    pub containers: Vec<String>,
    pub supports_s3_direct_decrypt: bool,
    /// The player can select audio by file stream index during direct playback.
    #[serde(default)]
    pub supports_audio_track_selection: bool,
    #[schema(minimum = 1, maximum = 255)]
    pub max_audio_channels: Option<u8>,
    pub max_bitrate_bps: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CreatePlaybackSessionRequest {
    pub item_id: Uuid,
    pub media_file_id: Option<Uuid>,
    pub start_position_ms: Option<i64>,
    pub audio_stream_index: Option<i32>,
    pub subtitle_stream_index: Option<i32>,
    #[serde(default)]
    pub retry_capped_video: bool,
    #[serde(default)]
    pub retry_video_decode: bool,
    pub capabilities: ClientCapabilitiesDto,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct S3DecryptionParamsDto {
    pub source_object_id: Uuid,
    pub cipher_suite: CipherSuite,
    pub chunk_size_bytes: u32,
    pub plaintext_size_bytes: u64,
    pub ciphertext_size_bytes: u64,
    pub file_salt_b64: String,
    pub file_key_b64: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct SeriesTracksDto {
    pub series_id: Uuid,
    pub profile_key: Uuid,
    pub audio_stream_index: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subtitle_language: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PlaybackSessionResponse {
    pub session_id: Uuid,
    pub media_file_id: Uuid,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub series_tracks: Option<SeriesTracksDto>,
    pub delivery: DeliveryMode,
    pub stream_url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content_type: Option<String>,
    /// The file is only in the cloud (iCloud Drive and similar). Its first read brings nothing
    /// until the worker's system has downloaded it, which can take minutes.
    #[serde(default)]
    pub cloud_download: bool,
    /// The original file at a private path, for players that hold one URL for longer than an
    /// access token lasts. Each read rechecks the opening sign-in, profile and permissions.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub native_stream_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub native_hls_url: Option<String>,
    pub stream_start_ms: Option<i64>,
    pub expires_at: Option<DateTime<Utc>>,
    pub decryption: Option<S3DecryptionParamsDto>,
    pub subtitles: Vec<SubtitleTrackDto>,
    pub duration_ms: Option<i64>,
    pub decision_reason: String,
    /// Effective intro / credits / recap ranges for skip buttons (one per type).
    #[serde(default)]
    pub markers: Vec<crate::phase3::MediaMarkerDto>,
}

/// `POST /api/v1/playback/session/{id}/renew`: a fresh signed link for an S3-direct session.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct RenewedPlaybackDto {
    pub session_id: Uuid,
    pub stream_url: String,
    pub expires_at: DateTime<Utc>,
    pub decryption: Option<S3DecryptionParamsDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct SubtitleTrackDto {
    pub id: Uuid,
    pub label: String,
    pub language: Option<String>,
    pub format: String,
    pub url: String,
    pub is_default: bool,
    pub is_forced: bool,
    /// For a track inside the video itself, its stream index in that file. mpv reads those
    /// without help. Missing for a separate subtitle file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stream_index: Option<i32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct UploadTargetDto {
    pub library_id: Uuid,
    pub source_id: Uuid,
    pub name: String,
    pub driver_kind: DriverKind,
    pub encrypt_s3: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CreateUploadRequest {
    /// An id chosen by the client. Repeating the request with it returns the same session, so a
    /// lost reply doesn't reserve a second name.
    pub upload_id: Option<Uuid>,
    pub target_library_id: Option<Uuid>,
    pub target_source_id: Uuid,
    pub relative_path: String,
    pub plaintext_size_bytes: u64,
    pub chunk_size_bytes: Option<u32>,
    pub conflict_policy: Option<String>,
    pub pre_identified: Option<IdentifyItemRequest>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct UploadSessionResponse {
    pub upload_id: Uuid,
    pub state: UploadState,
    pub target_source_id: Uuid,
    pub relative_path: String,
    pub received_bytes: u64,
    pub chunk_size_bytes: u32,
    pub direct_s3_multipart: bool,
    pub encryption: Option<S3DecryptionParamsDto>,
    pub expires_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PresignUploadPartResponse {
    pub part_number: u32,
    pub url: String,
    pub expires_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CompleteUploadPartDto {
    pub part_number: u32,
    pub etag: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CompleteUploadRequest {
    pub parts: Option<Vec<CompleteUploadPartDto>>,
    pub expected_blake3: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ProviderSettingsDto {
    pub tmdb_configured: bool,
    pub tmdb_api_key: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct RelaySettingsDto {
    pub enabled: bool,
    pub relay_url: Option<String>,
    pub worker_secret: Option<String>,
    pub connected: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct JobDto {
    pub id: Uuid,
    pub job_type: JobType,
    pub state: JobState,
    pub progress_pct: f32,
    pub attempts: i32,
    pub error_message: Option<String>,
    pub created_at: DateTime<Utc>,
    pub started_at: Option<DateTime<Utc>>,
    pub finished_at: Option<DateTime<Utc>>,
}

// ---- Admin dashboard ---------------------------------------------------------------------------

/// Who a dashboard row is about.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct UserBriefDto {
    pub id: Uuid,
    pub username: String,
    pub display_name: String,
    pub avatar_artifact_id: Option<Uuid>,
    pub color: Option<String>,
}

/// One stream playing now, from recent progress heartbeats and live transcode sessions.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct NowPlayingDto {
    /// The playback session, or `user:item` when the client never opened one.
    pub id: String,
    pub user: UserBriefDto,
    /// The sub-profile playing, if not the main one.
    pub profile_name: Option<String>,
    pub item: crate::MediaItemSummaryDto,
    pub device_name: Option<String>,
    pub platform: Option<String>,
    pub position_ms: i64,
    pub duration_ms: Option<i64>,
    pub percent_complete: f32,
    /// `playing`, `paused` after quiet heartbeats, or `failed` after a conversion error.
    pub state: String,
    /// `direct` (from the worker), `s3_direct` (straight from object storage), `transcode`, or
    /// `unknown` when the client didn't open a playback session.
    pub delivery: String,
    pub decision_reason: Option<String>,
    pub transcode_failure: Option<String>,
    /// For a transcode: `remux`, `audio` or `video`.
    pub transcode_mode: Option<String>,
    /// The transcode's target, else the file's own bitrate.
    pub bitrate_bps: Option<i64>,
    pub via_relay: bool,
    pub started_at: DateTime<Utc>,
    pub last_heartbeat_at: Option<DateTime<Utc>>,
    /// Set when an admin can stop the stream (a live transcode).
    pub transcode_session_id: Option<Uuid>,
}

/// Bytes served in one hour or day.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct TrafficPointDto {
    pub at: DateTime<Utc>,
    pub bytes: i64,
    /// Of `bytes`, what went through the relay.
    pub relay_bytes: i64,
}

/// Plays and time played in one hour or day.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PlaysPointDto {
    pub at: DateTime<Utc>,
    pub plays: i64,
    pub played_ms: i64,
}

/// A user's or library's share of traffic and plays.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct UsageShareDto {
    /// `None` for traffic nobody signed in asked for (artwork).
    pub id: Option<Uuid>,
    pub label: String,
    pub bytes: i64,
    pub plays: i64,
    pub played_ms: i64,
}

/// A title among the most played.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct TopTitleDto {
    pub item: crate::MediaItemSummaryDto,
    pub plays: i64,
    pub played_ms: i64,
}

/// One play in the server-wide activity feed.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct DashboardPlayDto {
    pub id: Uuid,
    pub user: UserBriefDto,
    pub profile_name: Option<String>,
    pub item: crate::MediaItemSummaryDto,
    pub started_at: DateTime<Utc>,
    pub ended_at: DateTime<Utc>,
    pub played_ms: i64,
    pub pages_read: i32,
    pub completed: bool,
}

/// `GET /api/v1/admin/dashboard?range=24h|7d|30d`: traffic, usage and recent plays.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct DashboardSummaryDto {
    pub range: String,
    pub since: DateTime<Utc>,
    /// `hour` for 24h, `day` otherwise.
    pub granularity: String,
    pub traffic: Vec<TrafficPointDto>,
    pub traffic_bytes: i64,
    pub relay_bytes: i64,
    pub traffic_by_user: Vec<UsageShareDto>,
    pub traffic_by_library: Vec<UsageShareDto>,
    pub plays: Vec<PlaysPointDto>,
    pub total_plays: i64,
    pub total_played_ms: i64,
    pub usage_by_library: Vec<UsageShareDto>,
    pub usage_by_user: Vec<UsageShareDto>,
    pub top_movies: Vec<TopTitleDto>,
    pub top_shows: Vec<TopTitleDto>,
    pub top_albums: Vec<TopTitleDto>,
    pub top_books: Vec<TopTitleDto>,
    pub recent: Vec<DashboardPlayDto>,
}
