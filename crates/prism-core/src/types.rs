use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HdrFormat {
    Hdr10,
    Hlg,
}

impl HdrFormat {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Hdr10 => "HDR10",
            Self::Hlg => "HLG",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoColorSpace {
    Bt709,
    Bt2020,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HdrSource {
    pub format: HdrFormat,
    pub primaries: VideoColorSpace,
    pub matrix: VideoColorSpace,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ContentType {
    Mixed,
    Movies,
    Tv,
    Music,
    Audiobooks,
    Podcasts,
    Ebooks,
}

impl ContentType {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Mixed => "mixed",
            Self::Movies => "movies",
            Self::Tv => "tv",
            Self::Music => "music",
            Self::Audiobooks => "audiobooks",
            Self::Podcasts => "podcasts",
            Self::Ebooks => "ebooks",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ClientTab {
    Watch,
    Listen,
    Read,
    Pending,
}

impl ClientTab {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Watch => "watch",
            Self::Listen => "listen",
            Self::Read => "read",
            Self::Pending => "pending",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ItemKind {
    Movie,
    Series,
    Season,
    Episode,
    Artist,
    Album,
    Track,
    Audiobook,
    PodcastShow,
    PodcastEpisode,
    Ebook,
    /// Bonus material (trailer, featurette, deleted scene, creditless opening…) attached to its
    /// movie or show through `parent_id`.
    Extra,
    UnclassifiedVideo,
    UnclassifiedAudio,
    UnclassifiedEbook,
    Unknown,
}

impl ItemKind {
    pub fn default_tab(&self) -> ClientTab {
        match self {
            Self::Movie | Self::Series | Self::Season | Self::Episode | Self::Extra => {
                ClientTab::Watch
            }
            Self::Artist | Self::Album | Self::Track | Self::Audiobook | Self::PodcastShow => {
                ClientTab::Listen
            }
            Self::PodcastEpisode => ClientTab::Listen,
            Self::Ebook => ClientTab::Read,
            Self::UnclassifiedVideo
            | Self::UnclassifiedAudio
            | Self::UnclassifiedEbook
            | Self::Unknown => ClientTab::Pending,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Movie => "movie",
            Self::Series => "series",
            Self::Season => "season",
            Self::Episode => "episode",
            Self::Artist => "artist",
            Self::Album => "album",
            Self::Track => "track",
            Self::Audiobook => "audiobook",
            Self::PodcastShow => "podcast_show",
            Self::PodcastEpisode => "podcast_episode",
            Self::Ebook => "ebook",
            Self::Extra => "extra",
            Self::UnclassifiedVideo => "unclassified_video",
            Self::UnclassifiedAudio => "unclassified_audio",
            Self::UnclassifiedEbook => "unclassified_ebook",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum DetectedKind {
    Video,
    Audio,
    Ebook,
    Subtitle,
    Artwork,
    Sidecar,
    /// Known not to be media: system files, partial downloads, playlists, logs, text, archives.
    /// Kept indexed (so nothing is hidden) but never waits in Pending.
    Other,
    Unknown,
}

impl DetectedKind {
    pub fn needs_probe(self) -> bool {
        matches!(self, Self::Video | Self::Audio | Self::Ebook)
    }

    /// The kind for a file name: [`Self::from_extension`], except that names that are never
    /// media (`.DS_Store`, AppleDouble `._` copies, `Thumbs.db`, `desktop.ini`, other dotfiles)
    /// are [`Self::Other`] whatever their extension.
    pub fn from_file_name(name: &str) -> Self {
        let lower = name.to_ascii_lowercase();
        if lower.starts_with('.')
            || matches!(lower.as_str(), "thumbs.db" | "desktop.ini" | "ehthumbs.db")
        {
            return Self::Other;
        }
        match lower.rsplit_once('.') {
            Some((stem, ext)) if !stem.is_empty() => Self::from_extension(ext),
            _ => Self::Unknown,
        }
    }

    pub fn from_extension(ext: &str) -> Self {
        match ext.to_ascii_lowercase().as_str() {
            "mp4" | "mkv" | "webm" | "mov" | "avi" | "m4v" | "ts" | "m2ts" | "mpg" | "mpeg"
            | "flv" | "wmv" => Self::Video,
            "mp3" | "flac" | "m4a" | "m4b" | "ogg" | "opus" | "wav" | "aac" | "alac" | "wv"
            | "aiff" => Self::Audio,
            "epub" | "pdf" | "cbz" | "cbr" | "cb7" => Self::Ebook,
            "srt" | "vtt" | "ass" | "ssa" | "sub" | "sup" => Self::Subtitle,
            "jpg" | "jpeg" | "png" | "webp" | "avif" => Self::Artwork,
            // `json`: audiobook `metadata.json`, yt-dlp `.info.json`.
            "nfo" | "opf" | "lrc" | "json" => Self::Sidecar,
            // Downloads in progress, playlists and rip logs, text, archives and databases.
            "part" | "!qb" | "crdownload" | "partial" | "download" | "tmp" | "cue" | "log"
            | "m3u" | "m3u8" | "pls" | "txt" | "md" | "rtf" | "doc" | "docx" | "url" | "lnk"
            | "ini" | "db" | "sqlite" | "sfv" | "md5" | "sha1" | "torrent" | "zip" | "rar"
            | "7z" | "tar" | "gz" | "exe" | "dmg" | "xml" | "html" | "htm" => Self::Other,
            _ => Self::Unknown,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Video => "video",
            Self::Audio => "audio",
            Self::Ebook => "ebook",
            Self::Subtitle => "subtitle",
            Self::Artwork => "artwork",
            Self::Sidecar => "sidecar",
            Self::Other => "other",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ProcessingState {
    Discovered,
    Probing,
    Identifying,
    Ready,
    Uncategorized,
    Failed,
}

impl ProcessingState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Discovered => "discovered",
            Self::Probing => "probing",
            Self::Identifying => "identifying",
            Self::Ready => "ready",
            Self::Uncategorized => "uncategorized",
            Self::Failed => "failed",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum IdentificationState {
    Pending,
    Matched,
    Uncategorized,
    Manual,
}

impl IdentificationState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Matched => "matched",
            Self::Uncategorized => "uncategorized",
            Self::Manual => "manual",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum DriverKind {
    LocalFs,
    S3,
}

impl DriverKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::LocalFs => "local_fs",
            Self::S3 => "s3",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum AccessMode {
    ReadOnly,
    ReadWrite,
}

impl AccessMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::ReadOnly => "read_only",
            Self::ReadWrite => "read_write",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum LibraryAccessLevel {
    Read,
    ReadWrite,
}

impl LibraryAccessLevel {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::ReadWrite => "read_write",
        }
    }

    pub fn can_write(&self) -> bool {
        matches!(self, Self::ReadWrite)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum S3FilenameMode {
    Plaintext,
    ObjectId,
}

impl S3FilenameMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Plaintext => "plaintext",
            Self::ObjectId => "object_id",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Platform {
    Web,
    Desktop,
    Ios,
    Android,
    Tv,
}

impl Platform {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Web => "web",
            Self::Desktop => "desktop",
            Self::Ios => "ios",
            Self::Android => "android",
            Self::Tv => "tv",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum DeliveryMode {
    S3Direct,
    WorkerStream,
    WorkerHls,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum CipherSuite {
    Aes256GcmV1,
}

impl CipherSuite {
    pub fn code(&self) -> u8 {
        match self {
            Self::Aes256GcmV1 => 0x01,
        }
    }

    pub fn from_code(code: u8) -> Option<Self> {
        match code {
            0x01 => Some(Self::Aes256GcmV1),
            _ => None,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Aes256GcmV1 => "aes256gcm_v1",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct BlockingUpload {
    pub upload_id: uuid::Uuid,
    pub relative_path: String,
    pub username: String,
    pub source_name: String,
    pub expires_at: chrono::DateTime<chrono::Utc>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum UploadState {
    Pending,
    Uploading,
    Finalizing,
    Completed,
    Aborted,
    Failed,
}

impl UploadState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Uploading => "uploading",
            Self::Finalizing => "finalizing",
            Self::Completed => "completed",
            Self::Aborted => "aborted",
            Self::Failed => "failed",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum MediaFileRole {
    Primary,
    Version,
    AudiobookPart,
    Subtitle,
    Artwork,
    Sidecar,
}

impl MediaFileRole {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Primary => "primary",
            Self::Version => "version",
            Self::AudiobookPart => "audiobook_part",
            Self::Subtitle => "subtitle",
            Self::Artwork => "artwork",
            Self::Sidecar => "sidecar",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ArtifactKind {
    Poster,
    Backdrop,
    Thumb,
    Trickplay,
    TrickplayVtt,
    Waveform,
    /// A picture someone uploaded: a library's image or a user's profile picture.
    Picture,
}

impl ArtifactKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Poster => "poster",
            Self::Backdrop => "backdrop",
            Self::Thumb => "thumb",
            Self::Trickplay => "trickplay",
            Self::TrickplayVtt => "trickplay_vtt",
            Self::Waveform => "waveform",
            Self::Picture => "picture",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum JobType {
    ScanSource,
    ProbeObject,
    IdentifyItem,
    EnrichMetadata,
    GenerateTrickplay,
    CleanupUploads,
    AnalyzeLoudness,
    DetectIntroCredits,
    FingerprintAudio,
    HashKeyframes,
    GroupCollections,
    ReidentifyLibrary,
    /// Synced lyrics from LRCLIB for a track that has none.
    FetchLyrics,
}

impl JobType {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::ScanSource => "scan_source",
            Self::ProbeObject => "probe_object",
            Self::IdentifyItem => "identify_item",
            Self::EnrichMetadata => "enrich_metadata",
            Self::GenerateTrickplay => "generate_trickplay",
            Self::CleanupUploads => "cleanup_uploads",
            Self::AnalyzeLoudness => "analyze_loudness",
            Self::DetectIntroCredits => "detect_intro_credits",
            Self::FingerprintAudio => "fingerprint_audio",
            Self::HashKeyframes => "hash_keyframes",
            Self::GroupCollections => "group_collections",
            Self::ReidentifyLibrary => "reidentify_library",
            Self::FetchLyrics => "fetch_lyrics",
        }
    }

    pub const ALL: [JobType; 13] = [
        Self::ScanSource,
        Self::ProbeObject,
        Self::IdentifyItem,
        Self::EnrichMetadata,
        Self::GenerateTrickplay,
        Self::CleanupUploads,
        Self::AnalyzeLoudness,
        Self::DetectIntroCredits,
        Self::FingerprintAudio,
        Self::HashKeyframes,
        Self::GroupCollections,
        Self::ReidentifyLibrary,
        Self::FetchLyrics,
    ];

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|t| t.as_str() == s)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    Queued,
    Running,
    Succeeded,
    Failed,
}

impl JobState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Running => "running",
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::DetectedKind;

    #[test]
    fn system_files_and_dotfiles_are_never_media() {
        for name in [
            ".DS_Store",
            "._Movie (2020).mkv",
            "Thumbs.db",
            "desktop.ini",
            ".localized",
            ".nomedia",
        ] {
            assert_eq!(
                DetectedKind::from_file_name(name),
                DetectedKind::Other,
                "{name}"
            );
        }
    }

    #[test]
    fn downloads_playlists_text_and_archives_are_other() {
        for name in [
            "Joker.2019.HDR.2160p.WEB.H265-DEFLATE.mkv.part",
            "Movie.2020.1080p.mkv.!qB",
            "Album.mp3.crdownload",
            "Discovery.cue",
            "Discovery.log",
            "Discovery.m3u",
            "readme.txt",
            "archive.zip",
            "metadata.db",
        ] {
            assert_eq!(
                DetectedKind::from_file_name(name),
                DetectedKind::Other,
                "{name}"
            );
        }
    }

    #[test]
    fn media_and_sidecars_keep_their_kinds() {
        assert_eq!(
            DetectedKind::from_file_name("Heat (1995).MKV"),
            DetectedKind::Video
        );
        assert_eq!(
            DetectedKind::from_file_name("01 - One More Time.mp3"),
            DetectedKind::Audio
        );
        assert_eq!(
            DetectedKind::from_file_name("Batman 050.cbz"),
            DetectedKind::Ebook
        );
        assert_eq!(
            DetectedKind::from_file_name("Heat (1995).en.srt"),
            DetectedKind::Subtitle
        );
        assert_eq!(
            DetectedKind::from_file_name("poster.jpg"),
            DetectedKind::Artwork
        );
        assert_eq!(
            DetectedKind::from_file_name("Gladiator (2000).nfo"),
            DetectedKind::Sidecar
        );
        // Not known either way: a person decides, so it waits in Pending.
        assert_eq!(
            DetectedKind::from_file_name("README"),
            DetectedKind::Unknown
        );
        assert_eq!(
            DetectedKind::from_file_name("Disc.iso"),
            DetectedKind::Unknown
        );
    }
}
