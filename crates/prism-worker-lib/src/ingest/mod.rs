//! Owned-media ingest: turns a scanned local file into catalog items without moving the file.
//!
//! - [`audio`]: music tracks and the per-file audio dispatcher
//! - [`audiobook`]: single-file and multi-file folder audiobooks
//! - [`podcast`]: audio-only (Listen) and video (Watch) podcasts
//! - [`ebook`]: EPUB and PDF
//! - [`identify`]: manual and "Import All" identification of those kinds

pub(crate) mod artwork;
pub(crate) mod audio;
mod audiobook;
mod ebook;
mod identify;
mod podcast;

pub use artwork::cache_inline_artwork;
pub use audio::{ingest_local_audio_object, ingest_named_audio_object};
pub use ebook::{ingest_local_ebook_object, ingest_named_ebook_object};
pub use identify::apply_owned_media_identification;
pub use podcast::ingest_video_podcast_if_applicable;

use std::path::Path;

/// The file name without its extension, the last-resort title.
pub(crate) fn file_stem_title(filename: &str) -> String {
    Path::new(filename)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(filename)
        .to_string()
}
