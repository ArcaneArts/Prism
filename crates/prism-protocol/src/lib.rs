pub mod annotations_md;
pub mod dto;
pub mod events;
pub mod music;
pub mod openapi;
pub mod phase3;
pub mod watch_party;

pub use dto::*;
pub use events::*;
pub use music::*;
pub use openapi::PrismApiDoc;
pub use phase3::*;
pub use watch_party::*;

/// Serde default for flags that are on unless a payload says otherwise.
pub(crate) fn default_true() -> bool {
    true
}
