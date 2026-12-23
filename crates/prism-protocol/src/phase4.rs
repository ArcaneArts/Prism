//! Phase 4 REST DTOs: TV device sign-in, Prometheus metrics settings, offline auto-sync,
//! casting, car browsing and comics.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::dto::AuthResponse;

// ---- Device-code sign-in (TVs and other keyboard-less devices) ---------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct DeviceCodeStartRequest {
    pub device_id: String,
    pub device_name: String,
    /// `android_tv`, `apple_tv`, `web_tv`, ...
    pub platform: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct DeviceCodeStartResponse {
    /// Secret the device polls with. Never shown on screen.
    pub device_code: String,
    /// Short code the person types on a signed-in device, e.g. `KJ4M-T7QX`.
    pub user_code: String,
    /// Page to open on a signed-in device (`{server}/link`).
    pub verification_url: String,
    /// The same page with the code filled in, for the QR code.
    pub verification_url_complete: String,
    pub expires_in_secs: u64,
    /// Poll no faster than this.
    pub interval_secs: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct DeviceCodePollRequest {
    pub device_code: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum DeviceCodeStatus {
    /// Nobody has approved the code yet; poll again after `interval_secs`.
    Pending,
    /// Polling faster than `interval_secs`; wait longer.
    SlowDown,
    Approved,
    Denied,
    Expired,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct DeviceCodePollResponse {
    pub status: DeviceCodeStatus,
    /// Present once, when `status` is `approved`. Later polls answer `expired`.
    pub auth: Option<AuthResponse>,
}

/// What the approve page shows about the device asking to sign in.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct DeviceCodeLookupResponse {
    pub user_code: String,
    pub device_name: String,
    pub platform: String,
    pub created_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct DeviceCodeApproveRequest {
    pub user_code: String,
    /// `false` declines the request.
    pub approve: bool,
    /// Sign the device in on this profile (kids profiles keep their limits on the TV).
    pub profile_id: Option<Uuid>,
}

// ---- Prometheus metrics ------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct MetricsSettingsDto {
    pub enabled: bool,
    /// Path to scrape, relative to the worker (`/metrics`).
    pub path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct UpdateMetricsSettingsRequest {
    pub enabled: bool,
}

/// Returned once when metrics are turned on or the token is rotated; only its hash is stored.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct MetricsTokenResponse {
    pub enabled: bool,
    pub path: String,
    pub token: Option<String>,
}

// ---- Offline auto-sync -------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum OfflineRuleKind {
    /// The next unwatched episodes of every show in progress (or of `target_id`).
    NextEpisodes,
    /// Audiobooks in progress (or `target_id`).
    AudiobookInProgress,
    /// A playlist's tracks (`target_id` required).
    Playlist,
    /// The latest episodes of every followed podcast (or `target_id`).
    PodcastLatest,
    /// A bookshelf's books (`target_id` required).
    Bookshelf,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct OfflineRuleDto {
    pub id: Uuid,
    pub kind: OfflineRuleKind,
    pub target_id: Option<Uuid>,
    /// Name of the show, playlist, bookshelf or podcast `target_id` points at.
    pub target_name: Option<String>,
    #[serde(default)]
    pub target_unavailable: bool,
    pub item_count: i32,
    pub enabled: bool,
    pub position: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct OfflineDeviceDto {
    pub device_id: String,
    pub device_name: String,
    pub platform: String,
    pub profile_id: Option<Uuid>,
    pub budget_bytes: Option<i64>,
    pub rules: Vec<OfflineRuleDto>,
    /// What the device last reported holding.
    pub held_files: i64,
    pub held_bytes: i64,
    pub reported_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct OfflineDeviceListResponse {
    pub devices: Vec<OfflineDeviceDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct UpsertOfflineDeviceRequest {
    pub device_name: String,
    pub platform: String,
    /// Bytes this device may fill; `None` means no limit beyond the device's free space.
    pub budget_bytes: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct UpsertOfflineRuleRequest {
    pub kind: OfflineRuleKind,
    pub target_id: Option<Uuid>,
    pub item_count: Option<i32>,
    pub enabled: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct OfflinePlanFileDto {
    pub media_file_id: Uuid,
    pub item_id: Uuid,
    pub title: String,
    /// Show and episode, album artist, author...
    pub subtitle: Option<String>,
    pub item_kind: prism_core::ItemKind,
    pub size_bytes: i64,
    pub rule_id: Uuid,
    pub content_type: Option<String>,
    /// The device requests this file's key at download time and decrypts into its own vault.
    pub encrypted: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct OfflineDownloadRequest {
    pub item_id: Uuid,
    pub media_file_id: Uuid,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct OfflineDownloadDto {
    pub delivery: prism_core::DeliveryMode,
    pub stream_url: String,
    pub expires_at: DateTime<Utc>,
    pub decryption: crate::dto::S3DecryptionParamsDto,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct OfflinePlanSkipDto {
    /// Hidden when either profile cannot access this item.
    pub item_id: Option<Uuid>,
    /// Hidden along with the item ID on restricted skips.
    pub title: Option<String>,
    pub rule_id: Uuid,
    /// `budget` (would not fit), `restricted` (the profile may not play it), `no_file`.
    pub reason: String,
}

/// Everything a device should hold right now, in priority order, already cut to the budget.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct OfflinePlanResponse {
    pub device_id: String,
    pub budget_bytes: Option<i64>,
    pub total_bytes: i64,
    pub files: Vec<OfflinePlanFileDto>,
    pub skipped: Vec<OfflinePlanSkipDto>,
    pub generated_at: DateTime<Utc>,
    /// How keys reach the device. Always `playback_session_per_file`: the plan carries no keys.
    pub keys_policy: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct OfflineHeldFileDto {
    pub media_file_id: Uuid,
    pub size_bytes: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct OfflineReportRequest {
    pub files: Vec<OfflineHeldFileDto>,
}

// ---- Casting -----------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum CastReceiver {
    Chromecast,
    Airplay,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CreateCastLinkRequest {
    pub item_id: Uuid,
    /// A specific version; the default version otherwise.
    pub media_file_id: Option<Uuid>,
    pub audio_stream_index: Option<i32>,
    pub receiver: CastReceiver,
    /// The sender is talking to Prism's own Cast receiver (a configured app ID), which can fetch
    /// the file from S3 and decrypt it on the device. Ignored for AirPlay.
    #[serde(default)]
    pub custom_receiver: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CastLinkResponse {
    pub id: Uuid,
    /// Absolute URL the receiver loads; carries its own short-lived token.
    pub url: String,
    pub content_type: String,
    pub expires_at: DateTime<Utc>,
    pub title: String,
    pub subtitle: Option<String>,
    /// Absolute, token-scoped poster for the receiver's idle screen.
    pub poster_url: Option<String>,
    pub duration_ms: Option<i64>,
    pub start_ms: Option<i64>,
    /// The receiver may ask `GET /api/v1/cast/direct/{token}` for the file's S3 URL (and key) and
    /// play it without worker bytes; `url` stays the fallback.
    #[serde(default)]
    pub direct: bool,
    /// The item's sidecar subtitles as absolute, token-scoped WebVTT URLs.
    #[serde(default)]
    pub subtitles: Vec<crate::dto::SubtitleTrackDto>,
}

/// `GET /api/v1/cast/direct/{token}`: what Prism's Cast receiver needs to play a link's file
/// straight from S3. Only for links made with `custom_receiver` whose file is on S3.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CastDirectResponse {
    /// Presigned S3 GET URL; expires no later than the link.
    pub url: String,
    pub content_type: String,
    /// PrismCrypt parameters and the file's key when the object is encrypted.
    pub decryption: Option<crate::dto::S3DecryptionParamsDto>,
    pub expires_at: DateTime<Utc>,
}

/// `GET /api/v1/cast/config`: which Cast receiver senders should launch.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CastConfigResponse {
    /// The custom receiver's app ID, or `None` for Google's Default Media Receiver.
    pub receiver_app_id: Option<String>,
    /// `setting` (Admin → Server), `env` (`PRISM_CAST_APP_ID`) or `default`.
    pub source: String,
    /// Path of the receiver page this worker serves, to register as the app's URL.
    pub receiver_path: String,
}

/// `PUT /api/v1/admin/settings/cast`. An empty or missing ID clears the setting.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct UpdateCastSettingsRequest {
    pub receiver_app_id: Option<String>,
}

// ---- Car (Android Auto, CarPlay) ---------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CarNodeDto {
    /// Pass back as `node` to browse into it.
    pub id: String,
    pub title: String,
    pub subtitle: Option<String>,
    pub artwork_url: Option<String>,
    pub browsable: bool,
    pub playable: bool,
    pub item_id: Option<Uuid>,
    /// For playable nodes: track, audiobook or podcast episode, so the app queues it right.
    #[serde(default)]
    pub item_kind: Option<prism_core::ItemKind>,
    pub duration_ms: Option<i64>,
    pub progress_ms: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CarBrowseResponse {
    pub node: String,
    pub title: String,
    pub children: Vec<CarNodeDto>,
}

// ---- Comics ------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ComicArchiveFormat {
    Zip,
    Rar,
    #[serde(rename = "7z")]
    SevenZ,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ReadingDirection {
    Ltr,
    Rtl,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ComicPageDto {
    pub index: i32,
    /// Entry name inside the archive.
    pub name: String,
    pub mime: String,
    pub size_bytes: Option<i64>,
    /// ComicInfo `Type="FrontCover"`, or the first page.
    pub is_cover: bool,
    /// ComicInfo `DoublePage`: shown alone in spread view.
    pub double_page: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ComicManifestResponse {
    pub item_id: Uuid,
    pub media_file_id: Uuid,
    pub format: ComicArchiveFormat,
    pub reading_direction: ReadingDirection,
    pub pages: Vec<ComicPageDto>,
    /// `client_ranged`: the reader fetches pages itself with ranged reads (CBZ, including on
    /// encrypted S3). `worker`: pages come from `page_url_template` (RAR and 7z can't be
    /// read by range).
    pub delivery: String,
    /// `{index}` is replaced with the page index.
    pub page_url_template: String,
    /// Saved page, 0-based.
    pub progress_page: Option<i32>,
}
