pub mod config;
pub mod error;
pub mod path;
pub mod rating;
pub mod smart;
pub mod types;

pub use config::{RelayLinkConfig, TranscodeSettings, WorkerRuntimeConfig};
pub use error::{PrismError, Result};
pub use path::RelPath;
pub use types::*;

/// Generate a new k-sortable UUIDv7 identifier.
pub fn new_id() -> uuid::Uuid {
    uuid::Uuid::now_v7()
}
