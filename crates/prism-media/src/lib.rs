pub mod acoustid;
pub mod audible;
pub mod audio;
pub mod audio_name;
pub mod audiobook_name;
pub mod audnexus;
pub mod comic;
pub mod deezer;
pub mod ebook;
pub mod hashes;
pub mod intro;
mod isbn;
pub mod itunes;
pub mod keyframes;
pub mod loudness;
pub mod lrclib;
pub mod metadata_match;
pub mod musicbrainz;
pub mod nfo;
pub mod openlibrary;
pub mod parser;
pub mod pdf_title;
pub mod podcast_name;
pub mod polite;
pub mod probe;
pub mod tmdb;
pub mod trickplay;
pub mod tvmaze;
pub mod web;

pub use acoustid::{chromaprint_file, AcoustIdClient, AcoustIdMatch, Chromaprint};
pub use audible::{AudibleClient, AudibleProduct};
pub use audio::{
    build_virtual_audiobook_timeline, classify_owned_media, parse_audiobook_sidecar,
    parse_opf_metadata, scan_audio_file, AudioScanResult, AudiobookSidecarMeta,
    OwnedMediaClassification, ScannedChapter, VirtualAudiobookPart, VirtualAudiobookTimeline,
};
pub use audio_name::{
    is_generic_audio_title, is_placeholder_audio_tag, parse_audio_filename, parse_audio_title,
    ParsedAudioName,
};
pub use audiobook_name::{parse_audiobook_path, ParsedAudiobookName};
pub use audnexus::{AudnexusBook, AudnexusChapters, AudnexusClient};
pub use comic::{is_comic_extension, ArchiveFormat, ComicPage};
pub use ebook::{scan_ebook_file, scan_epub_file, scan_pdf_file, EbookScanResult};
pub use hashes::{compute_opensubtitles_hash, compute_opensubtitles_hash_from_file};
pub use loudness::{measure_r128_file, LoudnessMeasurement};
pub use lrclib::{FoundLyrics, LrclibClient};
pub use musicbrainz::MusicBrainzClient;
pub use nfo::{parse_nfo_xml, NfoMetadata};
pub use openlibrary::OpenLibraryClient;
pub use parser::{describe_extra, parse_video_filename, ExtraDescription, ParsedVideoName};
pub use pdf_title::is_opaque_name;
pub use podcast_name::{clean_episode_title, parse_podcast_path, ParsedPodcastName};
pub use probe::{embedded_release_year, probe_local_file, MediaProbeResult, SubtitleStreamInfo};
pub use tmdb::{
    comparable_title, movie_runtime_plausible, normalize_title, score_candidate,
    select_confident_match, select_confident_match_for, ExternalIdSource, TmdbClient,
    TmdbEpisodeDetails, TmdbMovieDetails, TmdbSeasonSummary, TmdbTvDetails,
};
pub use trickplay::{generate_trickplay_for_local_file, TrickplayOutput};
