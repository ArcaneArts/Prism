//! A podcast episode's show, title, numbers and date from its path or title tag.
//!
//! Episode names usually repeat the show (`Huberman Lab - Sleep Toolkit`, `SYSK - How Coffee
//! Works`), number the episode (`#400 – Elon Musk`, `Show 68 - …`, `S01 Episode 01 - …`) or date
//! it (`LTT - 2024-05-01 - The Lab Tour`). Those parts move into their own fields and the title
//! keeps the rest.

use std::path::Path;
use std::sync::OnceLock;

use regex::Regex;

use crate::parser::normalize_title;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParsedPodcastName {
    /// The show, from a tag or the nearest folder that names one.
    pub show: Option<String>,
    pub title: String,
    pub season: Option<i32>,
    pub episode: Option<i32>,
    /// `YYYY-MM-DD`.
    pub published: Option<String>,
}

/// Folders that don't name a show.
const GENERIC_FOLDERS: &[&str] = &[
    "podcasts",
    "podcast",
    "video",
    "videos",
    "audio",
    "episodes",
    "downloads",
    "download",
    "media",
    "listen",
    "watch",
];

fn re(cell: &'static OnceLock<Regex>, pattern: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pattern).expect("valid regex"))
}

fn season_folder_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    re(&RE, r"(?i)^(?:season|series|s)\s*\d{1,3}$|^(?:19|20)\d{2}$")
}

fn separator_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    re(&RE, r"^\s*(?:[-:|.]\s*)?")
}

fn date_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    re(
        &RE,
        r"^((?:19|20)\d{2})[-._ ]?(\d{2})[-._ ]?(\d{2})(?:\b|$)\s*(?:[-:|]\s*)?",
    )
}

fn trailing_date_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    re(
        &RE,
        r"\s*[-:|(\[]?\s*((?:19|20)\d{2})-(\d{2})-(\d{2})[)\]]?$",
    )
}

fn season_episode_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    re(
        &RE,
        r"(?i)^s(\d{1,2})\s*(?:e|episode\s*|ep\.?\s*)(\d{1,4})\b\s*(?:[-:|.]\s*)?",
    )
}

fn episode_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    re(
        &RE,
        r"(?i)^(?:show|episode|ep\.?|e|#)\s*#?\s*(\d{1,5})\b\s*(?:[-:|.]\s*)?",
    )
}

/// `400 - Title`: a number followed by a separator.
fn bare_number_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    re(&RE, r"^(\d{1,4})\s*[-:|.]\s+")
}

fn collapse(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn tidy(s: &str) -> String {
    let mut s = s.replace('_', " ").replace(['–', '—'], "-");
    // `planet-money-2024-01-03`: dashes between words were spaces.
    if !s.contains(' ') && s.matches('-').count() >= 2 {
        s = s.replace('-', " ");
    }
    collapse(&s)
}

fn is_valid_date(y: &str, m: &str, d: &str) -> bool {
    let (Ok(_), Ok(m), Ok(d)) = (y.parse::<i32>(), m.parse::<u32>(), d.parse::<u32>()) else {
        return false;
    };
    (1..=12).contains(&m) && (1..=31).contains(&d)
}

/// The initials of a show of two or more words (`Stuff You Should Know` → `sysk`).
fn acronym(show: &str) -> Option<String> {
    let words: Vec<&str> = show.split_whitespace().collect();
    (words.len() >= 2).then(|| {
        words
            .iter()
            .filter_map(|w| w.chars().find(|c| c.is_alphanumeric()))
            .flat_map(char::to_lowercase)
            .collect()
    })
}

/// Removes the show's name (or its initials) from the front of `s`, with what separates it.
fn strip_show<'a>(s: &'a str, show: &str) -> Option<&'a str> {
    let show_key = normalize_title(show);
    if show_key.is_empty() {
        return None;
    }
    // Walk the words of `s` until their normalized form equals the show's.
    let mut end = 0;
    for (idx, _) in s.char_indices().chain(std::iter::once((s.len(), ' '))) {
        if idx == 0 || !s.is_char_boundary(idx) {
            continue;
        }
        let head = &s[..idx];
        let next = s[idx..].chars().next();
        if next.is_some_and(char::is_alphanumeric) {
            continue;
        }
        let key = normalize_title(head);
        if key == show_key || acronym(show).is_some_and(|a| a == key.replace(' ', "")) {
            end = idx;
            break;
        }
        if key.len() > show_key.len() {
            break;
        }
    }
    if end == 0 {
        return None;
    }
    // Only a separator, a number or a date may follow: `Radiolab Presents: …` keeps its words.
    let rest = &s[end..];
    let trimmed = rest.trim_start();
    let follows_number = trimmed.is_empty()
        || trimmed
            .starts_with(|c: char| c.is_ascii_digit() || matches!(c, '-' | ':' | '|' | '.' | '#'))
        || season_episode_re().is_match(trimmed)
        || episode_re().is_match(trimmed);
    if !follows_number {
        return None;
    }
    let rest = &rest[separator_re().find(rest).map_or(0, |m| m.end())..];
    Some(rest.trim_start())
}

/// Cleans an episode's title (from a tag or its file name) given its show.
pub fn clean_episode_title(raw: &str, show: Option<&str>) -> ParsedPodcastName {
    let original = tidy(raw);
    let mut s = original.clone();
    let mut out = ParsedPodcastName::default();
    for _ in 0..6 {
        let before = s.clone();
        if let Some(rest) = show.and_then(|sh| strip_show(&s, sh)) {
            s = rest.to_string();
        }
        if let Some(c) = date_re().captures(&s) {
            if is_valid_date(&c[1], &c[2], &c[3]) {
                out.published = Some(format!("{}-{}-{}", &c[1], &c[2], &c[3]));
                s = s[c.get(0).map_or(0, |m| m.end())..].to_string();
            }
        }
        if let Some(c) = season_episode_re().captures(&s) {
            out.season = c[1].parse().ok();
            out.episode = c[2].parse().ok();
            s = s[c.get(0).map_or(0, |m| m.end())..].to_string();
        } else if let Some(c) = episode_re().captures(&s) {
            out.episode = c[1].parse().ok();
            s = s[c.get(0).map_or(0, |m| m.end())..].to_string();
        } else if let Some(c) = bare_number_re().captures(&s) {
            out.episode = c[1].parse().ok();
            s = s[c.get(0).map_or(0, |m| m.end())..].to_string();
        }
        s = s.trim().to_string();
        if s == before {
            break;
        }
    }
    if let Some(c) = trailing_date_re().captures(&s) {
        if is_valid_date(&c[1], &c[2], &c[3]) {
            out.published
                .get_or_insert_with(|| format!("{}-{}-{}", &c[1], &c[2], &c[3]));
            s = trailing_date_re().replace(&s, "").into_owned();
        }
    }
    // A bare number left over is the episode (`This American Life 800`).
    if out.episode.is_none() {
        if let Ok(n) = s.trim().parse::<i32>() {
            out.episode = Some(n);
            s.clear();
        }
    }
    let s = collapse(s.trim_matches(|c: char| c.is_whitespace() || matches!(c, '-' | ':' | '|')));
    // Nothing worth calling a title left: keep the name as it was.
    out.title = if s.chars().any(char::is_alphabetic) {
        s
    } else {
        original
    };
    out
}

/// Parses an episode's path relative to its source.
pub fn parse_podcast_path(relative_path: &str) -> ParsedPodcastName {
    let path = Path::new(relative_path);
    let stem = path
        .file_stem()
        .and_then(|f| f.to_str())
        .unwrap_or(relative_path);
    let show = path.parent().and_then(|p| {
        p.components()
            .rev()
            .filter_map(|c| c.as_os_str().to_str())
            .map(|c| collapse(&c.replace('_', " ")))
            .find(|c| {
                let lower = c.to_ascii_lowercase();
                !lower.is_empty()
                    && !GENERIC_FOLDERS.contains(&lower.as_str())
                    && !season_folder_re().is_match(c)
            })
    });
    let mut parsed = clean_episode_title(stem, show.as_deref());
    parsed.show = show;
    parsed
}

/// Recognize a video podcast by its container tags even when Import All
/// receives the file without the folder that named the show.
pub fn tagged_video_podcast(probe: &serde_json::Value, path: &str) -> Option<ParsedPodcastName> {
    let tags = probe.get("format")?.get("tags")?.as_object()?;
    let tag = |key: &str| {
        let (_, value) = tags
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(key))?;
        value.as_str().map(str::trim)
    };
    let genre = tag("genre").is_some_and(|genre| {
        genre.split([';', ',']).any(|part| {
            ["podcast", "podcasts", "video podcast"]
                .iter()
                .any(|name| part.trim().eq_ignore_ascii_case(name))
        })
    });
    if !genre && !tag("podcast").is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true")) {
        return None;
    }

    let name = |key: &str| {
        tag(key).filter(|v| !crate::audio::is_link_tag(v) && !crate::is_placeholder_audio_tag(v))
    };
    let named = parse_podcast_path(path);
    let show = name("album").map(str::to_owned).or(named.show);
    let mut episode = clean_episode_title(name("title").unwrap_or(&named.title), show.as_deref());
    episode.show = show;
    episode.episode = episode.episode.or(named.episode);
    episode.season = episode.season.or(named.season);
    episode.published = episode.published.or(named.published);
    Some(episode)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn container_tags_identify_video_podcasts_without_a_folder() {
        let tags = serde_json::json!({"format":{"tags":{
            "GENRE":"Science; Video Podcast", "ALBUM":" Night Sky ", "title":"Night Sky - Orbits"
        }}});
        let episode = tagged_video_podcast(&tags, "S02E03 - Export.mp4").unwrap();
        assert_eq!(episode.show.as_deref(), Some("Night Sky"));
        assert_eq!(episode.title, "Orbits");
        assert_eq!((episode.season, episode.episode), (Some(2), Some(3)));

        let tags = serde_json::json!({"format":{"tags":{
            "podcast":"1", "album":"https://example.org", "title":"Untitled"
        }}});
        let episode = tagged_video_podcast(&tags, "In Orbit/Stars.mp4").unwrap();
        assert_eq!(episode.show.as_deref(), Some("In Orbit"));
        assert_eq!(episode.title, "Stars");
    }

    #[test]
    fn a_podcast_reference_alone_does_not_reclassify_a_film() {
        let probe = serde_json::json!({
            "format":{"tags":{"title":"My Podcast", "genre":"Podcast documentary", "podcast":"0"}},
            "streams":[{"codec_type":"audio", "tags":{"genre":"Podcast"}}]
        });
        assert!(tagged_video_podcast(&probe, "A Film (2007).mp4").is_none());
    }

    fn title(
        path: &str,
    ) -> (
        String,
        Option<String>,
        Option<i32>,
        Option<i32>,
        Option<String>,
    ) {
        let p = parse_podcast_path(path);
        (p.title, p.show, p.season, p.episode, p.published)
    }

    #[test]
    fn show_names_numbers_and_dates_leave_the_title() {
        let t = title("Podcasts/Huberman Lab/Huberman Lab - Sleep Toolkit.mp3");
        assert_eq!(
            (t.0.as_str(), t.1.as_deref()),
            ("Sleep Toolkit", Some("Huberman Lab"))
        );
        let t = title("Podcasts/Stuff You Should Know/SYSK - How Coffee Works.mp3");
        assert_eq!(t.0, "How Coffee Works");
        let t = title("Podcasts/Video/Linus Tech Tips/LTT - 2024-05-01 - The Lab Tour.mp4");
        assert_eq!(
            (t.0.as_str(), t.1.as_deref()),
            ("The Lab Tour", Some("Linus Tech Tips"))
        );
        assert_eq!(t.4.as_deref(), Some("2024-05-01"));
        let t = title("Podcasts/Lex Fridman Podcast/#400 – Elon Musk.mp3");
        assert_eq!((t.0.as_str(), t.3), ("Elon Musk", Some(400)));
        let t = title("Podcasts/Hardcore History/Show 68 - Blueprint for Armageddon I.mp3");
        assert_eq!(
            (t.0.as_str(), t.3),
            ("Blueprint for Armageddon I", Some(68))
        );
        let t = title("Podcasts/Serial/Season 1/S01 Episode 01 - The Alibi.mp3");
        assert_eq!(
            (t.0.as_str(), t.1.as_deref()),
            ("The Alibi", Some("Serial"))
        );
        assert_eq!((t.2, t.3), (Some(1), Some(1)));
        let t = title("Podcasts/Video/Hot Ones/Hot Ones S23E01 Margot Robbie.mp4");
        assert_eq!(
            (t.0.as_str(), t.2, t.3),
            ("Margot Robbie", Some(23), Some(1))
        );
        let t = title(
            "Podcasts/Conan O'Brien Needs A Friend/Conan O'Brien Needs A Friend - Tom Hanks.mp3",
        );
        assert_eq!(t.0, "Tom Hanks");
        let t = title("Podcasts/The Daily/2024-03-14 - The Election.mp3");
        assert_eq!(
            (t.0.as_str(), t.4.as_deref()),
            ("The Election", Some("2024-03-14"))
        );
    }

    #[test]
    fn names_with_nothing_else_stay_whole() {
        let t = title("Podcasts/The Daily/The Daily - 2024-03-15.mp3");
        assert_eq!(
            (t.0.as_str(), t.4.as_deref()),
            ("The Daily - 2024-03-15", Some("2024-03-15"))
        );
        let t = title("Podcasts/This American Life/This American Life 800.mp3");
        assert_eq!((t.0.as_str(), t.3), ("This American Life 800", Some(800)));
        let t = title("Podcasts/Planet Money/planet-money-2024-01-03.mp3");
        assert_eq!(t.4.as_deref(), Some("2024-01-03"));
        assert_eq!(t.1.as_deref(), Some("Planet Money"));
        // A title that merely starts like the show keeps its words.
        let p = clean_episode_title("Radiolab Presents: Gonads", Some("Radiolab"));
        assert_eq!(p.title, "Radiolab Presents: Gonads");
        let p = clean_episode_title("99 Problems", Some("Some Show"));
        assert_eq!(p.title, "99 Problems");
    }
}
