//! `prism-cli scan --offline <dir>`: what the worker would make of a folder, without a worker.
//!
//! Read-only: files are opened for reading (tags, ebook metadata) and nothing is written.
//! Cloud-only files (iCloud Drive and other File Providers) are listed but never opened, so the
//! scan never triggers a download.

use std::path::Path;

use anyhow::{bail, Result};
use prism_core::DetectedKind;
use prism_media::{
    classify_owned_media, parse_audio_filename, parse_video_filename, scan_audio_file,
    scan_ebook_file, OwnedMediaClassification,
};
use serde::Serialize;

#[derive(Debug, Serialize)]
pub struct Guess {
    pub path: String,
    pub kind: String,
    pub title: Option<String>,
    pub detail: Option<String>,
    pub note: Option<String>,
}

pub struct Options<'a> {
    pub dir: &'a Path,
    pub content_type: Option<&'a str>,
    /// Read tags and ebook metadata (opens each file). Off: names and paths only.
    pub read_files: bool,
}

pub fn scan(o: Options<'_>) -> Result<Vec<Guess>> {
    if !o.dir.is_dir() {
        bail!("{} isn't a folder", o.dir.display());
    }
    let mut out = Vec::new();
    for e in walkdir::WalkDir::new(o.dir).sort_by_file_name() {
        let e = e?;
        if !e.file_type().is_file() {
            continue;
        }
        let rel = e
            .path()
            .strip_prefix(o.dir)?
            .to_string_lossy()
            .replace('\\', "/");
        let name = e.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        let ext = Path::new(&name)
            .extension()
            .and_then(|x| x.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let detected = DetectedKind::from_extension(&ext);
        if matches!(
            detected,
            DetectedKind::Unknown
                | DetectedKind::Artwork
                | DetectedKind::Sidecar
                | DetectedKind::Subtitle
        ) {
            continue;
        }
        let cloud_only = prism_storage::cloud::is_cloud_placeholder(e.path());
        let read = o.read_files && !cloud_only;
        let audio = if read && detected == DetectedKind::Audio {
            scan_audio_file(e.path()).ok()
        } else {
            None
        };
        let class = classify_owned_media(&rel, detected, audio.as_ref(), o.content_type);
        let mut g = Guess {
            path: rel.clone(),
            kind: kind_label(class).to_string(),
            title: None,
            detail: None,
            note: cloud_only.then(|| "cloud-only, not opened".to_string()),
        };
        match detected {
            DetectedKind::Video => {
                let p = parse_video_filename(&name, Some(&rel));
                g.title = Some(p.clean_title.clone());
                g.detail = match (p.season_number, p.episode_number, p.year) {
                    (Some(s), Some(ep), _) => Some(format!("S{s:02}E{ep:02}")),
                    (_, _, Some(y)) => Some(y.to_string()),
                    _ => None,
                };
                if p.looks_like_extra {
                    g.note = Some("extra".into());
                } else if p.looks_ambiguous {
                    g.note
                        .get_or_insert_with(|| "ambiguous name, would stay in Pending".into());
                }
            }
            DetectedKind::Audio => {
                let parsed = parse_audio_filename(&rel);
                let a = audio.as_ref();
                g.title = a.and_then(|a| a.title.clone()).or(Some(parsed.title));
                g.detail = a
                    .and_then(|a| a.artist.clone().or(a.album_artist.clone()))
                    .or(parsed.artist);
            }
            DetectedKind::Ebook => {
                if read {
                    if let Ok(b) = scan_ebook_file(e.path()) {
                        g.title = b.title;
                        g.detail = b.author;
                    }
                }
                if g.title.is_none() {
                    g.title = Path::new(&name)
                        .file_stem()
                        .map(|s| s.to_string_lossy().to_string());
                }
            }
            _ => {}
        }
        out.push(g);
    }
    Ok(out)
}

fn kind_label(c: OwnedMediaClassification) -> &'static str {
    match c {
        OwnedMediaClassification::Movie => "movie",
        OwnedMediaClassification::TvEpisode => "episode",
        OwnedMediaClassification::MusicTrack => "track",
        OwnedMediaClassification::Audiobook => "audiobook",
        OwnedMediaClassification::VideoPodcast => "video podcast",
        OwnedMediaClassification::AudioPodcast => "podcast",
        OwnedMediaClassification::EbookEpub => "epub",
        OwnedMediaClassification::EbookPdf => "pdf",
        OwnedMediaClassification::EbookComic => "comic",
        OwnedMediaClassification::Unknown => "unknown",
    }
}
