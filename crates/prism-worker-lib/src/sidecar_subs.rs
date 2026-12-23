//! Sidecar subtitles: `.srt` / `.vtt` / `.ass` files next to a video become that item's subtitle
//! tracks (`media_files.role = 'subtitle'`), so the HTML5 player, cast links and mpv all get them.
//!
//! A subtitle belongs to a video in the same folder when its name starts with the video's name:
//! `Heat (1995).srt`, `Heat (1995).en.srt`, `Heat (1995).en.forced.srt`, `Heat (1995).eng.sdh.srt`.
//! A `Subs` or `Subtitles` folder belongs to the one video in the folder above it
//! (`Subs/2_English.srt`). The dotted (or `_`-separated) words after the video's name say the
//! language and whether the track is forced, SDH or the default.

use std::collections::HashMap;

use prism_core::Result;
use prism_db::repos::catalog as catalog_repo;
use prism_db::repos::catalog::SourceObjectRow;
use uuid::Uuid;

use crate::state::WorkerState;

/// What a subtitle's file name says about it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SidecarTags {
    /// ISO 639-1 (`en`) for the languages in `LANGUAGES`; other words are left alone.
    pub language: Option<String>,
    pub forced: bool,
    pub sdh: bool,
    pub default: bool,
}

/// Subtitle formats the players read. `.sub` / `.sup` are image formats nothing here renders.
pub fn is_sidecar_subtitle(filename: &str) -> bool {
    matches!(
        extension(filename).as_deref(),
        Some("srt" | "vtt" | "ass" | "ssa")
    )
}

fn extension(path: &str) -> Option<String> {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase())
}

fn split_dir(path: &str) -> (&str, &str) {
    match path.rsplit_once('/') {
        Some((dir, name)) => (dir, name),
        None => ("", path),
    }
}

fn stem(name: &str) -> &str {
    name.rsplit_once('.').map(|(s, _)| s).unwrap_or(name)
}

/// The video (by relative path) a subtitle belongs to, and its tags; `None` when no video fits.
pub fn match_sidecar<'a>(subtitle: &str, videos: &[&'a str]) -> Option<(&'a str, SidecarTags)> {
    let (dir, name) = split_dir(subtitle);
    let sub_stem = stem(name);
    let sub_lower = sub_stem.to_lowercase();

    // Same folder: the longest video name the subtitle's name starts with.
    let mut best: Option<(&'a str, usize)> = None;
    for &video in videos {
        let (vdir, vname) = split_dir(video);
        if vdir != dir {
            continue;
        }
        let vstem = stem(vname).to_lowercase();
        let fits = sub_lower == vstem
            || (sub_lower.starts_with(&vstem)
                && sub_lower[vstem.len()..].starts_with(['.', '_', ' ', '-']));
        if fits && best.is_none_or(|(_, len)| vstem.len() > len) {
            best = Some((video, vstem.len()));
        }
    }
    if let Some((video, len)) = best {
        return Some((video, parse_tags(&sub_stem[len..])));
    }

    // `Subs/` or `Subtitles/` under a folder with exactly one video.
    let (parent, folder) = split_dir(dir);
    if !dir.is_empty()
        && matches!(
            folder.to_ascii_lowercase().as_str(),
            "subs" | "subtitles" | "sub"
        )
    {
        let mut in_parent = videos.iter().filter(|v| split_dir(v).0 == parent);
        if let (Some(&video), None) = (in_parent.next(), in_parent.next()) {
            return Some((video, parse_tags(sub_stem)));
        }
    }
    None
}

/// Reads `.en.forced`, `_English`, `.eng.sdh`, `.default` and the like.
pub fn parse_tags(rest: &str) -> SidecarTags {
    let mut tags = SidecarTags::default();
    for word in rest
        .split(['.', '_', ' ', '-', '[', ']', '(', ')'])
        .map(str::trim)
        .filter(|w| !w.is_empty())
    {
        let lower = word.to_ascii_lowercase();
        match lower.as_str() {
            "forced" | "foreign" => tags.forced = true,
            "sdh" | "cc" | "hi" => tags.sdh = true,
            "default" => tags.default = true,
            _ if tags.language.is_none() => tags.language = language_code(&lower),
            _ => {}
        }
    }
    tags
}

/// (ISO 639-1, ISO 639-2/B, ISO 639-2/T, English name) for the languages people tag files with.
const LANGUAGES: &[(&str, &str, &str, &str)] = &[
    ("en", "eng", "eng", "english"),
    ("fr", "fre", "fra", "french"),
    ("de", "ger", "deu", "german"),
    ("es", "spa", "spa", "spanish"),
    ("it", "ita", "ita", "italian"),
    ("pt", "por", "por", "portuguese"),
    ("nl", "dut", "nld", "dutch"),
    ("sv", "swe", "swe", "swedish"),
    ("no", "nor", "nor", "norwegian"),
    ("da", "dan", "dan", "danish"),
    ("fi", "fin", "fin", "finnish"),
    ("pl", "pol", "pol", "polish"),
    ("cs", "cze", "ces", "czech"),
    ("hu", "hun", "hun", "hungarian"),
    ("ro", "rum", "ron", "romanian"),
    ("el", "gre", "ell", "greek"),
    ("tr", "tur", "tur", "turkish"),
    ("ru", "rus", "rus", "russian"),
    ("uk", "ukr", "ukr", "ukrainian"),
    ("ar", "ara", "ara", "arabic"),
    ("he", "heb", "heb", "hebrew"),
    ("hi", "hin", "hin", "hindi"),
    ("th", "tha", "tha", "thai"),
    ("vi", "vie", "vie", "vietnamese"),
    ("id", "ind", "ind", "indonesian"),
    ("ja", "jpn", "jpn", "japanese"),
    ("ko", "kor", "kor", "korean"),
    ("zh", "chi", "zho", "chinese"),
];

pub(crate) fn track_language(tag: &str) -> Option<String> {
    if tag.len() > 160 {
        return None;
    }
    let lower = tag.trim().to_ascii_lowercase();
    let mut parts = lower.split(['-', '_']);
    let base = parts.next()?;
    if parts.any(|part| {
        !(1..=8).contains(&part.len()) || !part.bytes().all(|digit| digit.is_ascii_alphanumeric())
    }) {
        return None;
    }
    if matches!(base, "und" | "mul" | "zxx" | "mis") {
        return None;
    }
    language_code(base).or_else(|| {
        ((2..=3).contains(&base.len()) && base.bytes().all(|letter| letter.is_ascii_alphabetic()))
            .then(|| base.to_owned())
    })
}

fn language_code(word: &str) -> Option<String> {
    // "hi" is taken by SDH above; Hindi files use "hin" or "hindi".
    // Region variants (pt-BR, en_US) arrive split into words, so the bare code is enough.
    LANGUAGES
        .iter()
        .find(|(one, b, t, name)| *one == word || *b == word || *t == word || *name == word)
        .map(|(one, ..)| one.to_string())
}

/// "English", "English (Forced)", "English (SDH)", or the file name when the language is unknown.
pub fn track_label(language: Option<&str>, forced: bool, sdh: bool, filename: &str) -> String {
    let Some(code) = language else {
        return filename.to_string();
    };
    let name = LANGUAGES
        .iter()
        .find(|(one, ..)| *one == code)
        .map(|(.., name)| {
            let mut c = name.chars();
            c.next()
                .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
                .unwrap_or_default()
        })
        .unwrap_or_else(|| code.to_string());
    match (forced, sdh) {
        (true, _) => format!("{name} (Forced)"),
        (false, true) => format!("{name} (SDH)"),
        _ => name,
    }
}

/// Files each subtitle in `subtitles` under the item(s) holding the video it belongs to. Safe to
/// run on every scan: rows are upserted, and tags follow a renamed file.
pub async fn attach(
    state: &WorkerState,
    videos: &[SourceObjectRow],
    subtitles: &[SourceObjectRow],
) -> Result<u64> {
    if subtitles.is_empty() || videos.is_empty() {
        return Ok(0);
    }
    let by_path: HashMap<&str, Uuid> = videos
        .iter()
        .map(|v| (v.relative_path.as_str(), v.id))
        .collect();
    let paths: Vec<&str> = videos.iter().map(|v| v.relative_path.as_str()).collect();
    let mut attached = 0;
    for sub in subtitles {
        let Some((video, tags)) = match_sidecar(&sub.relative_path, &paths) else {
            continue;
        };
        attached += catalog_repo::attach_subtitle_file(
            state.db.pool(),
            by_path[video],
            sub.id,
            tags.language.as_deref(),
            tags.forced,
            tags.sdh,
            tags.default,
        )
        .await?;
    }
    Ok(attached)
}

/// One uploaded subtitle: files it under the video it belongs to in the same source. Returns the
/// items it now belongs to (none when no video fits; a later upload or scan can still match it).
pub async fn attach_uploaded(
    state: &WorkerState,
    subtitle: &SourceObjectRow,
    library_id: Uuid,
) -> Result<Vec<Uuid>> {
    let videos = catalog_repo::list_source_videos(state.db.pool(), subtitle.source_id).await?;
    attach(state, &videos, std::slice::from_ref(subtitle)).await?;
    let items: Vec<Uuid> = sqlx::query_scalar(
        "SELECT mf.item_id FROM media_files mf JOIN media_items mi ON mi.id = mf.item_id
         WHERE mf.source_object_id = $1 AND mf.role = 'subtitle' AND mi.library_id = $2",
    )
    .bind(subtitle.id)
    .bind(library_id)
    .fetch_all(state.db.pool())
    .await
    .map_err(|e| prism_core::PrismError::Database(format!("subtitle items lookup failed: {e}")))?;
    Ok(items)
}

#[cfg(test)]
mod tests {
    use super::*;

    const VIDEOS: &[&str] = &[
        "Movies/Heat (1995)/Heat (1995).mkv",
        "Movies/Heat (1995)/Heat (1995) - Extended.mkv",
        "Shows/Severance/Season 01/Severance - S01E01.mkv",
        "Shows/Severance/Season 01/Severance - S01E02.mkv",
        "Movies/Arrival (2016)/Arrival.2016.1080p.mkv",
    ];

    #[test]
    fn track_languages_accept_aliases_but_not_unknown_or_malformed_tags() {
        for tag in ["fr", "FRE", "fra", "French", "fr_CA"] {
            assert_eq!(track_language(tag).as_deref(), Some("fr"));
        }
        assert_eq!(track_language("pt-BR").as_deref(), Some("pt"));
        assert_eq!(track_language("cym").as_deref(), Some("cym"));
        for tag in ["", "und", "mul", "mis", "zxx", "12", "fr-", "fr-?!"] {
            assert_eq!(track_language(tag), None);
        }
    }

    #[test]
    fn same_folder_names_with_language_and_flags() {
        let m = match_sidecar("Movies/Heat (1995)/Heat (1995).en.forced.srt", VIDEOS).unwrap();
        assert_eq!(m.0, "Movies/Heat (1995)/Heat (1995).mkv");
        assert_eq!(
            m.1,
            SidecarTags {
                language: Some("en".into()),
                forced: true,
                sdh: false,
                default: false
            }
        );

        let m = match_sidecar(
            "Movies/Heat (1995)/Heat (1995) - Extended.fre.sdh.srt",
            VIDEOS,
        )
        .unwrap();
        assert_eq!(m.0, "Movies/Heat (1995)/Heat (1995) - Extended.mkv");
        assert_eq!(m.1.language.as_deref(), Some("fr"));
        assert!(m.1.sdh);

        let m = match_sidecar("Movies/Heat (1995)/Heat (1995).srt", VIDEOS).unwrap();
        assert_eq!(m.1, SidecarTags::default());

        let m = match_sidecar(
            "Shows/Severance/Season 01/Severance - S01E02.German.default.vtt",
            VIDEOS,
        )
        .unwrap();
        assert_eq!(m.0, "Shows/Severance/Season 01/Severance - S01E02.mkv");
        assert_eq!(m.1.language.as_deref(), Some("de"));
        assert!(m.1.default);
    }

    #[test]
    fn a_name_that_only_shares_a_prefix_is_not_a_match() {
        assert!(match_sidecar("Shows/Severance/Season 01/Severance - S01E0.srt", VIDEOS).is_none());
        assert!(match_sidecar("Movies/Heat (1995)/Heat (1995)2.srt", VIDEOS).is_none());
        assert!(match_sidecar("Movies/Other/Heat (1995).srt", VIDEOS).is_none());
    }

    #[test]
    fn a_subs_folder_belongs_to_the_only_video_above_it() {
        let m = match_sidecar("Movies/Arrival (2016)/Subs/2_English.srt", VIDEOS).unwrap();
        assert_eq!(m.0, "Movies/Arrival (2016)/Arrival.2016.1080p.mkv");
        assert_eq!(m.1.language.as_deref(), Some("en"));
        // Two videos above: no guessing.
        assert!(match_sidecar("Movies/Heat (1995)/Subs/English.srt", VIDEOS).is_none());
    }

    #[test]
    fn formats_and_labels() {
        assert!(
            is_sidecar_subtitle("a.SRT")
                && is_sidecar_subtitle("a.vtt")
                && is_sidecar_subtitle("a.ass")
        );
        assert!(
            !is_sidecar_subtitle("a.sup")
                && !is_sidecar_subtitle("a.sub")
                && !is_sidecar_subtitle("a.nfo")
        );
        assert_eq!(
            track_label(Some("en"), true, false, "x.srt"),
            "English (Forced)"
        );
        assert_eq!(
            track_label(Some("ja"), false, true, "x.srt"),
            "Japanese (SDH)"
        );
        assert_eq!(track_label(Some("de"), false, false, "x.srt"), "German");
        assert_eq!(track_label(None, false, false, "Heat.srt"), "Heat.srt");
        assert!(parse_tags(".hi").sdh);
        assert_eq!(parse_tags(".hin").language.as_deref(), Some("hi"));
        assert_eq!(parse_tags(".klingon").language, None);
    }
}
