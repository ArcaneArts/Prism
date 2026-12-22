use std::fs::File;
use std::path::{Path, PathBuf};

use lofty::file::{AudioFile, TaggedFileExt};
use lofty::prelude::{Accessor, ItemKey};
use lofty::probe::Probe;
use prism_core::{ClientTab, DetectedKind, ItemKind, PrismError, Result};
use serde::{Deserialize, Serialize};
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

use crate::audio_name::is_placeholder_audio_tag;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScannedChapter {
    pub chapter_index: i32,
    pub title: String,
    pub start_ms: i64,
    pub end_ms: i64,
}

#[derive(Debug, Clone, Default)]
pub struct AudioScanResult {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album_artist: Option<String>,
    pub album: Option<String>,
    pub year: Option<i32>,
    pub track_number: Option<i32>,
    pub disc_number: Option<i32>,
    pub genre: Option<String>,
    pub comment: Option<String>,
    pub duration_ms: Option<i64>,
    pub bitrate_bps: Option<i64>,
    pub sample_rate: Option<i32>,
    pub bit_depth: Option<i32>,
    pub channels: Option<i32>,
    pub codec: Option<String>,
    pub container: Option<String>,
    pub replaygain_track_db: Option<f32>,
    pub replaygain_album_db: Option<f32>,
    pub lyrics_text: Option<String>,
    pub lyrics_lrc: Option<String>,
    pub embedded_cover: Option<(String, Vec<u8>)>,
    pub folder_cover_path: Option<PathBuf>,
    pub chapters: Vec<ScannedChapter>,
    pub is_podcast_hint: bool,
    pub is_audiobook_hint: bool,
}

impl AudioScanResult {
    pub fn has_music_identity_tags(&self) -> bool {
        self.title.is_some() || self.artist.is_some() || self.album_artist.is_some()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AudiobookSidecarMeta {
    pub title: Option<String>,
    pub author: Option<String>,
    pub narrator: Option<String>,
    pub series_name: Option<String>,
    pub series_index: Option<f32>,
    pub publisher: Option<String>,
    pub isbn: Option<String>,
    pub asin: Option<String>,
    pub description: Option<String>,
    pub year: Option<i32>,
    pub chapters: Vec<ScannedChapter>,
}

#[derive(Debug, Clone)]
pub struct VirtualAudiobookPart {
    pub path: PathBuf,
    pub chapter_index: i32,
    pub title: String,
    pub start_ms: i64,
    pub end_ms: i64,
    pub duration_ms: i64,
}

#[derive(Debug, Clone)]
pub struct VirtualAudiobookTimeline {
    pub total_duration_ms: i64,
    pub parts: Vec<VirtualAudiobookPart>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OwnedMediaClassification {
    Movie,
    TvEpisode,
    MusicTrack,
    Audiobook,
    VideoPodcast,
    AudioPodcast,
    EbookEpub,
    EbookPdf,
    /// CBZ, CBR or CB7.
    EbookComic,
    Unknown,
}

impl OwnedMediaClassification {
    pub fn item_kind(self) -> ItemKind {
        match self {
            Self::Movie => ItemKind::Movie,
            Self::TvEpisode => ItemKind::Episode,
            Self::MusicTrack => ItemKind::Track,
            Self::Audiobook => ItemKind::Audiobook,
            Self::VideoPodcast | Self::AudioPodcast => ItemKind::PodcastEpisode,
            Self::EbookEpub | Self::EbookPdf | Self::EbookComic => ItemKind::Ebook,
            Self::Unknown => ItemKind::Unknown,
        }
    }

    pub fn client_tab(self) -> ClientTab {
        match self {
            Self::Movie | Self::TvEpisode | Self::VideoPodcast => ClientTab::Watch,
            Self::MusicTrack | Self::Audiobook | Self::AudioPodcast => ClientTab::Listen,
            Self::EbookEpub | Self::EbookPdf | Self::EbookComic => ClientTab::Read,
            Self::Unknown => ClientTab::Pending,
        }
    }
}

/// Pure-Rust audio tag, cover art, ReplayGain, lyrics, and properties scanner using `lofty` + `symphonia`.
pub fn scan_audio_file(path: &Path) -> Result<AudioScanResult> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    let mut out = AudioScanResult {
        title: None,
        artist: None,
        album_artist: None,
        album: None,
        year: None,
        track_number: None,
        disc_number: None,
        genre: None,
        comment: None,
        duration_ms: None,
        bitrate_bps: None,
        sample_rate: None,
        bit_depth: None,
        channels: None,
        codec: guess_audio_codec_from_ext(&ext),
        container: if ext.is_empty() {
            None
        } else {
            Some(ext.clone())
        },
        replaygain_track_db: None,
        replaygain_album_db: None,
        lyrics_text: None,
        lyrics_lrc: None,
        embedded_cover: None,
        folder_cover_path: find_folder_cover(path),
        chapters: Vec::new(),
        is_podcast_hint: false,
        is_audiobook_hint: ext == "m4b",
    };

    if let Ok(tagged) = Probe::open(path).and_then(|p| p.read()) {
        let props = tagged.properties();
        let dur_ms = props.duration().as_millis() as i64;
        if dur_ms > 0 {
            out.duration_ms = Some(dur_ms);
        }
        if let Some(br) = props.audio_bitrate() {
            out.bitrate_bps = Some(i64::from(br) * 1000);
        }
        if let Some(sr) = props.sample_rate() {
            out.sample_rate = Some(sr as i32);
        }
        if let Some(bd) = props.bit_depth() {
            out.bit_depth = Some(i32::from(bd));
        }
        if let Some(ch) = props.channels() {
            out.channels = Some(i32::from(ch));
        }

        if let Some(tag) = tagged.primary_tag().or_else(|| tagged.first_tag()) {
            out.title = tag
                .title()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            out.artist = tag
                .artist()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            out.album = tag
                .album()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            out.genre = tag
                .genre()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            out.comment = tag
                .comment()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            out.year = tag.year().map(|y| y as i32);
            out.track_number = tag.track().map(|t| t as i32);
            out.disc_number = tag.disk().map(|d| d as i32);
            out.album_artist = tag
                .get_string(&ItemKey::AlbumArtist)
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            out.lyrics_text = tag
                .get_string(&ItemKey::Lyrics)
                .map(|s| s.to_string())
                .filter(|s| !s.trim().is_empty());

            // ReplayGain tags (typed ItemKey variants + custom Vorbis/ID3/MP4 keys)
            for item in tag.items() {
                if let Some(val) = item.value().text() {
                    match item.key() {
                        ItemKey::ReplayGainTrackGain => {
                            out.replaygain_track_db = parse_db_value(val);
                        }
                        ItemKey::ReplayGainAlbumGain => {
                            out.replaygain_album_db = parse_db_value(val);
                        }
                        ItemKey::FlagPodcast => {
                            if val.trim() == "1" || val.eq_ignore_ascii_case("true") {
                                out.is_podcast_hint = true;
                            }
                        }
                        ItemKey::Unknown(k) => {
                            let kl = k.to_ascii_lowercase();
                            if kl.contains("replaygain_track_gain") {
                                out.replaygain_track_db = parse_db_value(val);
                            } else if kl.contains("replaygain_album_gain") {
                                out.replaygain_album_db = parse_db_value(val);
                            } else if kl.contains("podcast") && val.trim() == "1" {
                                out.is_podcast_hint = true;
                            }
                        }
                        _ => {}
                    }
                }
            }

            if let Some(pic) = tag.pictures().first() {
                let mime = pic
                    .mime_type()
                    .map(|m| m.as_str().to_string())
                    .unwrap_or_else(|| "image/jpeg".to_string());
                if !pic.data().is_empty() {
                    out.embedded_cover = Some((mime, pic.data().to_vec()));
                }
            }
        }
    }

    // Pure-Rust Symphonia fallback for duration / sample rate / channels when lofty could not decode headers
    if out.duration_ms.is_none() || out.sample_rate.is_none() {
        if let Ok(sym) = probe_audio_with_symphonia(path, &ext) {
            if out.duration_ms.is_none() {
                out.duration_ms = sym.duration_ms;
            }
            if out.sample_rate.is_none() {
                out.sample_rate = sym.sample_rate;
            }
            if out.channels.is_none() {
                out.channels = sym.channels;
            }
            if out.bit_depth.is_none() {
                out.bit_depth = sym.bit_depth;
            }
        }
    }

    // Sibling `.lrc` synced lyrics file
    let lrc_path = path.with_extension("lrc");
    if lrc_path.is_file() {
        if let Ok(lrc_content) = std::fs::read_to_string(&lrc_path) {
            if !lrc_content.trim().is_empty() {
                out.lyrics_lrc = Some(lrc_content);
            }
        }
    }

    // Genre & path hints for podcasts and audiobooks
    if let Some(ref g) = out.genre {
        let gl = g.to_ascii_lowercase();
        if gl.contains("podcast") {
            out.is_podcast_hint = true;
        }
        if gl.contains("audiobook") || gl.contains("audio book") || gl.contains("spoken") {
            out.is_audiobook_hint = true;
        }
    }

    drop_placeholder_tags(&mut out);
    Ok(out)
}

/// True for a tag value that is a link rather than a name: web rips often store the source URL
/// (`youtube.com/watch?v=…`) in the album tag.
pub fn is_link_tag(value: &str) -> bool {
    let v = value.trim().to_ascii_lowercase();
    v.contains("://")
        || v.starts_with("www.")
        || [
            "youtube.com",
            "youtu.be",
            "soundcloud.com",
            "bandcamp.com",
            ".com/",
            ".net/",
        ]
        .iter()
        .any(|d| v.contains(d))
}

/// Tag values that say nothing: links, and the zeros rippers write for an unknown year, track or
/// disc.
fn drop_placeholder_tags(out: &mut AudioScanResult) {
    for field in [
        &mut out.album,
        &mut out.album_artist,
        &mut out.artist,
        &mut out.title,
    ] {
        if field
            .as_deref()
            .is_some_and(|value| is_link_tag(value) || is_placeholder_audio_tag(value))
        {
            *field = None;
        }
    }
    if out.year.is_some_and(|y| y <= 0) {
        out.year = None;
    }
    if out.track_number.is_some_and(|n| n <= 0) {
        out.track_number = None;
    }
    if out.disc_number.is_some_and(|n| n <= 0) {
        out.disc_number = None;
    }
}

struct SymphoniaProps {
    duration_ms: Option<i64>,
    sample_rate: Option<i32>,
    channels: Option<i32>,
    bit_depth: Option<i32>,
}

fn probe_audio_with_symphonia(path: &Path, ext: &str) -> Result<SymphoniaProps> {
    let file = File::open(path)
        .map_err(|e| PrismError::Internal(format!("failed to open audio for symphonia: {e}")))?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if !ext.is_empty() {
        hint.with_extension(ext);
    }
    let probed = symphonia::default::get_probe()
        .format(
            &hint,
            mss,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(|e| PrismError::Internal(format!("symphonia probe failed: {e}")))?;

    let track = probed
        .format
        .default_track()
        .ok_or_else(|| PrismError::Internal("no default audio track".into()))?;
    let params = &track.codec_params;
    let sample_rate = params.sample_rate.map(|sr| sr as i32);
    let channels = params.channels.map(|c| c.count() as i32);
    let bit_depth = params.bits_per_sample.map(|b| b as i32);
    let duration_ms = match (params.n_frames, params.sample_rate) {
        (Some(frames), Some(sr)) if sr > 0 => Some(((frames as f64 / sr as f64) * 1000.0) as i64),
        _ => None,
    };

    Ok(SymphoniaProps {
        duration_ms,
        sample_rate,
        channels,
        bit_depth,
    })
}

fn parse_db_value(raw: &str) -> Option<f32> {
    let cleaned = raw
        .trim()
        .trim_end_matches("dB")
        .trim_end_matches("db")
        .trim();
    cleaned.parse::<f32>().ok()
}

fn guess_audio_codec_from_ext(ext: &str) -> Option<String> {
    match ext {
        "mp3" => Some("mp3".into()),
        "flac" => Some("flac".into()),
        "m4a" | "m4b" | "aac" => Some("aac".into()),
        "opus" => Some("opus".into()),
        "ogg" => Some("vorbis".into()),
        "wav" => Some("pcm".into()),
        "alac" => Some("alac".into()),
        "wv" => Some("wavpack".into()),
        _ => None,
    }
}

fn find_folder_cover(file_path: &Path) -> Option<PathBuf> {
    let dir = file_path.parent()?;
    for candidate in [
        "cover.jpg",
        "cover.jpeg",
        "cover.png",
        "cover.webp",
        "folder.jpg",
        "folder.png",
        "front.jpg",
        "front.png",
    ] {
        let p = dir.join(candidate);
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

/// Parses optional audiobook sidecar metadata (`metadata.json` or `*.opf`) from a folder without altering files.
pub fn parse_audiobook_sidecar(dir: &Path) -> Option<AudiobookSidecarMeta> {
    let json_path = dir.join("metadata.json");
    if json_path.is_file() {
        if let Ok(raw) = std::fs::read_to_string(&json_path) {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw) {
                let mut meta = AudiobookSidecarMeta {
                    title: v
                        .get("title")
                        .and_then(|x| x.as_str())
                        .map(ToString::to_string),
                    author: v
                        .get("author")
                        .and_then(|x| x.as_str())
                        .or_else(|| {
                            v.get("authors")
                                .and_then(|a| a.as_array())
                                .and_then(|arr| arr.first())
                                .and_then(|x| x.as_str())
                        })
                        .map(ToString::to_string),
                    narrator: v
                        .get("narrator")
                        .and_then(|x| x.as_str())
                        .or_else(|| {
                            v.get("narrators")
                                .and_then(|a| a.as_array())
                                .and_then(|arr| arr.first())
                                .and_then(|x| x.as_str())
                        })
                        .map(ToString::to_string),
                    series_name: v
                        .get("series")
                        .and_then(|x| x.as_str())
                        .map(ToString::to_string),
                    series_index: v
                        .get("seriesIndex")
                        .or_else(|| v.get("series_index"))
                        .and_then(|x| x.as_f64())
                        .map(|f| f as f32),
                    publisher: v
                        .get("publisher")
                        .and_then(|x| x.as_str())
                        .map(ToString::to_string),
                    isbn: v
                        .get("isbn")
                        .and_then(|x| x.as_str())
                        .map(ToString::to_string),
                    asin: v
                        .get("asin")
                        .and_then(|x| x.as_str())
                        .map(ToString::to_string),
                    description: v
                        .get("description")
                        .and_then(|x| x.as_str())
                        .map(ToString::to_string),
                    year: v
                        .get("publishedYear")
                        .or_else(|| v.get("year"))
                        .and_then(|x| {
                            x.as_i64()
                                .or_else(|| x.as_str().and_then(|s| s.parse().ok()))
                        })
                        .map(|y| y as i32),
                    chapters: Vec::new(),
                };
                if let Some(arr) = v.get("chapters").and_then(|c| c.as_array()) {
                    for (idx, c) in arr.iter().enumerate() {
                        let start_ms = c
                            .get("start_ms")
                            .and_then(|x| x.as_i64())
                            .or_else(|| {
                                c.get("start")
                                    .and_then(|x| x.as_f64())
                                    .map(|s| (s * 1000.0) as i64)
                            })
                            .unwrap_or(0);
                        let end_ms = c
                            .get("end_ms")
                            .and_then(|x| x.as_i64())
                            .or_else(|| {
                                c.get("end")
                                    .and_then(|x| x.as_f64())
                                    .map(|s| (s * 1000.0) as i64)
                            })
                            .unwrap_or(start_ms);
                        let title = c
                            .get("title")
                            .and_then(|x| x.as_str())
                            .unwrap_or("Chapter")
                            .to_string();
                        meta.chapters.push(ScannedChapter {
                            chapter_index: idx as i32,
                            title,
                            start_ms,
                            end_ms,
                        });
                    }
                }
                return Some(meta);
            }
        }
    }

    // Fallback: look for Calibre/OPF XML sidecar in folder
    let entries = std::fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let p = entry.path();
        if p.extension()
            .and_then(|e| e.to_str())
            .map(|s| s.eq_ignore_ascii_case("opf"))
            .unwrap_or(false)
        {
            if let Ok(xml) = std::fs::read_to_string(&p) {
                if let Some(parsed) = parse_opf_metadata(&xml) {
                    return Some(parsed);
                }
            }
        }
    }
    None
}

/// Parses Calibre/EPUB `.opf` XML metadata cleanly via `quick-xml`.
pub fn parse_opf_metadata(xml: &str) -> Option<AudiobookSidecarMeta> {
    use quick_xml::events::Event;
    use quick_xml::Reader;

    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);
    let mut meta = AudiobookSidecarMeta::default();
    let mut current_tag = String::new();
    let mut found_any = false;

    loop {
        match reader.read_event() {
            Ok(Event::Start(ref e)) => {
                let name = String::from_utf8_lossy(e.local_name().as_ref()).to_ascii_lowercase();
                current_tag = name;
            }
            Ok(Event::Text(ref e)) => {
                let text = e.unescape().ok()?.trim().to_string();
                if text.is_empty() {
                    continue;
                }
                match current_tag.as_str() {
                    "title" if meta.title.is_none() => {
                        meta.title = Some(text);
                        found_any = true;
                    }
                    "creator" if meta.author.is_none() => {
                        meta.author = Some(text);
                        found_any = true;
                    }
                    "description" if meta.description.is_none() => {
                        meta.description = Some(text);
                        found_any = true;
                    }
                    "publisher" if meta.publisher.is_none() => {
                        meta.publisher = Some(text);
                        found_any = true;
                    }
                    "date" if meta.year.is_none() => {
                        if let Some(y) = text.get(0..4).and_then(|s| s.parse::<i32>().ok()) {
                            meta.year = Some(y);
                            found_any = true;
                        }
                    }
                    "identifier" if meta.isbn.is_none() => {
                        meta.isbn = crate::isbn::normalize_isbn(&text);
                        found_any |= meta.isbn.is_some();
                    }
                    _ => {}
                }
            }
            Ok(Event::End(_)) => current_tag.clear(),
            Ok(Event::Eof) => break,
            Err(_) => break,
            _ => {}
        }
    }

    if found_any {
        Some(meta)
    } else {
        None
    }
}

/// Merges a multi-file folder audiobook into a single virtual chapter timeline in Postgres
/// without ever moving, renaming, or concatenating the user's source files on disk!
pub fn build_virtual_audiobook_timeline(
    mut parts: Vec<(PathBuf, AudioScanResult)>,
) -> VirtualAudiobookTimeline {
    parts.sort_by(|(pa, sa), (pb, sb)| {
        sa.disc_number
            .unwrap_or(1)
            .cmp(&sb.disc_number.unwrap_or(1))
            .then_with(|| {
                sa.track_number
                    .unwrap_or(i32::MAX)
                    .cmp(&sb.track_number.unwrap_or(i32::MAX))
            })
            .then_with(|| pa.file_name().cmp(&pb.file_name()))
    });

    let mut cursor_ms = 0i64;
    let mut out = Vec::with_capacity(parts.len());
    for (idx, (path, scan)) in parts.into_iter().enumerate() {
        let dur = scan.duration_ms.unwrap_or(0).max(0);
        let fallback_title = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Chapter")
            .to_string();
        let title = scan.title.unwrap_or(fallback_title);
        out.push(VirtualAudiobookPart {
            path,
            chapter_index: idx as i32,
            title,
            start_ms: cursor_ms,
            end_ms: cursor_ms + dur,
            duration_ms: dur,
        });
        cursor_ms += dur;
    }

    VirtualAudiobookTimeline {
        total_duration_ms: cursor_ms,
        parts: out,
    }
}

/// Classifies an owned media file across all 6 Prism content types using path, extension, and tags.
pub fn classify_owned_media(
    rel_path: &str,
    detected_kind: DetectedKind,
    audio_scan: Option<&AudioScanResult>,
    library_content_type: Option<&str>,
) -> OwnedMediaClassification {
    let lower_path = rel_path.to_ascii_lowercase();
    let ext = Path::new(rel_path)
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    match detected_kind {
        DetectedKind::Ebook => match ext.as_str() {
            "epub" => OwnedMediaClassification::EbookEpub,
            "pdf" => OwnedMediaClassification::EbookPdf,
            "cbz" | "cbr" | "cb7" => OwnedMediaClassification::EbookComic,
            _ => OwnedMediaClassification::Unknown,
        },
        DetectedKind::Video => {
            if library_content_type == Some("podcasts")
                || lower_path.contains("/podcasts/")
                || lower_path.starts_with("podcasts/")
                || lower_path.contains("podcast")
            {
                return OwnedMediaClassification::VideoPodcast;
            }
            let fname = Path::new(rel_path)
                .file_name()
                .and_then(|f| f.to_str())
                .unwrap_or(rel_path);
            let parsed = crate::parse_video_filename(fname, Some(rel_path));
            if parsed.inferred_kind == ItemKind::Episode {
                OwnedMediaClassification::TvEpisode
            } else {
                OwnedMediaClassification::Movie
            }
        }
        DetectedKind::Audio => {
            let is_ab = library_content_type == Some("audiobooks")
                || ext == "m4b"
                || lower_path.contains("/audiobooks/")
                || lower_path.starts_with("audiobooks/")
                || audio_scan.is_some_and(|s| s.is_audiobook_hint);
            if is_ab {
                return OwnedMediaClassification::Audiobook;
            }
            let is_pod = library_content_type == Some("podcasts")
                || lower_path.contains("/podcasts/")
                || lower_path.starts_with("podcasts/")
                || audio_scan.is_some_and(|s| s.is_podcast_hint);
            if is_pod {
                return OwnedMediaClassification::AudioPodcast;
            }
            OwnedMediaClassification::MusicTrack
        }
        _ => OwnedMediaClassification::Unknown,
    }
}

#[cfg(test)]
mod placeholder_tag_tests {
    use super::*;

    #[test]
    fn links_and_zeros_are_dropped() {
        let mut out = AudioScanResult {
            title: Some("MEDASIN - Territory".into()),
            album: Some("youtube.com/watch?v=IirEFg5kUa8".into()),
            year: Some(0),
            track_number: Some(0),
            disc_number: Some(0),
            ..Default::default()
        };
        drop_placeholder_tags(&mut out);
        assert_eq!(out.title.as_deref(), Some("MEDASIN - Territory"));
        assert_eq!(out.album, None);
        assert_eq!(
            (out.year, out.track_number, out.disc_number),
            (None, None, None)
        );
        assert!(is_link_tag("https://soundcloud.com/x"));
        assert!(!is_link_tag("Monstercat 018 - Frontier"));
    }

    #[test]
    fn generic_ripper_tags_are_dropped_but_real_compilation_artist_survives() {
        let mut out = AudioScanResult {
            artist: Some("Unknown Artist".into()),
            album_artist: Some("Various Artists".into()),
            album: Some("Unknown Album".into()),
            title: Some("Track 4".into()),
            track_number: Some(4),
            ..Default::default()
        };
        drop_placeholder_tags(&mut out);
        assert_eq!(
            (
                out.artist,
                out.album_artist,
                out.album,
                out.title,
                out.track_number
            ),
            (None, Some("Various Artists".into()), None, None, Some(4))
        );
    }
}
