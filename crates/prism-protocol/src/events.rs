use prism_core::{ProcessingState, UploadState};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServerEvent {
    PlayerCommandPending,
    SourceFileDiscovered {
        source_id: Uuid,
        source_object_id: Uuid,
        filename: String,
        relative_path: String,
    },
    ItemProcessingUpdated {
        source_object_id: Uuid,
        item_id: Option<Uuid>,
        state: ProcessingState,
    },
    ItemIdentified {
        item_id: Uuid,
        library_id: Uuid,
        title: String,
    },
    ScanProgress {
        source_id: Uuid,
        discovered_count: u64,
        completed: bool,
    },
    UploadProgress {
        upload_id: Uuid,
        received_bytes: u64,
        total_bytes: u64,
        state: UploadState,
    },
    ProgressSynced {
        user_id: Uuid,
        item_id: Uuid,
        position_ms: i64,
        percent_complete: f32,
        completed: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ebook_locator: Option<crate::EbookLocatorDto>,
    },
    TranscodeStatus {
        session_id: Uuid,
        status: String,
    },
    RelayStatus {
        connected: bool,
    },
    /// A user's highlights / bookmarks / notes for an item changed (cross-device sync).
    AnnotationsChanged {
        user_id: Uuid,
        item_id: Uuid,
    },
    /// A playlist's metadata or entries changed (collaborative editing).
    PlaylistChanged {
        playlist_id: Uuid,
    },
    /// Intro / credits markers were (re)detected for an item.
    MarkersUpdated {
        item_id: Uuid,
    },
    /// The background job queue changed (sent at most a few times a second): refetch the activity.
    JobsChanged,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RelayTunnelMessage {
    SyncKeys {
        worker_id: String,
        keys: Vec<(String, String)>,
        #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
        native_hls: std::collections::BTreeMap<Uuid, Vec<u8>>,
        #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
        native_files: std::collections::BTreeMap<Uuid, Vec<u8>>,
        #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
        native_subtitles: std::collections::BTreeMap<Uuid, Vec<u8>>,
    },
    HttpRequest {
        req_id: Uuid,
        method: String,
        path_and_query: String,
        headers: Vec<(String, String)>,
        body_b64: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        file_offset: Option<u64>,
    },
    HttpResponse {
        req_id: Uuid,
        status: u16,
        headers: Vec<(String, String)>,
        body_b64: String,
    },
}
