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
    /// True when the filename looks like a generic camera/dump name (e.g. `mystery_clip_01.mp4`,
    /// `IMG_0012.mp4`, `video1.mkv`) so pre-upload Import All should warn & ask the user.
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

fn noise_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)\b(2160p|1080p|720p|480p|4k|uhd|hdr10\+?|hdr|dv|dolby\.?vision|bluray|bdrip|brrip|web-?dl|webrip|remux|hdtv|dvdrip|x264|x265|h\.?264|h\.?265|hevc|av1|aac|ac3|dts|truehd|atmos|flac|10bit|proper|repack)\b.*$").unwrap()
    })
}

fn ambiguous_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)^(img|dsc|vid|mov|video|clip|movie|file|sample|test|recording|mystery|untitled|unknown|capture|screen|download|part|ep|episode)[\s_\-]*\d*$").unwrap()
    })
}

/// Parses a movie or TV filename (optionally with its parent folder path for extra context).
pub fn parse_video_filename(filename: &str, relative_path: Option<&str>) -> ParsedVideoName {
    let stem = filename
        .rsplit_once('.')
        .map(|(s, _)| s)
        .unwrap_or(filename);

    // Check TV S01E02 or 1x02 pattern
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
                .split('/')
                .rev()
                .skip(1)
                .find(|seg| !seg.to_ascii_lowercase().starts_with("season"))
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

        let looks_ambiguous = raw_show.is_empty() || ambiguous_regex().is_match(&raw_show);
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
            looks_ambiguous,
        };
    }

    // Movie parsing
    let edition = detect_edition(stem);
    let (clean_title, year) = extract_title_and_year(stem);
    let year = year.or_else(|| {
        relative_path.and_then(|r| {
            year_regex()
                .captures(r)
                .and_then(|c| c.get(1)?.as_str().parse().ok())
        })
    });

    let normalized_for_ambig = clean_title.replace(['_', '-'], " ");
    let looks_ambiguous = clean_title.len() < 2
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
}
