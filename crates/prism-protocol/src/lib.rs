pub mod activity;
pub mod annotations_md;
pub mod dto;
pub mod events;
pub mod launch;
pub mod music;
pub mod openapi;
pub mod phase3;
pub mod phase4;
pub mod players;
pub mod review;
pub mod watch_party;

pub use activity::*;
pub use dto::*;
pub use events::*;
pub use launch::*;
pub use music::*;
pub use openapi::PrismApiDoc;
pub use phase3::*;
pub use phase4::*;
pub use players::*;
pub use review::*;
pub use watch_party::*;

/// For PATCH fields that can be cleared: absent leaves the value (`None`), `null` clears it
/// (`Some(None)`), a value sets it. Use with `#[serde(default, deserialize_with = ...)]`.
pub fn double_option<'de, T, D>(d: D) -> Result<Option<Option<T>>, D::Error>
where
    T: serde::Deserialize<'de>,
    D: serde::Deserializer<'de>,
{
    serde::Deserialize::deserialize(d).map(Some)
}

/// Serde default for flags that are on unless a payload says otherwise.
pub(crate) fn default_true() -> bool {
    true
}
