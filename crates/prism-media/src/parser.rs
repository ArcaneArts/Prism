use std::sync::OnceLock;

use prism_core::ItemKind;
use regex::Regex;

#[derive(Debug, Clone, PartialEq)]
pub struct ParsedVideoName {
    pub inferred_kind: ItemKind,
    pub clean_title: String,
    pub year: Option<i32>,
    pub season_number: Option<i32>,
    pub episode_number: Option<i32>,
    pub edition: Option<String>,
    /// Explicit Jellyfin/Plex-style `[tmdbid-12345]` / `{tmdb-12345}` tag if present.
    pub explicit_tmdb_id: Option<String>,
    /// True when the path or filename matches Jellyfin extra/bonus conventions
    /// (`Extras/`, `Behind the Scenes/`, `-trailer`, `-featurette`, `making of`, etc.).
    pub looks_like_extra: bool,
    /// True when the file lives inside a TV/Season directory hierarchy without an `SxxExx` tag.
    pub inside_tv_folder: bool,
    /// True when the filename looks like a generic camera/dump name, extra, or ambiguous clip
    /// so automatic matching should stay conservative and leave it in Pending.
    pub looks_ambiguous: bool,
}

fn tv_sxe_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)(?:^|[.\s_\-\(\[])S(\d{1,2})\s*E(\d{1,3})(?:[\-\s]?E\d{1,3})?").unwrap()
    })
}

fn tv_x_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)(?:^|[.\s_\-])(\d{1,2})x(\d{2,3})(?:$|[.\s_\-])").unwrap())
}

fn year_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?:^|[.\s_\-\(\[])((?:19|20)\d{2})(?:$|[.\s_\-\)\]])").unwrap())
}

fn tmdb_tag_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)[\[\{]tmdb(?:id)?[-=:](\d+)[\]\}]").unwrap())
}

fn noise_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)\b(2160p|1080p|720p|480p|4k|uhd|hdr10\+?|hdr|dv|dolby\.?vision|bluray|bdrip|brrip|web-?dl|webrip|remux|hdtv|dvdrip|x264|x265|h\.?264|h\.?265|hevc|av1|aac|ac3|dts|truehd|atmos|flac|10bit|proper|repack)\b.*$").unwrap()
    })
}

fn ambiguous_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)^(img|dsc|vid|mov|video|clip|movie|file|sample|test|recording|mystery|untitled|unknown|capture|screen|download|part|ep|episode|disc|disk|title|track|chapter|bonus|extra|extras|featurette|promo|teaser|trailer)[\s_\-]*\d*$").unwrap()
    })
}

fn season_folder_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)^(?:season|series|s)\s*0*(\d{1,2})$").unwrap())
}

/// Jellyfin-compatible extra folder names (normalized: lowercase, alphanumeric/spaces collapsed).
const EXTRA_FOLDER_NAMES: &[&str] = &[
    "extras",
    "extra",
    "specials",
    "special features",
    "behind the scenes",
    "behindthescenes",
    "featurettes",
    "featurette",
    "deleted scenes",
    "deleted scene",
    "deleted",
    "interviews",
    "interview",
    "scenes",
    "samples",
    "sample",
    "shorts",
    "short",
    "trailers",
    "trailer",
    "other",
    "bonus",
    "bonus features",
    "bonus discs",
    "making of",
    "makingof",
    "bloopers",
    "gag reel",
    "outtakes",
    "promos",
    "promo",
    "teasers",
    "teaser",
    "commentary",
    "season 0",
    "season 00",
    "theme music",
    "backdrops",
];

/// Jellyfin-compatible filename suffix markers (e.g. `Movie-trailer.mp4`, `Show-behindthescenes.mkv`).
const EXTRA_SUFFIXES: &[&str] = &[
    "trailer",
    "behindthescenes",
    "deleted",
    "deletedscene",
    "featurette",
    "interview",
    "scene",
    "short",
    "sample",
    "other",
    "extra",
    "clip",
    "promo",
    "teaser",
    "blooper",
    "bloopers",
    "gagreel",
    "makingof",
    "outtake",
    "outtakes",
];

/// Explicit multi-word extra phrases anywhere in a filename stem.
const EXTRA_PHRASES: &[&str] = &[
    "behind the scenes",
    "making of",
    "deleted scene",
    "deleted scenes",
    "gag reel",
    "bonus feature",
    "bonus features",
    "special feature",
    "special features",
    "cast interview",
    "audio commentary",
    "sneak peek",
    "featurette",
    "blooper",
    "bloopers",
    "outtake",
    "outtakes",
];

const TV_ROOT_FOLDERS: &[&str] = &["tv", "tv shows", "shows", "series", "television"];

fn normalize_segment(seg: &str) -> String {
    seg.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                ' '
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn path_has_extra_folder(relative_path: Option<&str>) -> bool {
    let Some(rel) = relative_path else {
        return false;
    };
    let segments: Vec<&str> = rel.split(['/', '\\']).collect();
    if segments.len() <= 1 {
        return false;
    }
    for dir in &segments[..segments.len() - 1] {
        let norm = normalize_segment(dir);
        if EXTRA_FOLDER_NAMES.contains(&norm.as_str()) {
            return true;
        }
    }
    false
}

fn path_is_inside_tv_folder(relative_path: Option<&str>) -> bool {
    let Some(rel) = relative_path else {
        return false;
    };
    let segments: Vec<&str> = rel.split(['/', '\\']).collect();
    if segments.len() <= 1 {
        return false;
    }
    for dir in &segments[..segments.len() - 1] {
        let norm = normalize_segment(dir);
        if TV_ROOT_FOLDERS.contains(&norm.as_str()) || season_folder_regex().is_match(&norm) {
            return true;
        }
    }
    false
}

fn stem_looks_like_extra(stem: &str) -> bool {
    // Check explicit Jellyfin `-suffix` / `_suffix` / `.suffix` at the end of the stem.
    let lower = stem.trim().to_ascii_lowercase();
    for sep in ['-', '_', '.', ' '] {
        if let Some((_, tail)) = lower.rsplit_once(sep) {
            let clean_tail = tail.trim_matches(|c: char| !c.is_ascii_alphanumeric());
            if EXTRA_SUFFIXES.contains(&clean_tail) {
                return true;
            }
        }
    }
    let norm = normalize_segment(stem);
    for phrase in EXTRA_PHRASES {
        if norm == *phrase
            || norm.starts_with(&format!("{phrase} "))
            || norm.ends_with(&format!(" {phrase}"))
            || norm.contains(&format!(" {phrase} "))
        {
            return true;
        }
    }
    false
}

/// Parses a movie or TV filename (optionally with its parent folder path for extra context).
pub fn parse_video_filename(filename: &str, relative_path: Option<&str>) -> ParsedVideoName {
    let stem = filename
        .rsplit_once('.')
        .map(|(s, _)| s)
        .unwrap_or(filename);

    let explicit_tmdb_id = tmdb_tag_regex()
        .captures(stem)
        .or_else(|| relative_path.and_then(|r| tmdb_tag_regex().captures(r)))
        .and_then(|c| c.get(1).map(|m| m.as_str().to_string()));

    let looks_like_extra = path_has_extra_folder(relative_path) || stem_looks_like_extra(stem);
    let inside_tv_folder = path_is_inside_tv_folder(relative_path);

    // Check TV S01E02 or 1x02 pattern (note: Season 00 / Specials or extra folder still marks extra).
    let tv_match = tv_sxe_regex()
        .captures(stem)
        .or_else(|| tv_x_regex().captures(stem));

    if let Some(caps) = tv_match {
        let season: i32 = caps
            .get(1)
            .and_then(|m| m.as_str().parse().ok())
            .unwrap_or(1);
        let episode: i32 = caps
            .get(2)
            .and_then(|m| m.as_str().parse().ok())
            .unwrap_or(1);
        let match_start = caps.get(0).map(|m| m.start()).unwrap_or(0);
        let prefix = stem[..match_start].trim();

        let (raw_show, year_from_prefix) = if !prefix.is_empty() {
            extract_title_and_year(prefix)
        } else if let Some(rel) = relative_path {
            // Fall back to parent folder name (skipping "Season 01")
            let parent_show = rel
                .split(['/', '\\'])
                .rev()
                .skip(1)
                .find(|seg| {
                    let norm = normalize_segment(seg);
                    !season_folder_regex().is_match(&norm)
                        && !EXTRA_FOLDER_NAMES.contains(&norm.as_str())
                        && !TV_ROOT_FOLDERS.contains(&norm.as_str())
                })
                .unwrap_or(stem);
            extract_title_and_year(parent_show)
        } else {
            (String::new(), None)
        };

        let year = year_from_prefix.or_else(|| {
            relative_path.and_then(|r| {
                year_regex()
                    .captures(r)
                    .and_then(|c| c.get(1)?.as_str().parse().ok())
            })
        });

        let looks_ambiguous =
            looks_like_extra || raw_show.is_empty() || ambiguous_regex().is_match(&raw_show);
        return ParsedVideoName {
            inferred_kind: ItemKind::Episode,
            clean_title: if raw_show.is_empty() {
                clean_separators(stem)
            } else {
                raw_show
            },
            year,
            season_number: Some(season),
            episode_number: Some(episode),
            edition: None,
            explicit_tmdb_id,
            looks_like_extra,
            inside_tv_folder: true,
            looks_ambiguous,
        };
    }

    // Non-episode video: check movie parsing, but never auto-match extras or bare clips in TV folders.
    let edition = detect_edition(stem);
    let stem_without_tags = tmdb_tag_regex().replace_all(stem, "");
    let (clean_title, year) = extract_title_and_year(&stem_without_tags);
    let year = year.or_else(|| {
        relative_path.and_then(|r| {
            year_regex()
                .captures(r)
                .and_then(|c| c.get(1)?.as_str().parse().ok())
        })
    });

    let normalized_for_ambig = clean_title.replace(['_', '-'], " ");
    let looks_ambiguous = looks_like_extra
        || inside_tv_folder
        || clean_title.len() < 2
        || ambiguous_regex().is_match(normalized_for_ambig.trim())
        || normalized_for_ambig
            .to_ascii_lowercase()
            .starts_with("mystery clip");

    ParsedVideoName {
        inferred_kind: ItemKind::Movie,
        clean_title,
        year,
        season_number: None,
        episode_number: None,
        edition,
        explicit_tmdb_id,
        looks_like_extra,
        inside_tv_folder,
        looks_ambiguous,
    }
}

fn extract_title_and_year(raw: &str) -> (String, Option<i32>) {
    let mut year = None;
    let mut cut_at = raw.len();

    if let Some(caps) = year_regex().captures(raw) {
        if let Some(m) = caps.get(1) {
            if let Ok(y) = m.as_str().parse::<i32>() {
                if (1900..=2035).contains(&y) {
                    year = Some(y);
                    cut_at = cut_at.min(caps.get(0).unwrap().start());
                }
            }
        }
    }

    let before_year = &raw[..cut_at];
    let stripped = noise_regex().replace(before_year, "");
    let clean = clean_separators(&stripped);
    (clean, year)
}

fn clean_separators(input: &str) -> String {
    let replaced = input.replace(['.', '_'], " ");
    let trimmed =
        replaced.trim_matches(|c: char| c.is_whitespace() || c == '-' || c == '(' || c == '[');
    trimmed.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn detect_edition(stem: &str) -> Option<String> {
    let lower = stem.to_ascii_lowercase();
    if lower.contains("director") && lower.contains("cut") {
        Some("Director's Cut".to_string())
    } else if lower.contains("extended") {
        Some("Extended Edition".to_string())
    } else if lower.contains("unrated") {
        Some("Unrated".to_string())
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_movie_tv_and_ambiguous_names() {
        let m = parse_video_filename("Big.Buck.Bunny.2008.1080p.BluRay.x264.mp4", None);
        assert_eq!(m.inferred_kind, ItemKind::Movie);
        assert_eq!(m.clean_title, "Big Buck Bunny");
        assert_eq!(m.year, Some(2008));
        assert!(!m.looks_ambiguous);
        assert!(!m.looks_like_extra);

        let tv = parse_video_filename(
            "Sherlock.Holmes.S01E01.The.Case.of.the.Cunningham.Heritage.mkv",
            Some("TV/Sherlock Holmes (1954)/Season 01/Sherlock.Holmes.S01E01.mkv"),
        );
        assert_eq!(tv.inferred_kind, ItemKind::Episode);
        assert_eq!(tv.clean_title, "Sherlock Holmes");
        assert_eq!(tv.year, Some(1954));
        assert_eq!(tv.season_number, Some(1));
        assert_eq!(tv.episode_number, Some(1));
        assert!(!tv.looks_ambiguous);

        let ambig = parse_video_filename("mystery_clip_01.mp4", None);
        assert!(ambig.looks_ambiguous);
    }

    #[test]
    fn flags_jellyfin_extras_behind_the_scenes_and_tv_folder_clips() {
        let bts_folder = parse_video_filename(
            "Interrogation.mkv",
            Some("True Blood/Season 1/Behind the Scenes/Interrogation.mkv"),
        );
        assert!(bts_folder.looks_like_extra);
        assert!(bts_folder.inside_tv_folder);
        assert!(bts_folder.looks_ambiguous);

        let extras_folder = parse_video_filename(
            "Interrogation.mkv",
            Some("True Blood (2008)/Extras/Interrogation.mkv"),
        );
        assert!(extras_folder.looks_like_extra);
        assert!(extras_folder.looks_ambiguous);

        let bts_name =
            parse_video_filename("True Blood - Behind the Scenes - Interrogation.mkv", None);
        assert!(bts_name.looks_like_extra);
        assert!(bts_name.looks_ambiguous);

        let suffix = parse_video_filename("Inception (2010)-trailer.mp4", None);
        assert!(suffix.looks_like_extra);
        assert!(suffix.looks_ambiguous);

        let tv_clip = parse_video_filename(
            "Interrogation.mkv",
            Some("True Blood/Season 01/Interrogation.mkv"),
        );
        assert!(tv_clip.inside_tv_folder);
        assert!(tv_clip.looks_ambiguous);

        let tagged = parse_video_filename(
            "The Matrix (1999) [tmdbid-603].mkv",
            Some("Movies/The Matrix (1999) [tmdbid-603]/The Matrix (1999).mkv"),
        );
        assert_eq!(tagged.explicit_tmdb_id.as_deref(), Some("603"));
        assert!(!tagged.looks_ambiguous);
    }
}
