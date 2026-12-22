//! Video file names, read the way Plex and Jellyfin lay out a library: movies (`Title (Year)`,
//! scene names, stacked parts), episodes (`S01E02`, multi-episode files, `1x02`, daily shows by
//! date, anime absolute numbers, bare numbers inside a season folder) and extras. The folders
//! around a file count too: a show's folder names the show, a movie's `Title (Year)` folder names
//! the movie when the file name says nothing useful.

use std::sync::OnceLock;

use prism_core::ItemKind;
use regex::Regex;
use unicode_normalization::UnicodeNormalization;

#[derive(Debug, Clone, PartialEq)]
pub struct ParsedVideoName {
    pub inferred_kind: ItemKind,
    pub clean_title: String,
    /// Other names worth searching when `clean_title` finds nothing confident, best first: the
    /// show's or movie's folder name, or the file's own name when the folder's came first.
    pub alternate_titles: Vec<String>,
    pub year: Option<i32>,
    pub season_number: Option<i32>,
    pub episode_number: Option<i32>,
    /// Every episode the file holds, in order: `[1, 2]` for `S01E01-E02`, one entry for a single
    /// episode, empty when the file names no season and episode.
    pub episode_numbers: Vec<i32>,
    /// An anime-style absolute episode number with no season (`Show - 28`). The show's season
    /// list on the provider places it.
    pub absolute_episode: Option<i32>,
    /// The air date (`YYYY-MM-DD`) of a daily show's episode (`Show.2024.03.14`).
    pub air_date: Option<String>,
    /// The part of a movie split over several files (`- cd1`, `- pt2`, `.Part1`).
    pub part_number: Option<i32>,
    pub edition: Option<String>,
    /// Explicit Jellyfin/Plex-style `[tmdbid-12345]` / `{tmdb-12345}` tag if present.
    pub explicit_tmdb_id: Option<String>,
    /// Explicit `[imdbid-tt0118884]` / `{imdb-tt0118884}` tag if present.
    pub explicit_imdb_id: Option<String>,
    /// Explicit `[tvdbid-81189]` / `{tvdb-81189}` tag if present.
    pub explicit_tvdb_id: Option<String>,
    /// The country a show's name was tagged with (`The Office (UK)` → `GB`, `The.Office.US` →
    /// `US`), as an ISO 3166-1 code. The tag is not part of `clean_title`; it picks between
    /// same-named shows.
    pub country: Option<String>,
    /// True when the path or filename matches Jellyfin extra/bonus conventions
    /// (`Extras/`, `Behind the Scenes/`, `-trailer`, `-featurette`, `making of`, `NCOP`, etc.).
    pub looks_like_extra: bool,
    /// True when the file lives inside a TV/Season directory hierarchy without an `SxxExx` tag.
    pub inside_tv_folder: bool,
    /// True when the filename looks like a generic camera/dump name, extra, or ambiguous clip
    /// so automatic matching should stay conservative and leave it in Pending.
    pub looks_ambiguous: bool,
}

impl ParsedVideoName {
    /// The names to search for, best first and without repeats: `clean_title`, the alternates,
    /// then their other numeral spellings (`Rocky 2` and `Rocky II`).
    pub fn title_queries(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        let mut seen: Vec<String> = Vec::new();
        let mut push = |t: &str, out: &mut Vec<String>| {
            let key = normalize_title(t);
            if !key.is_empty() && !seen.contains(&key) {
                seen.push(key);
                out.push(t.trim().to_string());
            }
        };
        push(&self.clean_title, &mut out);
        for t in &self.alternate_titles {
            push(t, &mut out);
        }
        for t in out.clone() {
            if let Some(v) = numeral_variant(&t) {
                push(&v, &mut out);
            }
        }
        out
    }
}

// ---------------------------------------------------------------------------------------------
// Titles: comparing names
// ---------------------------------------------------------------------------------------------

/// Lowercase words for comparing titles: accents folded, apostrophes dropped (`Grey's` reads as
/// `Greys`), `&` read as `and`, other punctuation a word break.
pub fn normalize_title(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for c in input.nfkd() {
        if unicode_normalization::char::is_combining_mark(c) {
            continue;
        }
        match c {
            '\'' | '’' | '‘' | '`' | 'ʼ' => {}
            '&' => out.push_str(" and "),
            c if c.is_alphanumeric() => out.extend(c.to_lowercase()),
            _ => out.push(' '),
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

const ROMAN: [&str; 21] = [
    "", "i", "ii", "iii", "iv", "v", "vi", "vii", "viii", "ix", "x", "xi", "xii", "xiii", "xiv",
    "xv", "xvi", "xvii", "xviii", "xix", "xx",
];

/// Value of a roman numeral word of two or more letters (`ii` to `xx`). Single letters (`V`, `X`,
/// `I`) are left alone: they are words in titles as often as numbers.
fn roman_value(word: &str) -> Option<usize> {
    if word.len() < 2 {
        return None;
    }
    let lower = word.to_ascii_lowercase();
    ROMAN.iter().position(|r| *r == lower).filter(|n| *n >= 2)
}

/// [`normalize_title`] with sequel numerals read alike: `Rocky II` and `Rocky 2` compare equal.
pub fn comparable_title(input: &str) -> String {
    normalize_title(input)
        .split(' ')
        .enumerate()
        .map(|(i, w)| match roman_value(w) {
            Some(n) if i > 0 => n.to_string(),
            _ => w.to_string(),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The title with its sequel numeral spelled the other way (`Rocky 2` → `Rocky II`,
/// `Part III` → `Part 3`), when it has one after the first word.
fn numeral_variant(title: &str) -> Option<String> {
    let words: Vec<&str> = title.split_whitespace().collect();
    if words.len() < 2 {
        return None;
    }
    let mut changed = false;
    let out: Vec<String> = words
        .iter()
        .enumerate()
        .map(|(i, w)| {
            if i == 0 {
                return (*w).to_string();
            }
            if !w.starts_with('0') {
                if let Ok(n) = w.parse::<usize>() {
                    if (2..=20).contains(&n) {
                        changed = true;
                        return ROMAN[n].to_ascii_uppercase();
                    }
                }
            }
            if let Some(n) = roman_value(w) {
                changed = true;
                return n.to_string();
            }
            (*w).to_string()
        })
        .collect();
    changed.then(|| out.join(" "))
}

// ---------------------------------------------------------------------------------------------
// Patterns
// ---------------------------------------------------------------------------------------------

macro_rules! regex {
    ($name:ident, $re:expr) => {
        fn $name() -> &'static Regex {
            static RE: OnceLock<Regex> = OnceLock::new();
            RE.get_or_init(|| Regex::new($re).expect("valid regex"))
        }
    };
}

regex!(
    tmdb_tag_regex,
    r"(?i)[\[\{]\s*tmdb(?:id)?\s*[-=:\s]\s*(\d+)\s*[\]\}]"
);
regex!(
    imdb_tag_regex,
    r"(?i)[\[\{]\s*imdb(?:id)?\s*[-=:\s]?\s*(tt\d{6,9})\s*[\]\}]"
);
regex!(
    tvdb_tag_regex,
    r"(?i)[\[\{]\s*tvdb(?:id)?\s*[-=:\s]\s*(\d+)\s*[\]\}]"
);
regex!(
    leading_group_regex,
    r"^\s*(?:\[[^\]]*\]|【[^】]*】)[\s._\-]*"
);
regex!(
    site_prefix_regex,
    r"(?i)^\s*(?:www\.)?[a-z0-9][a-z0-9\-]*\.(?:com|org|net|to|se|me|cc|io|info|xyz|ru|tv|co|ws|lol|nu|in)\s*-\s*"
);
regex!(bracket_group_regex, r"[\[\(\{]([^\[\]\(\)\{\}]*)[\]\)\}]");
regex!(crc_regex, r"^[0-9A-Fa-f]{8}$");
regex!(sample_name_regex, r"(?i)^sample(?:[\s._-]*[0-9]+)?$");
regex!(
    group_noise_regex,
    r"(?i)\b(?:2160p|1080p|1080i|720p|576p|480p|4k|uhd|hdr10\+?|hdr|bd|bdrip|brrip|blu-?ray|web-?dl|webrip|web|remux|hdtv|dvdrip|dvd|x26[45]|h\.?26[45]|hevc|avc|av1|aac|ac3|eac3|flac|opus|dts|truehd|atmos|10bit|8bit|hi10p?|dual[\s._-]?audio|multi[\s._-]?subs?|subbed|dubbed)\b|\d{3,4}x\d{3,4}"
);
regex!(
    noise_regex,
    r"(?i)\b(2160p|1080p|1080i|720p|576p|480p|4k|uhd|hdr10\+?|hdr|dv|dolby\.?vision|bluray|blu-ray|bdrip|brrip|web-?dl|webrip|remux|hdtv|dvdrip|x264|x265|h\.?264|h\.?265|hevc|av1|aac|ac3|dts|truehd|atmos|flac|10bit|proper|repack|imax|limited|internal)\b.*$"
);
regex!(
    ambiguous_regex,
    r"(?i)^(img|dsc|vid|mov|video|clip|movie|file|sample|test|recording|mystery|untitled|unknown|capture|screen|download|part|ep|episode|disc|disk|title|track|chapter|bonus|extra|extras|featurette|promo|teaser|trailer|new video|new recording)[\s_\-]*\d*$"
);
regex!(
    disc_structure_regex,
    r"(?i)^(video[\s_]?ts|bdmv|stream|title[\s_]?t?\d+|main[\s_]?feature|feature|main|film|movie|vts[\s_]?\d+[\s_]?\d*)$"
);
regex!(
    personal_title_regex,
    r"(?i)^(?:(?:zoom|teams|skype|google meet|facetime|whatsapp)\s+)?(?:meeting|call|screen recording|recording|webinar|video call|voice memo)(?:\s+.*)?$"
);
regex!(
    season_folder_regex,
    r"(?i)^(?:season|series|staffel|saison|s)\s*0*(\d{1,3})$"
);
regex!(
    sxe_regex,
    r"(?i)(?:^|[\s._\-\(\[])S(\d{1,3})[\s._\-]?E(\d{1,4})"
);
regex!(
    sxe_tail_regex,
    r"(?i)^(?:([\s._]*-[\s._]*)|[\s._]*)(?:S\d{1,3}[\s._\-]?)?E(\d{1,4})|^-(\d{1,3})(?:$|[\s._\-\[\(])"
);
regex!(
    nxe_regex,
    r"(?i)(?:^|[\s._\-\(\[])(\d{1,2})x(\d{2,3})(?:$|[\s._\-\)\]])"
);
regex!(
    nxe_tail_regex,
    r"(?i)^-(?:\d{1,2}x)?(\d{2,3})(?:$|[\s._\-\)\]])"
);
regex!(bracket_episode_regex, r"\[(\d{1,2})\.(\d{1,3})\]");
regex!(
    season_episode_words_regex,
    r"(?i)(?:^|[\s._\-])season[\s._\-]*(\d{1,3})[\s._\-]*(?:episode|ep)[\s._\-]*(\d{1,4})(?:$|[\s._\-])"
);
regex!(
    air_date_regex,
    r"(?:^|[\s._\-\(\[])((?:19|20)\d{2})[\s._\-](0[1-9]|1[0-2])[\s._\-](0[1-9]|[12]\d|3[01])(?:$|[\s._\-\)\]])"
);
regex!(
    season_dash_regex,
    r"(?i)(?:^|[\s._\-])(?:S|Season[\s._]*)(\d{1,2})[\s._]*-[\s._]*(\d{1,4})(?:v\d)?(?:$|[\s._\-\[\(])"
);
regex!(
    episode_word_regex,
    r"(?i)(?:^|[\s._\-])(?:(?:episode|ep|session)[\s._\-]*(\d{1,4})|e(\d{1,4}))(?:v\d)?(?:$|[\s._\-\[\(])"
);
regex!(
    tv_part_regex,
    r"(?i)(?:^|[\s._\-])part[\s._\-]*(\d{1,2}|one|two|three|four|five|six|seven|eight|nine|ten|eleven|twelve)(?:$|[\s._\-])"
);
regex!(
    season_episode_digits_regex,
    r"(?:^|[\s._\-])(\d{1,2})(\d{2})(?:$|[\s._\-])"
);
regex!(leading_number_regex, r"^(\d{1,3})(?:v\d)?(?:$|[\s._\-])");
regex!(
    dash_number_regex,
    r"(?:^|[\s._])-[\s._]*(\d{1,4})(?:v\d)?(?:$|[\s._\-\[\(])"
);
regex!(
    trailing_number_regex,
    r"[\s._\-](\d{1,4})(?:v\d)?[\s._\-]*$"
);
regex!(
    stack_after_year_regex,
    r"(?i)^[\s._\-\)\]]*(?:cd|dvd|disc|disk|pt|part)[\s._\-]*(\d{1,2})(?:$|[\s._\-])"
);
regex!(
    stack_at_end_regex,
    r"(?i)(?:[\s._\-]+(?:cd|dvd|disc|disk|pt)[\s._\-]*(\d{1,2})|[\s._\-]*part(\d{1,2}))\s*$"
);
regex!(
    movie_version_regex,
    r"\b(?:(?:episode|ep|part|pt|disc|disk|cd|dvd)\d*|cut|edition|version|extended|remastered|theatrical|unrated|uncut|dubbed|subbed|dual audio)\b"
);
regex!(
    article_suffix_regex,
    r"(?i)^(.+?),\s*(the|a|an)\s*($|\s+-\s+.*$|:.*$)"
);
regex!(
    bracketed_country_regex,
    r"(?i)^(.*\S)\s*[\(\[](US|USA|UK|GB|AU|CA|NZ|IE)[\)\]]$"
);
regex!(bare_country_regex, r"^(.*\S)\s+(US|UK)$");
regex!(
    anime_extra_label_regex,
    r"(?i)(?:^|[\s._\-\[\(])(NCOP|NCED|NC[\s._\-]?OP|NC[\s._\-]?ED|creditless[\s._\-]?(?:opening|ending|op|ed)?|clean[\s._\-]?(?:opening|ending))[\s._\-]*(\d+)?(?:$|[\s._\-\]\)v])"
);
regex!(
    anime_extra_regex,
    r"(?i)(?:^|[\s._\-\[\(])(?:NCOP|NCED|NC[\s._\-]?(?:OP|ED)|creditless|clean[\s._\-]?(?:opening|ending))\d*(?:$|[\s._\-\]\)])"
);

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

/// Folders whose episodes are a show's specials (season 0) rather than its bonus material.
const SPECIALS_FOLDER_NAMES: &[&str] = &["specials", "season 0", "season 00", "season 000"];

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
    "commentary",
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
    "directors commentary",
    "director s commentary",
    "sneak peek",
    "featurette",
    "blooper",
    "bloopers",
    "outtake",
    "outtakes",
];

const TV_ROOT_FOLDERS: &[&str] = &[
    "tv",
    "tv shows",
    "tvshows",
    "shows",
    "series",
    "tv series",
    "television",
];

const MOVIE_ROOT_FOLDERS: &[&str] = &["movies", "movie", "films", "film"];

/// Folders that group files without naming them: never a show's or a movie's name.
const GENERIC_FOLDERS: &[&str] = &[
    "downloads",
    "download",
    "videos",
    "video",
    "media",
    "complete",
    "completed",
    "incoming",
    "unsorted",
    "new",
    "torrents",
    "anime",
    "cartoons",
    "kids",
    "documentaries",
    "library",
];

/// Folders of personal recordings: nothing in them is a film or a show's episode.
const PERSONAL_FOLDERS: &[&str] = &[
    "home videos",
    "home movies",
    "family videos",
    "camera roll",
    "camera uploads",
    "camera",
    "dcim",
    "screen recordings",
    "recordings",
    "personal",
];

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

/// The directories of a relative path, outermost first (the file name left out).
fn dirs_of(relative_path: Option<&str>) -> Vec<&str> {
    let Some(rel) = relative_path else {
        return Vec::new();
    };
    let mut segments: Vec<&str> = rel.split(['/', '\\']).filter(|s| !s.is_empty()).collect();
    segments.pop();
    segments
}

fn season_of_folder(seg: &str) -> Option<i32> {
    season_folder_regex()
        .captures(&normalize_segment(seg))
        .and_then(|c| c.get(1)?.as_str().parse().ok())
}

fn is_extra_folder(seg: &str) -> bool {
    EXTRA_FOLDER_NAMES.contains(&normalize_segment(seg).as_str())
}

fn is_specials_folder(seg: &str) -> bool {
    SPECIALS_FOLDER_NAMES.contains(&normalize_segment(seg).as_str())
}

/// True when the path has an extras folder. A tagged special (`S00E01`) in a `Specials` or
/// `Season 00` folder is an episode, so those folders don't count for it.
fn path_has_extra_folder(dirs: &[&str], tagged_episode: bool) -> bool {
    dirs.iter()
        .any(|d| is_extra_folder(d) && !(tagged_episode && is_specials_folder(d)))
}

fn path_is_inside_tv_folder(dirs: &[&str]) -> bool {
    dirs.iter().any(|d| {
        TV_ROOT_FOLDERS.contains(&normalize_segment(d).as_str()) || season_of_folder(d).is_some()
    })
}

fn path_is_personal(dirs: &[&str]) -> bool {
    dirs.iter()
        .any(|d| PERSONAL_FOLDERS.contains(&normalize_segment(d).as_str()))
}

fn stem_looks_like_extra(stem: &str) -> bool {
    if anime_extra_regex().is_match(stem) {
        return true;
    }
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

/// What an extra is, what to call it and which folder its movie or show lives in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtraDescription {
    /// The kind of extra: "Trailer", "Featurette", "Behind the scenes", "Deleted scene",
    /// "Interview", "Scene", "Short", "Creditless opening" and so on; "Extra" when nothing says.
    pub label: String,
    /// The extra's title: its own name (`Making of Heat`), or its kind for a `Title-trailer`
    /// name, or `Creditless ending 1` for `NCED 01`.
    pub title: String,
    /// The folder of the movie or show it belongs to (`Movies/Heat (1995)`), relative to the
    /// source; extras and season folders are skipped. Empty for the source root.
    pub title_folder: String,
}

/// Describes a file that [`parse_video_filename`] flagged as an extra.
pub fn describe_extra(filename: &str, relative_path: &str) -> ExtraDescription {
    let stem = filename
        .rsplit_once('.')
        .map(|(s, _)| s)
        .unwrap_or(filename);
    let (work, _) = strip_release_prefix(&strip_id_tags(stem));
    let work = strip_noise_groups(&work);
    let mut dirs = dirs_of(Some(relative_path));
    let folder_label = dirs
        .iter()
        .rev()
        .find(|d| is_extra_folder(d))
        .map(|d| extra_folder_label(&normalize_segment(d)));
    while dirs
        .last()
        .is_some_and(|d| is_extra_folder(d) || season_of_folder(d).is_some())
    {
        dirs.pop();
    }
    let title_folder = dirs.join("/");

    if sample_name_regex().is_match(stem.trim()) && !has_title_year(stem) {
        return ExtraDescription {
            label: "Sample".into(),
            title: "Sample".into(),
            title_folder,
        };
    }

    if let Some(c) = anime_extra_label_regex().captures(&work) {
        let tag: String = c[1]
            .to_ascii_lowercase()
            .chars()
            .filter(char::is_ascii_alphabetic)
            .collect();
        let label = if tag.ends_with("ed") || tag.ends_with("ending") {
            "Creditless ending"
        } else if tag.ends_with("op") || tag.ends_with("opening") {
            "Creditless opening"
        } else {
            "Creditless"
        };
        let number = c
            .get(2)
            .and_then(|n| n.as_str().parse::<i32>().ok())
            .map(|n| format!(" {n}"))
            .unwrap_or_default();
        return ExtraDescription {
            label: label.into(),
            title: format!("{label}{number}"),
            title_folder,
        };
    }
    let lower = work.trim().to_ascii_lowercase();
    for sep in ['-', '_', '.', ' '] {
        if let Some((head, tail)) = lower.rsplit_once(sep) {
            let tail = tail.trim_matches(|c: char| !c.is_ascii_alphanumeric());
            if EXTRA_SUFFIXES.contains(&tail) && !head.trim().is_empty() {
                let label = extra_suffix_label(tail);
                return ExtraDescription {
                    label: label.clone(),
                    title: label,
                    title_folder,
                };
            }
        }
    }
    let norm = normalize_segment(&work);
    let phrase_label = EXTRA_PHRASES
        .iter()
        .find(|p| norm.contains(*p))
        .map(|p| extra_phrase_label(p));
    let title = clean_separators(&work);
    ExtraDescription {
        label: folder_label
            .or(phrase_label)
            .unwrap_or_else(|| "Extra".into()),
        title: if title.is_empty() {
            "Extra".into()
        } else {
            title
        },
        title_folder,
    }
}

fn extra_folder_label(folder: &str) -> String {
    match folder {
        "trailers" | "trailer" | "teasers" | "teaser" | "promos" | "promo" => "Trailer",
        "featurettes" | "featurette" | "making of" | "makingof" => "Featurette",
        "behind the scenes" | "behindthescenes" => "Behind the scenes",
        "deleted scenes" | "deleted scene" | "deleted" => "Deleted scene",
        "interviews" | "interview" => "Interview",
        "scenes" => "Scene",
        "shorts" | "short" => "Short",
        "samples" | "sample" => "Sample",
        "bloopers" | "gag reel" | "outtakes" => "Blooper",
        "commentary" => "Commentary",
        "theme music" => "Theme",
        _ => "Extra",
    }
    .into()
}

fn extra_suffix_label(suffix: &str) -> String {
    match suffix {
        "trailer" | "promo" | "teaser" => "Trailer",
        "behindthescenes" => "Behind the scenes",
        "deleted" | "deletedscene" => "Deleted scene",
        "featurette" | "makingof" => "Featurette",
        "interview" => "Interview",
        "scene" => "Scene",
        "short" => "Short",
        "sample" => "Sample",
        "clip" => "Clip",
        "blooper" | "bloopers" | "gagreel" | "outtake" | "outtakes" => "Blooper",
        "commentary" => "Commentary",
        _ => "Extra",
    }
    .into()
}

fn extra_phrase_label(phrase: &str) -> String {
    match phrase {
        "behind the scenes" => "Behind the scenes",
        "making of" | "featurette" => "Featurette",
        "deleted scene" | "deleted scenes" => "Deleted scene",
        "gag reel" | "blooper" => "Blooper",
        "cast interview" => "Interview",
        "audio commentary" | "directors commentary" | "director s commentary" => "Commentary",
        "sneak peek" => "Trailer",
        _ => "Extra",
    }
    .into()
}

// ---------------------------------------------------------------------------------------------
// Cleaning names
// ---------------------------------------------------------------------------------------------

/// Removes `[tmdbid-…]`, `{imdb-…}` and `[tvdbid-…]` tags.
fn strip_id_tags(s: &str) -> String {
    let s = tmdb_tag_regex().replace_all(s, " ");
    let s = imdb_tag_regex().replace_all(&s, " ");
    tvdb_tag_regex().replace_all(&s, " ").into_owned()
}

/// Removes a leading release group (`[SubsPlease] `) or download site (`www.site.com - `).
/// Returns the rest and whether anything was removed.
fn strip_release_prefix(s: &str) -> (String, bool) {
    let mut rest = s.to_string();
    let mut stripped = false;
    loop {
        if let Some(m) = leading_group_regex().find(&rest) {
            // A leading `[4.13]` is an episode number, not a group.
            if bracket_episode_regex().is_match(m.as_str()) {
                break;
            }
            rest = rest[m.end()..].to_string();
            stripped = true;
            continue;
        }
        if let Some(m) = site_prefix_regex().find(&rest) {
            rest = rest[m.end()..].to_string();
            stripped = true;
            continue;
        }
        break;
    }
    (rest, stripped)
}

/// Removes bracketed release details anywhere: checksums (`[ABCD1234]`), resolutions and
/// sources (`(1080p)`, `[BD 1080p]`, `(1280x720_Blu-ray_FLAC)`). Years and other words stay.
fn strip_noise_groups(s: &str) -> String {
    bracket_group_regex()
        .replace_all(s, |caps: &regex::Captures| {
            let inner = caps.get(1).map(|m| m.as_str().trim()).unwrap_or_default();
            if crc_regex().is_match(inner) || group_noise_regex().is_match(inner) {
                " ".to_string()
            } else {
                caps[0].to_string()
            }
        })
        .into_owned()
}

fn clean_separators(input: &str) -> String {
    let replaced = input.replace(['.', '_'], " ");
    let trimmed = replaced.trim_matches(|c: char| {
        c.is_whitespace() || c == '-' || c == '(' || c == '[' || c == ',' || c == '{'
    });
    let mut out = trimmed.split_whitespace().collect::<Vec<_>>().join(" ");
    // A bracket opened in the name but cut by a year or tag (`Title (US`) is dropped.
    for (open, close) in [('(', ')'), ('[', ']')] {
        if out.matches(open).count() > out.matches(close).count() {
            if let Some(i) = out.rfind(open) {
                out = out[..i]
                    .trim_end_matches(|c: char| c.is_whitespace() || c == '-')
                    .to_string();
            }
        }
    }
    out
}

/// `Matrix Reloaded, The` → `The Matrix Reloaded`;
/// `Lord of the Rings, The - The Fellowship` → `The Lord of the Rings - The Fellowship`.
fn move_trailing_article(title: &str) -> String {
    match article_suffix_regex().captures(title) {
        Some(c) => {
            let article = &c[2];
            let article = format!(
                "{}{}",
                article[..1].to_ascii_uppercase(),
                article[1..].to_ascii_lowercase()
            );
            format!("{article} {}{}", c[1].trim(), &c[3])
                .trim()
                .to_string()
        }
        None => title.to_string(),
    }
}

/// A four-digit year in a name.
#[derive(Debug, Clone, Copy)]
struct YearToken {
    start: usize,
    end: usize,
    value: i32,
    bracketed: bool,
}

/// Years standing alone in the text (not part of `2160p` or a longer number), 1900 to 2035.
fn year_tokens(s: &str) -> Vec<YearToken> {
    let bytes = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i + 4 <= bytes.len() {
        let run = &bytes[i..i + 4];
        let bounded_before = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
        let bounded_after = i + 4 == bytes.len() || !bytes[i + 4].is_ascii_alphanumeric();
        if run.iter().all(u8::is_ascii_digit) && bounded_before && bounded_after {
            let value: i32 = std::str::from_utf8(run)
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(0);
            if (1900..=2035).contains(&value) {
                let bracketed = i > 0
                    && matches!(bytes[i - 1], b'(' | b'[')
                    && matches!(bytes.get(i + 4), Some(b')') | Some(b']'));
                out.push(YearToken {
                    start: i,
                    end: i + 4,
                    value,
                    bracketed,
                });
            }
            i += 4;
            continue;
        }
        i += 1;
    }
    out
}

/// The year that ends a title: the last bracketed year with a title before it, else the last
/// year with a title before it. `2001.A.Space.Odyssey.1968` is "2001 A Space Odyssey" (1968),
/// `Blade.Runner.2049.2017` is "Blade Runner 2049" (2017), and `2012 (2009)` is "2012" (2009).
fn title_year(s: &str) -> Option<YearToken> {
    let years: Vec<YearToken> = year_tokens(s)
        .into_iter()
        .filter(|y| !clean_separators(&s[..y.start]).is_empty())
        .collect();
    years
        .iter()
        .rev()
        .find(|y| y.bracketed)
        .or_else(|| years.last())
        .copied()
}

/// A title and year from a name part: release details dropped, the title cut at its year.
fn title_and_year(raw: &str) -> (String, Option<i32>) {
    // Underscores are word breaks here, so release details after them are found.
    let raw = strip_noise_groups(raw).replace('_', " ");
    let (before, year) = match title_year(&raw) {
        Some(y) => (&raw[..y.start], Some(y.value)),
        None => (raw.as_str(), None),
    };
    let stripped = noise_regex().replace(before, "");
    (move_trailing_article(&clean_separators(&stripped)), year)
}

fn has_title_year(s: &str) -> bool {
    title_year(s).is_some()
}

/// A folder's title and year (`Fargo (2014) [1080p]` → "Fargo", 2014), and whether the year was
/// there.
fn folder_title(seg: &str) -> (String, Option<i32>) {
    let without_tags = strip_id_tags(seg);
    title_and_year(&without_tags)
}

fn is_generic_folder(seg: &str) -> bool {
    let norm = normalize_segment(seg);
    GENERIC_FOLDERS.contains(&norm.as_str())
        || TV_ROOT_FOLDERS.contains(&norm.as_str())
        || MOVIE_ROOT_FOLDERS.contains(&norm.as_str())
        || PERSONAL_FOLDERS.contains(&norm.as_str())
}

/// The show's folder: the nearest folder that is not a season, specials or extras folder, nor a
/// library grouping such as `TV` or `Downloads`. Also says whether the file sits in a season
/// folder directly under it (`Show/Season 2/file`), which makes the folder the show for sure.
fn show_folder(dirs: &[&str]) -> Option<(String, Option<i32>, bool)> {
    let mut in_season_folder = false;
    for (depth, dir) in dirs.iter().rev().enumerate() {
        if season_of_folder(dir).is_some() || is_specials_folder(dir) {
            if depth == 0 {
                in_season_folder = true;
            }
            continue;
        }
        if is_extra_folder(dir) {
            continue;
        }
        if is_generic_folder(dir) {
            return None;
        }
        let (title, year) = folder_title(dir);
        if title.is_empty() || ambiguous_regex().is_match(&title) {
            return None;
        }
        return Some((title, year, in_season_folder));
    }
    None
}

/// The movie's own folder: the file's parent, named `Title (Year)` (or tagged with an id), and not
/// a season, extras or grouping folder.
fn movie_folder(dirs: &[&str]) -> Option<(String, Option<i32>)> {
    let parent = dirs.last()?;
    if season_of_folder(parent).is_some() || is_extra_folder(parent) || is_generic_folder(parent) {
        return None;
    }
    let tagged = tmdb_tag_regex().is_match(parent)
        || imdb_tag_regex().is_match(parent)
        || tvdb_tag_regex().is_match(parent);
    let (title, year) = folder_title(parent);
    if title.is_empty() || ambiguous_regex().is_match(&title) || (year.is_none() && !tagged) {
        return None;
    }
    Some((title, year))
}

/// A file name that says nothing about which film it is: `movie`, `VIDEO_TS`, `title_t00`, `fc`.
fn is_generic_file_title(title: &str) -> bool {
    let alnum = title.chars().filter(|c| c.is_alphanumeric()).count();
    alnum <= 3
        || ambiguous_regex().is_match(title.trim())
        || disc_structure_regex().is_match(title.trim())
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

fn number_word(w: &str) -> Option<i32> {
    const WORDS: [&str; 12] = [
        "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "eleven",
        "twelve",
    ];
    let lower = w.to_ascii_lowercase();
    if let Ok(n) = lower.parse() {
        return Some(n);
    }
    WORDS.iter().position(|x| *x == lower).map(|i| i as i32 + 1)
}

fn valid_date(y: i32, m: u32, d: u32) -> bool {
    let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
    let days = match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return false,
    };
    (1..=days).contains(&d)
}

// ---------------------------------------------------------------------------------------------
// Episode markers
// ---------------------------------------------------------------------------------------------

/// Where a file name says which episode it is.
#[derive(Debug, Clone, Default)]
struct EpisodeMarker {
    /// Where the show's name ends in the name.
    start: usize,
    season: Option<i32>,
    episodes: Vec<i32>,
    absolute: Option<i32>,
    air_date: Option<String>,
    /// `SxxExx` / `NxNN`: a special in a `Specials` folder is an episode, not an extra.
    tagged: bool,
}

/// Where the file sits, for the weaker episode patterns.
struct MarkerContext {
    /// A TV root (`TV/`) or a season folder is in the path.
    tv: bool,
    /// The file is in a movie root or its own `Title (Year)` folder.
    movie: bool,
    /// The name started with a release group (`[SubsPlease]`).
    release_group: bool,
    /// The name has a year after a title (a film, usually).
    has_year: bool,
    /// The season of the folder the file sits in (`Season 02`).
    season_folder: Option<i32>,
}

impl MarkerContext {
    /// Bare numbers (`Show - 05`, `Episode 6`) count as episodes here.
    fn episodic(&self) -> bool {
        self.tv
            || self.season_folder.is_some()
            || (!self.movie && (self.release_group || !self.has_year))
    }
}

/// `S01E01`, `S01E01-E02`, `S02E12E13`, `S05E01-02`.
fn sxe_marker(s: &str) -> Option<EpisodeMarker> {
    let caps = sxe_regex().captures(s)?;
    let whole = caps.get(0)?;
    let season: i32 = caps[1].parse().ok()?;
    let first: i32 = caps[2].parse().ok()?;
    let start = whole.start()
        + whole
            .as_str()
            .find(|c: char| c.eq_ignore_ascii_case(&'s'))
            .unwrap_or(0);
    let mut episodes = vec![first];
    let mut rest = &s[whole.end()..];
    while let Some(t) = sxe_tail_regex().captures(rest) {
        // `-E02` / `E13` (group 2, ranged when joined by a dash) or `-02` (group 3, a range).
        let (number, ranged) = match (t.get(2), t.get(3)) {
            (Some(m), _) => (m, t.get(1).is_some()),
            (None, Some(m)) => (m, true),
            (None, None) => break,
        };
        let Ok(n) = number.as_str().parse::<i32>() else {
            break;
        };
        let last = *episodes.last().unwrap_or(&first);
        if n <= last || n - last > 20 {
            break;
        }
        if ranged {
            episodes.extend(last + 1..=n);
        } else {
            episodes.push(n);
        }
        rest = &rest[number.end()..];
    }
    Some(EpisodeMarker {
        start,
        season: Some(season),
        episodes,
        tagged: true,
        ..Default::default()
    })
}

/// `1x04`, `1x01-1x02`.
fn nxe_marker(s: &str) -> Option<EpisodeMarker> {
    let caps = nxe_regex().captures(s)?;
    let season: i32 = caps[1].parse().ok()?;
    let first: i32 = caps[2].parse().ok()?;
    let start = caps.get(1)?.start();
    let mut episodes = vec![first];
    let mut rest = &s[caps.get(2)?.end()..];
    while let Some(t) = nxe_tail_regex().captures(rest) {
        let Some(n) = t[1].parse::<i32>().ok() else {
            break;
        };
        let last = *episodes.last().unwrap_or(&first);
        if n <= last || n - last > 20 {
            break;
        }
        episodes.extend(last + 1..=n);
        rest = &rest[t.get(1).map(|m| m.end()).unwrap_or(rest.len())..];
    }
    Some(EpisodeMarker {
        start,
        season: Some(season),
        episodes,
        tagged: true,
        ..Default::default()
    })
}

fn find_episode_marker(s: &str, ctx: &MarkerContext) -> Option<EpisodeMarker> {
    if let Some(m) = sxe_marker(s).or_else(|| nxe_marker(s)) {
        return Some(m);
    }
    if let Some(c) = bracket_episode_regex().captures(s) {
        return Some(EpisodeMarker {
            start: c.get(0)?.start(),
            season: c[1].parse().ok(),
            episodes: vec![c[2].parse().ok()?],
            tagged: true,
            ..Default::default()
        });
    }
    if let Some(c) = season_episode_words_regex().captures(s) {
        return Some(EpisodeMarker {
            start: c.get(0)?.start(),
            season: c[1].parse().ok(),
            episodes: vec![c[2].parse().ok()?],
            tagged: true,
            ..Default::default()
        });
    }
    if let Some(c) = air_date_regex().captures(s) {
        let y: i32 = c[1].parse().ok()?;
        let m: u32 = c[2].parse().ok()?;
        let d: u32 = c[3].parse().ok()?;
        if valid_date(y, m, d) {
            return Some(EpisodeMarker {
                start: c.get(1)?.start(),
                air_date: Some(format!("{y:04}-{m:02}-{d:02}")),
                ..Default::default()
            });
        }
    }
    if let Some(c) = season_dash_regex().captures(s) {
        let start = c.get(0)?.start();
        if !clean_separators(&s[..start]).is_empty() {
            return Some(EpisodeMarker {
                start,
                season: c[1].parse().ok(),
                episodes: vec![c[2].parse().ok()?],
                ..Default::default()
            });
        }
    }
    if !ctx.episodic() {
        return None;
    }
    let numbered = |start: usize, n: i32| {
        Some(match ctx.season_folder {
            Some(season) => EpisodeMarker {
                start,
                season: Some(season),
                episodes: vec![n],
                ..Default::default()
            },
            None => EpisodeMarker {
                start,
                absolute: Some(n),
                ..Default::default()
            },
        })
    };
    if let Some(c) = episode_word_regex().captures(s) {
        let n: i32 = c.get(1).or_else(|| c.get(2))?.as_str().parse().ok()?;
        return numbered(c.get(0)?.start(), n);
    }
    if ctx.tv {
        if let Some(c) = tv_part_regex().captures(s) {
            let n = number_word(&c[1])?;
            return Some(EpisodeMarker {
                start: c.get(0)?.start(),
                season: Some(ctx.season_folder.unwrap_or(1)),
                episodes: vec![n],
                ..Default::default()
            });
        }
    }
    if let Some(season) = ctx.season_folder {
        for c in season_episode_digits_regex().captures_iter(s) {
            let (Ok(cs), Ok(ce)) = (c[1].parse::<i32>(), c[2].parse::<i32>()) else {
                continue;
            };
            let digits = c[1].len() + c[2].len();
            let year_like = digits == 4 && (19..=20).contains(&cs);
            if cs == season && ce > 0 && !year_like {
                return Some(EpisodeMarker {
                    start: c.get(0)?.start(),
                    season: Some(season),
                    episodes: vec![ce],
                    ..Default::default()
                });
            }
        }
        if let Some(c) = leading_number_regex().captures(s) {
            let n: i32 = c[1].parse().ok()?;
            if n > 0 {
                return Some(EpisodeMarker {
                    start: 0,
                    season: Some(season),
                    episodes: vec![n],
                    ..Default::default()
                });
            }
        }
    }
    for c in dash_number_regex().captures_iter(s) {
        let m = c.get(1)?;
        let n: i32 = m.as_str().parse().ok()?;
        let year_like = m.as_str().len() == 4 && (1900..=2099).contains(&n);
        let start = c.get(0)?.start();
        if n > 0 && !year_like && !clean_separators(&s[..start]).is_empty() {
            return numbered(start, n);
        }
    }
    if ctx.release_group && !ctx.has_year {
        if let Some(c) = trailing_number_regex().captures(s) {
            let n: i32 = c[1].parse().ok()?;
            let start = c.get(0)?.start();
            if n > 0 && !clean_separators(&s[..start]).is_empty() {
                return numbered(start, n);
            }
        }
    }
    None
}

// ---------------------------------------------------------------------------------------------
// Parsing
// ---------------------------------------------------------------------------------------------

fn find_tag(re: &Regex, stem: &str, relative_path: Option<&str>) -> Option<String> {
    re.captures(stem)
        .or_else(|| relative_path.and_then(|r| re.captures(r)))
        .and_then(|c| c.get(1).map(|m| m.as_str().to_string()))
}

/// Parses a movie or TV filename (optionally with its parent folder path for extra context).
pub fn parse_video_filename(filename: &str, relative_path: Option<&str>) -> ParsedVideoName {
    let stem = filename
        .rsplit_once('.')
        .map(|(s, _)| s)
        .unwrap_or(filename);
    let dirs = dirs_of(relative_path);

    let explicit_tmdb_id = find_tag(tmdb_tag_regex(), stem, relative_path);
    let explicit_imdb_id = find_tag(imdb_tag_regex(), stem, relative_path);
    let explicit_tvdb_id = find_tag(tvdb_tag_regex(), stem, relative_path);

    let (work, release_group) = strip_release_prefix(&strip_id_tags(stem));
    let work = strip_noise_groups(&work);
    let inside_tv_folder = path_is_inside_tv_folder(&dirs);
    let personal = path_is_personal(&dirs);
    let season_folder = dirs.last().and_then(|d| season_of_folder(d));
    let in_movie_folder = movie_folder(&dirs).is_some()
        || dirs
            .iter()
            .any(|d| MOVIE_ROOT_FOLDERS.contains(&normalize_segment(d).as_str()));
    let ctx = MarkerContext {
        tv: inside_tv_folder,
        movie: in_movie_folder,
        release_group,
        has_year: has_title_year(&work),
        season_folder,
    };

    // Bonus material: an extras folder or an extra's name. Anime openings and endings
    // (`NCOP`) are extras before they could read as an episode number.
    let stem_extra = stem_looks_like_extra(&work);
    let marker = if stem_extra {
        None
    } else {
        find_episode_marker(&work, &ctx)
    };
    let tagged = marker.as_ref().is_some_and(|m| m.tagged);
    let looks_like_extra = stem_extra || path_has_extra_folder(&dirs, tagged);

    if let Some(marker) = marker {
        return episode_from_marker(
            &work,
            marker,
            &dirs,
            relative_path,
            looks_like_extra,
            personal,
            ParsedIds {
                tmdb: explicit_tmdb_id,
                imdb: explicit_imdb_id,
                tvdb: explicit_tvdb_id,
            },
        );
    }

    movie_from_name(
        &work,
        &dirs,
        relative_path,
        looks_like_extra,
        inside_tv_folder,
        personal,
        ParsedIds {
            tmdb: explicit_tmdb_id,
            imdb: explicit_imdb_id,
            tvdb: explicit_tvdb_id,
        },
    )
}

struct ParsedIds {
    tmdb: Option<String>,
    imdb: Option<String>,
    tvdb: Option<String>,
}

fn first_path_year(relative_path: Option<&str>) -> Option<i32> {
    relative_path.and_then(|r| year_tokens(r).first().map(|y| y.value))
}

fn episode_from_marker(
    work: &str,
    marker: EpisodeMarker,
    dirs: &[&str],
    relative_path: Option<&str>,
    looks_like_extra: bool,
    personal: bool,
    ids: ParsedIds,
) -> ParsedVideoName {
    let (prefix_title, prefix_year) = title_and_year(&work[..marker.start]);
    let folder = show_folder(dirs);

    let (clean_title, alternate_titles) = match (&folder, prefix_title.is_empty()) {
        (Some((f, _, _)), true) => (f.clone(), Vec::new()),
        (None, _) => (prefix_title.clone(), Vec::new()),
        // `Show/Season 2/file`: the folder is the show; the file's own name is the fallback.
        (Some((f, _, true)), false) => (f.clone(), vec![prefix_title.clone()]),
        (Some((f, _, false)), false) => (prefix_title.clone(), vec![f.clone()]),
    };
    let folder_year = folder.as_ref().and_then(|(_, y, _)| *y);
    // A daily show's date isn't its first-air year.
    let year = prefix_year.or(folder_year).or_else(|| {
        if marker.air_date.is_some() {
            None
        } else {
            first_path_year(relative_path)
        }
    });

    let looks_ambiguous = looks_like_extra
        || personal
        || clean_title.is_empty()
        || ambiguous_regex().is_match(&clean_title)
        || personal_title_regex().is_match(&clean_title);
    let clean_title = if clean_title.is_empty() {
        clean_separators(work)
    } else {
        clean_title
    };
    // `The Office (UK)`: the show is "The Office", from GB. The tagged name stays a last-resort
    // search in case a provider spells it that way.
    let (clean_title, alternate_titles, country) = match split_country_tag(&clean_title) {
        Some((title, code)) => {
            let mut alternates: Vec<String> = alternate_titles
                .into_iter()
                .map(|t| split_country_tag(&t).map_or(t, |(t, _)| t))
                .collect();
            alternates.push(clean_title.clone());
            (title, alternates, Some(code))
        }
        None => (clean_title, alternate_titles, None),
    };
    ParsedVideoName {
        inferred_kind: ItemKind::Episode,
        clean_title,
        alternate_titles,
        year,
        season_number: marker.season.filter(|_| !marker.episodes.is_empty()),
        episode_number: marker.episodes.first().copied(),
        episode_numbers: marker.episodes,
        absolute_episode: marker.absolute,
        air_date: marker.air_date,
        part_number: None,
        edition: None,
        explicit_tmdb_id: ids.tmdb,
        explicit_imdb_id: ids.imdb,
        explicit_tvdb_id: ids.tvdb,
        country,
        looks_like_extra,
        inside_tv_folder: true,
        looks_ambiguous,
    }
}

/// A show name ending in a country tag: `The Office (UK)`, `Shameless [US]`, `The Office US`
/// (bare tags only in capitals, and only `US` and `UK`). Returns the name without it and the
/// ISO 3166-1 code.
fn split_country_tag(title: &str) -> Option<(String, String)> {
    let code = |tag: &str| match tag.to_ascii_uppercase().as_str() {
        "UK" | "GB" => "GB".to_string(),
        "USA" => "US".to_string(),
        other => other.to_string(),
    };
    if let Some(c) = bracketed_country_regex().captures(title) {
        return Some((c[1].trim().to_string(), code(&c[2])));
    }
    let c = bare_country_regex().captures(title)?;
    let rest = c[1].trim();
    // `ALL OF US` is a title in capitals, not a tag.
    if rest.chars().any(|ch| ch.is_lowercase()) {
        return Some((rest.to_string(), code(&c[2])));
    }
    None
}

/// A movie's title, year and stacking part from its own name.
fn movie_name_parts(work: &str) -> (String, Option<i32>, Option<i32>) {
    match title_year(work) {
        Some(y) => {
            let (title, _) = title_and_year(&work[..y.start]);
            let part = stack_after_year_regex()
                .captures(&work[y.end..])
                .and_then(|c| c[1].parse().ok());
            (title, Some(y.value), part)
        }
        None => match stack_at_end_regex().captures(work) {
            Some(c) => {
                let start = c.get(0).map(|m| m.start()).unwrap_or(work.len());
                let part = c
                    .get(1)
                    .or_else(|| c.get(2))
                    .and_then(|m| m.as_str().parse().ok());
                let (title, _) = title_and_year(&work[..start]);
                (title, None, part)
            }
            None => {
                let (title, _) = title_and_year(work);
                (title, None, None)
            }
        },
    }
}

fn prefer_movie_filename_over_folder(folder_title: &str, file_title: &str) -> bool {
    let folder = comparable_title(folder_title);
    let file = comparable_title(file_title);
    let folder_words: Vec<_> = folder.split_whitespace().collect();
    let file_words: Vec<_> = file.split_whitespace().collect();
    if folder_words.len() < 2
        || file_words.len() < folder_words.len() + 2
        || movie_version_regex().is_match(&file)
    {
        return false;
    }
    if file_words.starts_with(&folder_words) {
        return true;
    }

    let Some(acronym) = folder_title.split_whitespace().next() else {
        return false;
    };
    if acronym.len() < 3 || !acronym.bytes().all(|byte| byte.is_ascii_uppercase()) {
        return false;
    }
    let Some(expansion) = file_words.strip_suffix(&folder_words[1..]) else {
        return false;
    };
    let matches_initials = |words: &[&str]| {
        words
            .iter()
            .filter_map(|word| word.chars().next())
            .eq(folder_words[0].chars())
    };
    let matches_series = |words: &[&str]| {
        matches_initials(words) || words.strip_prefix(&["the"]).is_some_and(matches_initials)
    };
    matches_series(expansion) || expansion.strip_suffix(&["the"]).is_some_and(matches_series)
}

fn movie_from_name(
    work: &str,
    dirs: &[&str],
    relative_path: Option<&str>,
    looks_like_extra: bool,
    inside_tv_folder: bool,
    personal: bool,
    ids: ParsedIds,
) -> ParsedVideoName {
    let edition = detect_edition(work);
    let (file_title, file_year, part_number) = movie_name_parts(work);

    let folder = movie_folder(dirs).filter(|_| !looks_like_extra);
    let generic = is_generic_file_title(&file_title);
    let (clean_title, alternate_titles, year) = match folder {
        Some((ftitle, Some(fyear)))
            if file_year == Some(fyear)
                && part_number.is_none()
                && !generic
                && prefer_movie_filename_over_folder(&ftitle, &file_title) =>
        {
            (file_title, vec![ftitle], file_year)
        }
        Some((ftitle, Some(fyear))) if file_year.is_none_or(|y| (y - fyear).abs() <= 1) => {
            let alternates = if generic {
                Vec::new()
            } else {
                vec![file_title]
            };
            (ftitle, alternates, file_year.or(Some(fyear)))
        }
        // An id-tagged folder without a year: the file's own name leads unless it says nothing.
        Some((ftitle, None)) if generic => (ftitle, Vec::new(), file_year),
        Some((ftitle, None)) => (file_title, vec![ftitle], file_year),
        _ => (
            file_title,
            Vec::new(),
            file_year.or_else(|| first_path_year(relative_path)),
        ),
    };

    let normalized_for_ambig = clean_title.replace(['_', '-'], " ");
    let looks_ambiguous = looks_like_extra
        || inside_tv_folder
        || personal
        || clean_title.len() < 2
        || ambiguous_regex().is_match(normalized_for_ambig.trim())
        || disc_structure_regex().is_match(normalized_for_ambig.trim())
        || personal_title_regex().is_match(normalized_for_ambig.trim())
        || normalized_for_ambig
            .to_ascii_lowercase()
            .starts_with("mystery clip");

    ParsedVideoName {
        inferred_kind: ItemKind::Movie,
        clean_title,
        alternate_titles,
        year,
        season_number: None,
        episode_number: None,
        episode_numbers: Vec::new(),
        absolute_episode: None,
        air_date: None,
        part_number,
        edition,
        explicit_tmdb_id: ids.tmdb,
        explicit_imdb_id: ids.imdb,
        explicit_tvdb_id: ids.tvdb,
        country: None,
        looks_like_extra,
        inside_tv_folder,
        looks_ambiguous,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(path: &str) -> ParsedVideoName {
        let name = path.rsplit('/').next().unwrap_or(path);
        parse_video_filename(name, Some(path))
    }

    fn episode(path: &str) -> (String, Option<i32>, Vec<i32>) {
        let v = p(path);
        assert_eq!(v.inferred_kind, ItemKind::Episode, "{path}: {v:?}");
        (v.clean_title, v.season_number, v.episode_numbers)
    }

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
        assert_eq!(tagged.clean_title, "The Matrix");
        assert!(!tagged.looks_ambiguous);

        let commentary = p("Downloads/[Ultra] Interstellar.Directors.Commentary.mkv");
        assert!(commentary.looks_like_extra);
        assert!(p("Anime/Cowboy Bebop/NCOP.mkv").looks_like_extra);
        let nced = p("Anime/Cowboy Bebop/Cowboy Bebop - NCED 01.mkv");
        assert!(nced.looks_like_extra);
        assert_eq!(nced.inferred_kind, ItemKind::Movie);
    }

    #[test]
    fn multi_episode_files_list_every_episode() {
        assert_eq!(
            episode("TV/Friends/Season 01/Friends.S01E01-E02.mkv"),
            ("Friends".into(), Some(1), vec![1, 2])
        );
        assert_eq!(
            episode("TV/Friends/Season 02/Friends - S02E12E13 - The One After the Superbowl.mkv"),
            ("Friends".into(), Some(2), vec![12, 13])
        );
        assert_eq!(
            episode("TV/The Simpsons/Season 05/The.Simpsons.S05E01-02.mkv"),
            ("The Simpsons".into(), Some(5), vec![1, 2])
        );
        assert_eq!(
            episode(
                "TV/Stargate SG-1/Season 1/Stargate SG-1 - 1x01-1x02 - Children of the Gods.mkv"
            ),
            ("Stargate SG-1".into(), Some(1), vec![1, 2])
        );
        assert_eq!(
            episode("TV/Show/Season 1/Show.S01E01-E03.mkv").2,
            vec![1, 2, 3]
        );
        // Release details after an episode are not more episodes.
        assert_eq!(
            episode("TV/Westworld/Season 1/westworld.s01e01-720p.mkv").2,
            vec![1]
        );
        assert_eq!(
            episode("TV/Mr. Robot/Season 1/Mr.Robot.S01E01.eps1.0_hellofriend.mov.mkv").2,
            vec![1]
        );
    }

    #[test]
    fn anime_release_names_give_absolute_numbers() {
        let f = p("Anime/Frieren/[SubsPlease] Sousou no Frieren - 12 (1080p) [ABCD1234].mkv");
        assert_eq!(f.inferred_kind, ItemKind::Episode);
        assert_eq!(f.clean_title, "Sousou no Frieren");
        assert_eq!(f.alternate_titles, vec!["Frieren".to_string()]);
        assert_eq!(f.absolute_episode, Some(12));
        assert_eq!(f.season_number, None);
        assert!(!f.looks_ambiguous);

        let mob = p("Anime/Mob Psycho 100/[HorribleSubs] Mob Psycho 100 - 05 [720p].mkv");
        assert_eq!(mob.clean_title, "Mob Psycho 100");
        assert_eq!(mob.absolute_episode, Some(5));

        let fma = p("Anime/Fullmetal Alchemist Brotherhood/[Coalgirls]_Fullmetal_Alchemist_Brotherhood_19_(1280x720_Blu-ray_FLAC)_[A0B1C2D3].mkv");
        assert_eq!(fma.clean_title, "Fullmetal Alchemist Brotherhood");
        assert_eq!(fma.absolute_episode, Some(19));

        let eva = p("Anime/Neon Genesis Evangelion/Neon Genesis Evangelion - 26 - Take Care of Yourself.mkv");
        assert_eq!(eva.clean_title, "Neon Genesis Evangelion");
        assert_eq!(eva.absolute_episode, Some(26));

        let bebop = p("Anime/Cowboy Bebop/Cowboy.Bebop.Session.06.Sympathy.for.the.Devil.mkv");
        assert_eq!(bebop.clean_title, "Cowboy Bebop");
        assert_eq!(bebop.absolute_episode, Some(6));

        let naruto = p("Anime/Naruto Shippuden/Naruto Shippuden Episode 100.mkv");
        assert_eq!(naruto.clean_title, "Naruto Shippuden");
        assert_eq!(naruto.absolute_episode, Some(100));

        let aot = p("Anime/Attack on Titan/[HorribleSubs] Shingeki no Kyojin - 28 [1080p].mkv");
        assert_eq!(aot.clean_title, "Shingeki no Kyojin");
        assert_eq!(aot.alternate_titles, vec!["Attack on Titan".to_string()]);
        assert_eq!(aot.absolute_episode, Some(28));

        let spy = p("Anime/Spy x Family/[SubsPlease] Spy x Family S2 - 03 (1080p).mkv");
        assert_eq!(
            (
                spy.clean_title.as_str(),
                spy.season_number,
                spy.episode_number
            ),
            ("Spy x Family", Some(2), Some(3))
        );

        let vinland = p("Anime/Vinland Saga/[Judas] Vinland Saga - S02E10.mkv");
        assert_eq!(
            (
                vinland.clean_title.as_str(),
                vinland.season_number,
                vinland.episode_number
            ),
            ("Vinland Saga", Some(2), Some(10))
        );

        // A season folder makes the number relative to that season.
        let rel = p("Anime/Show/Season 2/[Group] Show - 03 [1080p].mkv");
        assert_eq!((rel.season_number, rel.episode_number), (Some(2), Some(3)));
        assert_eq!(rel.absolute_episode, None);
    }

    #[test]
    fn daily_shows_parse_their_air_date() {
        for (path, title, date) in [
            (
                "TV/The Daily Show/The.Daily.Show.2024.03.14.Some.Guest.720p.WEB.h264.mkv",
                "The Daily Show",
                "2024-03-14",
            ),
            (
                "TV/The Daily Show/The Daily Show - 2024-03-18 - Another Guest.mkv",
                "The Daily Show",
                "2024-03-18",
            ),
            (
                "TV/Jeopardy!/Jeopardy.2023.11.02.mkv",
                "Jeopardy",
                "2023-11-02",
            ),
            (
                "TV/The Tonight Show/The Tonight Show Starring Jimmy Fallon 2023-02-01.mkv",
                "The Tonight Show Starring Jimmy Fallon",
                "2023-02-01",
            ),
        ] {
            let v = p(path);
            assert_eq!(v.inferred_kind, ItemKind::Episode, "{path}");
            assert_eq!(v.clean_title, title, "{path}");
            assert_eq!(v.air_date.as_deref(), Some(date), "{path}");
            assert_eq!(v.year, None, "{path}: the date isn't the show's year");
            assert!(!v.looks_ambiguous, "{path}");
        }
        // Not a calendar date.
        assert_eq!(p("TV/Show/Show.2023.02.30.mkv").air_date, None);
        // Recordings stay in Pending.
        assert!(p("Downloads/Zoom Meeting 2021-03-04.mp4").looks_ambiguous);
        assert!(p("Home Videos/Screen Recording 2024-01-05 at 10.22.31.mov").looks_ambiguous);
    }

    #[test]
    fn season_folders_number_bare_episode_names() {
        assert_eq!(
            episode("TV/Breaking Bad/Season 02/05 - Breakage.mkv"),
            ("Breaking Bad".into(), Some(2), vec![5])
        );
        assert_eq!(
            episode("TV/Breaking Bad/Season 02/Episode 6.mkv"),
            ("Breaking Bad".into(), Some(2), vec![6])
        );
        assert_eq!(
            episode("TV/Breaking Bad/Season 02/E07 - Negro Y Azul.mkv"),
            ("Breaking Bad".into(), Some(2), vec![7])
        );
        assert_eq!(
            episode("TV/The Wire/Season 1/The Wire 101 The Target.mkv"),
            ("The Wire".into(), Some(1), vec![1])
        );
        assert_eq!(
            episode("TV/The Wire/Season 1/the.wire.102.mkv"),
            ("The Wire".into(), Some(1), vec![2])
        );
        assert_eq!(
            episode("TV/Chernobyl/Season 1/Chernobyl.E03.mkv"),
            ("Chernobyl".into(), Some(1), vec![3])
        );
        assert_eq!(
            episode("TV/Seinfeld/Season 4/Seinfeld [4.13] The Pick.avi"),
            ("Seinfeld".into(), Some(4), vec![13])
        );
        assert_eq!(
            episode("TV/Seinfeld/Season 4/Seinfeld Season 4 Episode 14.avi"),
            ("Seinfeld".into(), Some(4), vec![14])
        );
        assert_eq!(
            episode("TV/Seinfeld/Season 4/Seinfeld.S4.E15.avi"),
            ("Seinfeld".into(), Some(4), vec![15])
        );
        assert_eq!(
            episode("TV/The Crown/Season 1/The Crown S01 E01 Wolferton Splash.mkv"),
            ("The Crown".into(), Some(1), vec![1])
        );
        // Miniseries parts in a show folder.
        assert_eq!(
            episode("TV/Chernobyl/Chernobyl.Part.2.Please.Remain.Calm.1080p.mkv"),
            ("Chernobyl".into(), Some(1), vec![2])
        );
        assert_eq!(
            episode("TV/Band of Brothers/Band.of.Brothers.Part.One.Currahee.mkv"),
            ("Band of Brothers".into(), Some(1), vec![1])
        );
        // A sample in a season folder is not an episode.
        assert!(p("TV/Breaking Bad/Season 01/sample.mkv").looks_ambiguous);
        assert_eq!(
            p("TV/Breaking Bad/Season 01/sample.mkv").inferred_kind,
            ItemKind::Movie
        );
    }

    #[test]
    fn show_folders_name_the_show() {
        let got = p("TV/Game of Thrones/Season 8/GoT.S08E04.mkv");
        assert_eq!(got.clean_title, "Game of Thrones");
        assert_eq!(got.alternate_titles, vec!["GoT".to_string()]);
        let tng = p("TV/Star Trek The Next Generation/Season 3/Star.Trek.TNG.S03E15.mkv");
        assert_eq!(tng.clean_title, "Star Trek The Next Generation");
        let fargo = p("TV/Fargo (2014) [1080p]/Season 2/s02e01.mkv");
        assert_eq!(
            (fargo.clean_title.as_str(), fargo.year),
            ("Fargo", Some(2014))
        );
        let who = p("TV/Doctor Who (2005)/Season 01/Doctor.Who.2005.S01E01.Rose.mkv");
        assert_eq!(
            (who.clean_title.as_str(), who.year),
            ("Doctor Who", Some(2005))
        );
        let office = p("TV/The Office (UK)/Series 1/The Office (UK) - S01E01.mkv");
        assert_eq!(
            (office.clean_title.as_str(), office.country.as_deref()),
            ("The Office", Some("GB"))
        );
        // A file straight in a download folder keeps its own name.
        let dl = p("Downloads/Some.Show.S01E01.mkv");
        assert_eq!(dl.clean_title, "Some Show");
        assert!(dl.alternate_titles.is_empty());
    }

    #[test]
    fn specials_are_season_zero_episodes() {
        let who =
            p("TV/Doctor Who (2005)/Specials/Doctor Who - S00E01 - The Christmas Invasion.mkv");
        assert_eq!(who.inferred_kind, ItemKind::Episode);
        assert_eq!((who.season_number, who.episode_number), (Some(0), Some(1)));
        assert!(!who.looks_like_extra);
        assert!(!who.looks_ambiguous);
        let sherlock = p("TV/Sherlock/Season 00/Sherlock - S00E01 - Unaired Pilot.mkv");
        assert_eq!(sherlock.season_number, Some(0));
        assert!(!sherlock.looks_like_extra);
        // An untagged clip in Specials is still bonus material.
        assert!(p("TV/Doctor Who (2005)/Specials/Interview.mkv").looks_like_extra);
    }

    #[test]
    fn movies_stack_parts_and_read_ids() {
        let kb = p("Movies/Kill Bill Vol. 1 (2003)/Kill Bill Vol. 1 (2003) - cd2.avi");
        assert_eq!((kb.year, kb.part_number), (Some(2003), Some(2)));
        assert_eq!(kb.clean_title, "Kill Bill Vol 1");
        let la = p("Movies/Lawrence of Arabia (1962)/Lawrence.of.Arabia.1962.Part1.mkv");
        assert_eq!(
            (la.clean_title.as_str(), la.year, la.part_number),
            ("Lawrence of Arabia", Some(1962), Some(1))
        );
        let h8 = p("Movies/The Hateful Eight (2015)/The Hateful Eight (2015) - pt1.mkv");
        assert_eq!(h8.part_number, Some(1));
        // `Part 3` before the year is the title's.
        let gf = p("Movies/The Godfather Part III (1990)/The Godfather Part 3 (1990).mkv");
        assert_eq!(gf.part_number, None);
        assert_eq!(gf.clean_title, "The Godfather Part III");
        assert_eq!(
            gf.alternate_titles,
            vec!["The Godfather Part 3".to_string()]
        );

        let contact = p("Movies/Contact (1997) [imdbid-tt0118884]/Contact.mkv");
        assert_eq!(contact.explicit_imdb_id.as_deref(), Some("tt0118884"));
        assert_eq!(
            (contact.clean_title.as_str(), contact.year),
            ("Contact", Some(1997))
        );
        let primer = p("Movies/Primer [imdb-tt0390384]/Primer.mkv");
        assert_eq!(primer.explicit_imdb_id.as_deref(), Some("tt0390384"));
        assert_eq!(primer.clean_title, "Primer");
        let show = p("TV/Lost {tvdb-73739}/Season 1/Lost.S01E01.mkv");
        assert_eq!(show.explicit_tvdb_id.as_deref(), Some("73739"));
        assert_eq!(show.clean_title, "Lost");
    }

    #[test]
    fn movie_folders_name_generic_files() {
        for (path, title, year) in [
            ("Movies/Casablanca (1942)/title_t00.mkv", "Casablanca", 1942),
            ("Movies/Jaws (1975)/movie.mkv", "Jaws", 1975),
            ("Movies/Fight Club (1999)/fc-1080p.mkv", "Fight Club", 1999),
            ("Movies/The Thing (1982)/VIDEO_TS.mkv", "The Thing", 1982),
            (
                "Movies/Star Wars (1977)/Star Wars Episode IV - A New Hope (1977).mkv",
                "Star Wars",
                1977,
            ),
            ("Movies/Rocky II (1979)/Rocky.2.1979.mkv", "Rocky II", 1979),
        ] {
            let v = p(path);
            assert_eq!(v.inferred_kind, ItemKind::Movie, "{path}");
            assert_eq!(
                (v.clean_title.as_str(), v.year),
                (title, Some(year)),
                "{path}"
            );
            assert!(!v.looks_ambiguous, "{path}");
        }
        // Unsorted or grouping folders don't name anything.
        let heat = p("Movies/Unsorted/Heat.mkv");
        assert_eq!(heat.clean_title, "Heat");
        assert_eq!(heat.year, None);
        assert!(p("Downloads/Movie.mkv").looks_ambiguous);
        assert!(p("Home Videos/Wedding Ceremony 2018.mp4").looks_ambiguous);
    }

    #[test]
    fn movie_folders_require_corroborated_expansions() {
        for (folder, filename) in [
            ("HEAT", "Another Movie 1995"),
            ("東京", "Another Movie 1995"),
            ("Red River", "The River Runs Red 1995"),
            ("ABC Red River", "The Long Road To Red River 1995"),
            ("Red River", "Red River Beyond The Hills"),
            ("Red River", "Red River Beyond The Hills 1996"),
            ("Red River", "Red River Special Edition 1995"),
            ("Red River", "Red River Directors Cut 1995"),
            ("Red River", "Red River Part Two 1995"),
            ("Red River", "Red River Disc1 Main Feature 1995"),
            ("Red River", "Red River Beyond The Hills 1995 - cd1"),
        ] {
            let path = format!("Movies/{folder} (1995)/{filename}.mkv");
            let parsed = p(&path);
            assert_eq!(parsed.clean_title, folder, "{path}");
        }
    }

    #[test]
    fn scene_names_release_groups_and_years() {
        for (path, title, year) in [
            (
                "Downloads/Blade.Runner.2049.2017.2160p.UHD.BluRay.x265.10bit.HDR.DTS-HD.MA.7.1-SWTYBLZ.mkv",
                "Blade Runner 2049",
                2017,
            ),
            ("Movies/1917 (2019)/1917.2019.1080p.mkv", "1917", 2019),
            (
                "Movies/2001 A Space Odyssey (1968)/2001.A.Space.Odyssey.1968.mkv",
                "2001 A Space Odyssey",
                1968,
            ),
            ("Movies/2012 (2009)/2012 (2009).mkv", "2012", 2009),
            ("Downloads/[YTS.AM] Moonlight (2016) [1080p].mp4", "Moonlight", 2016),
            (
                "Downloads/www.Torrenting.com - Nightcrawler.2014.1080p.BluRay.mkv",
                "Nightcrawler",
                2014,
            ),
            ("Anime/Akira (1988)/[Group] Akira (1988) [BD 1080p].mkv", "Akira", 1988),
            (
                "Movies/Matrix Reloaded, The (2003)/Matrix Reloaded, The (2003).mkv",
                "The Matrix Reloaded",
                2003,
            ),
            (
                "Movies/Lord of the Rings, The - The Fellowship of the Ring (2001).mkv",
                "The Lord of the Rings - The Fellowship of the Ring",
                2001,
            ),
            (
                "Downloads/Leon.The.Professional.1994.Extended.1080p.mkv",
                "Leon The Professional",
                1994,
            ),
        ] {
            let v = p(path);
            assert_eq!(v.inferred_kind, ItemKind::Movie, "{path}");
            assert_eq!((v.clean_title.as_str(), v.year), (title, Some(year)), "{path}");
            assert!(!v.looks_ambiguous, "{path}");
        }
        assert_eq!(
            parse_video_filename("The Good, the Bad and the Ugly (1966).mkv", None).clean_title,
            "The Good, the Bad and the Ugly"
        );
        assert_eq!(parse_video_filename("1917.mkv", None).clean_title, "1917");
        assert_eq!(parse_video_filename("1917.mkv", None).year, None);
        // A year-like number in a movie's name doesn't make it an episode.
        let heat = p("Movies/Heat (1995)/Heat (1995) - 2160p.mkv");
        assert_eq!(heat.inferred_kind, ItemKind::Movie);
        assert_eq!(heat.clean_title, "Heat");
    }

    #[test]
    fn movie_filenames_expand_matching_same_year_folders() {
        for (path, title, year, alternate) in [
            (
                "Movies/Terminator 2 (1991)/Terminator.2.Judgment.Day.1991.Extended.Edition.mkv",
                "Terminator 2 Judgment Day",
                1991,
                "Terminator 2",
            ),
            (
                "Movies/LOTR Two Towers (2002)/The.Lord.of.the.Rings.The.Two.Towers.2002.Extended.mkv",
                "The Lord of the Rings The Two Towers",
                2002,
                "LOTR Two Towers",
            ),
            (
                "Movies/RED RIVER (1995)/Red.River.Beyond.the.Hills.1995.mkv",
                "Red River Beyond the Hills",
                1995,
                "RED RIVER",
            ),
            (
                "Movies/ABC Red River (1995)/A.Blue.Cloud.Red.River.1995.mkv",
                "A Blue Cloud Red River",
                1995,
                "ABC Red River",
            ),
        ] {
            let parsed = p(path);
            assert_eq!(parsed.clean_title, title, "{path}");
            assert_eq!(parsed.year, Some(year), "{path}");
            assert_eq!(parsed.alternate_titles, [alternate], "{path}");
        }
    }

    #[test]
    fn country_tags_pick_between_same_named_shows() {
        let uk = p("TV/The Office (UK)/Series 1/The Office (UK) - S01E01.mkv");
        assert_eq!(uk.clean_title, "The Office");
        assert_eq!(uk.country.as_deref(), Some("GB"));
        assert_eq!((uk.season_number, uk.episode_number), (Some(1), Some(1)));
        // The tagged name is still searched, last.
        assert_eq!(uk.title_queries(), vec!["The Office", "The Office (UK)"]);

        let us = p("TV/The Office (US)/Season 3/The.Office.US.S03E07.mkv");
        assert_eq!(us.clean_title, "The Office");
        assert_eq!(us.country.as_deref(), Some("US"));
        let bare = p("TV/The Office (US)/Season 3/Episode 8.mkv");
        assert_eq!(bare.clean_title, "The Office");
        assert_eq!(bare.country.as_deref(), Some("US"));
        assert_eq!(bare.episode_number, Some(8));
        assert_eq!(
            p("Shameless [US] S02E03.mkv").country.as_deref(),
            Some("US")
        );

        // Not tags: a title ending in "Us", a title in capitals, a movie.
        let us_title = p("TV/This Is Us/Season 1/This.Is.Us.S01E01.mkv");
        assert_eq!(us_title.clean_title, "This Is Us");
        assert_eq!(us_title.country, None);
        assert_eq!(p("ALL OF US S01E01.mkv").country, None);
        assert_eq!(p("Movies/Us (2019)/Us (2019).mkv").country, None);
    }

    #[test]
    fn sample_numbers_are_not_release_years() {
        for name in [
            "sample.mkv",
            "SAMPLE-02.mp4",
            "sample3.mkv",
            "Heat (1995).sample.mkv",
        ] {
            assert_eq!(
                describe_extra(name, &format!("Movies/Heat (1995)/{name}")).label,
                "Sample",
                "{name}"
            );
        }
        for name in [
            "Sample (2010).mkv",
            "Sample.1992.mp4",
            "Sample 日本語.mkv",
            "Sample Life.mkv",
        ] {
            assert_ne!(describe_extra(name, name).label, "Sample", "{name}");
        }
        assert_eq!(
            describe_extra("Clip.mkv", "Film/Sample/Clip.mkv").label,
            "Sample"
        );
    }

    #[test]
    fn extras_are_labelled_and_find_their_title_folder() {
        let d = |path: &str| {
            let name = path.rsplit('/').next().unwrap();
            describe_extra(name, path)
        };
        let making = d("Movies/Heat (1995)/Featurettes/Making of Heat.mkv");
        assert_eq!(
            (
                making.label.as_str(),
                making.title.as_str(),
                making.title_folder.as_str()
            ),
            ("Featurette", "Making of Heat", "Movies/Heat (1995)")
        );
        let trailer = d("Movies/Heat (1995)/Heat (1995)-trailer.mkv");
        assert_eq!(
            (
                trailer.label.as_str(),
                trailer.title.as_str(),
                trailer.title_folder.as_str()
            ),
            ("Trailer", "Trailer", "Movies/Heat (1995)")
        );
        assert_eq!(
            d("Movies/Inception (2010)/Inception (2010)-deleted.mkv").title,
            "Deleted scene"
        );
        assert_eq!(
            d("Movies/Heat (1995)/Behind The Scenes/On Set.mkv").label,
            "Behind the scenes"
        );
        let season_extra = d("TV/Breaking Bad/Season 01/Extras/Making of the Pilot.mkv");
        assert_eq!(season_extra.title_folder, "TV/Breaking Bad");
        assert_eq!(season_extra.title, "Making of the Pilot");
        assert_eq!(season_extra.label, "Extra");
        let op = d("Anime/Cowboy Bebop/NCOP.mkv");
        assert_eq!(
            (
                op.label.as_str(),
                op.title.as_str(),
                op.title_folder.as_str()
            ),
            (
                "Creditless opening",
                "Creditless opening",
                "Anime/Cowboy Bebop"
            )
        );
        assert_eq!(
            d("Anime/Cowboy Bebop/Cowboy Bebop - NCED 01.mkv").title,
            "Creditless ending 1"
        );
        assert_eq!(d("Trailers/Some Trailer.mp4").title_folder, "");
    }

    #[test]
    fn titles_compare_without_accents_apostrophes_or_numeral_spelling() {
        assert_eq!(
            normalize_title("Grey's Anatomy"),
            normalize_title("Greys Anatomy")
        );
        assert_eq!(
            normalize_title("Léon: The Professional"),
            "leon the professional"
        );
        assert_eq!(normalize_title("Shōgun"), "shogun");
        assert_eq!(normalize_title("Law & Order"), "law and order");
        assert_eq!(comparable_title("Rocky II"), comparable_title("Rocky 2"));
        assert_eq!(
            comparable_title("The Godfather Part III"),
            comparable_title("The Godfather Part 3")
        );
        assert_ne!(
            comparable_title("Malcolm X"),
            comparable_title("Malcolm 10")
        );
        assert_eq!(
            p("Movies/Unsorted/Rocky.2.1979.mkv").title_queries(),
            vec!["Rocky 2".to_string(), "Rocky II".to_string()]
        );
        let sw = p("Movies/Star Wars (1977)/Star Wars Episode IV - A New Hope (1977).mkv");
        assert_eq!(
            sw.title_queries(),
            vec![
                "Star Wars".to_string(),
                "Star Wars Episode IV - A New Hope".to_string(),
                "Star Wars Episode 4 - A New Hope".to_string()
            ]
        );
    }
}
