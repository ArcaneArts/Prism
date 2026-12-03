use utoipa::OpenApi;

use crate::dto::*;
use crate::events::ServerEvent;

#[derive(OpenApi)]
#[openapi(
    info(
        title = "Prism Worker API",
        version = "0.1.0",
        description = "Self-hosted media ownership platform API (Phase 1)"
    ),
    components(schemas(
        ApiErrorResponse,
        ServerInfoResponse,
        BootstrapRequest,
        LoginRequest,
        RefreshRequest,
        RelayLinkageBundle,
        AuthResponse,
        UserDto,
        CreateUserRequest,
        UpdateUserRequest,
        UserLibraryPermissionDto,
        SetUserPermissionsRequest,
        StorageConnectionDto,
        CreateStorageConnectionRequest,
        StorageConnectionTestResponse,
        SourceDto,
        CreateSourceRequest,
        BrowseSourceRequest,
        BrowseEntryDto,
        BrowseSourceResponse,
        LibrarySourceAttachmentDto,
        LibraryDto,
        CreateLibraryRequest,
        UpdateLibrarySourcesRequest,
        MediaFileDto,
        EbookLocatorDto,
        ProgressDto,
        UpdateProgressRequest,
        ChapterDto,
        TocEntryDto,
        AudioTrackMetaDto,
        AudiobookMetaDto,
        PodcastEpisodeMetaDto,
        EbookMetaDto,
        MediaItemSummaryDto,
        MediaItemDetailDto,
        CreditDto,
        WatchHomeResponse,
        ListenHomeResponse,
        ReadHomeResponse,
        PendingObjectDto,
        IdentifyProbeRequest,
        IdentifyCandidateDto,
        IdentifyProbeResponse,
        IdentifyItemRequest,
        ClientCapabilitiesDto,
        CreatePlaybackSessionRequest,
        S3DecryptionParamsDto,
        PlaybackSessionResponse,
        SubtitleTrackDto,
        CreateUploadRequest,
        UploadSessionResponse,
        PresignUploadPartResponse,
        CompleteUploadPartDto,
        CompleteUploadRequest,
        ProviderSettingsDto,
        RelaySettingsDto,
        JobDto,
        ServerEvent,
        prism_core::ContentType,
        prism_core::ClientTab,
        prism_core::ItemKind,
        prism_core::DetectedKind,
        prism_core::ProcessingState,
        prism_core::IdentificationState,
        prism_core::DriverKind,
        prism_core::AccessMode,
        prism_core::LibraryAccessLevel,
        prism_core::S3FilenameMode,
        prism_core::Platform,
        prism_core::DeliveryMode,
        prism_core::CipherSuite,
        prism_core::UploadState,
        prism_core::MediaFileRole,
        prism_core::ArtifactKind,
        prism_core::JobType,
        prism_core::JobState,
    ))
)]
pub struct PrismApiDoc;

#[cfg(test)]
mod tests {
    use super::PrismApiDoc;
    use utoipa::OpenApi;

    #[test]
    fn openapi_serializes_cleanly() {
        let doc = PrismApiDoc::openapi();
        let json = serde_json::to_string_pretty(&doc).expect("serialize openapi");
        assert!(json.contains("PlaybackSessionResponse"));
        assert!(json.contains("S3DecryptionParamsDto"));
        assert!(json.contains("WatchHomeResponse"));
    }
}
