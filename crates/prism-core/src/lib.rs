pub mod config;
pub mod error;
pub mod media_tools;
pub mod path;
pub mod rating;
pub mod smart;
pub mod types;

pub use config::{
    EncoderPreference, RelayLinkConfig, TranscodeSettings, TranscodeSettingsUpdate,
    WorkerRuntimeConfig,
};
pub use error::{PrismError, Result};
pub use path::RelPath;
pub use types::*;

/// How many main-queue background jobs the worker runs at once: one per CPU core.
pub fn background_job_workers() -> usize {
    std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
}

/// Generate a new k-sortable UUIDv7 identifier.
pub fn new_id() -> uuid::Uuid {
    uuid::Uuid::now_v7()
}
