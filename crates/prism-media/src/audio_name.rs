//! Artist, title, album and track number from an audio file's name and folders, for files
//! whose tags are missing. Tags always win; this only fills the gaps.

use std::path::Path;
use std::sync::OnceLock;

use regex::Regex;
use unicode_normalization::UnicodeNormalization;

/// What an audio file's path says about it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParsedAudioName {
    /// Main artist from `Artist - Title`, or from an `Artist/Album/` folder layout.
    pub artist: Option<String>,
    /// Clean title, with any featured artists as a trailing `(feat. …)`.
    pub title: String,
    /// Featured artists (`ft.`, `feat.`, `featuring`).
    pub featured: Vec<String>,
    /// Leading track number (`01 - `, `01. `, or `01 ` inside an album folder).
    pub track_number: Option<i32>,
    /// Album folder, only from an `Artist/Album/` layout.
    pub album: Option<String>,
    /// Artist folder of an `Artist/Album/` layout.
    pub album_artist: Option<String>,
}

/// Audio extensions stripped from the end of a name, repeatedly (`x.mp3.mp3`).
const AUDIO_EXTS: &[&str] = &[
    "mp3", "m4a", "m4b", "aac", "flac", "ogg", "oga", "opus", "wav", "aiff", "aif", "wma", "alac",
    "ape", "wv",
];

/// Folder names that say nothing about the artist or album.
const GENERIC_FOLDERS: &[&str] = &[
    "music",
    "audio",
    "mp3",
    "mp3s",
    "songs",
    "tracks",
    "downloads",
    "download",
    "itunes",
    "itunes media",
    "media",
    "library",
    "compilations",
    "unknown artist",
    "unknown album",
    "singles",
    "various artists",
    "new folder",
    "unsorted",
    "recordings",
    "recording",
    "voice memos",
    "voice memo",
    "voice",
];

fn re(cell: &'static OnceLock<Regex>, pattern: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pattern).expect("valid regex"))
}

/// `_1504125383286` style download timestamps (10–13 digits) at the end.
fn timestamp_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    re(&RE, r"\s*_\d{10,13}$")
}

/// ` (1)` / `(2)` copy markers at the end.
fn copy_marker_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    re(&RE, r"\s*\(\d{1,2}\)$")
}

/// `_HQ_` → `(HQ)`: some tools turn brackets into underscores.
fn underscore_group_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    re(&RE, r"(^|\s)_([^_]+?)_(\s|$)")
}

/// A leading `[Genre]` tag, optionally followed by a dash.
fn leading_tag_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    re(&RE, r"^\[[^\]]{1,24}\]\s*(?:[-–—]\s+)?")
}

/// A leading `GENRE ►` / `GENRE »` / `GENRE |` label.
fn leading_label_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    re(&RE, r"^[\p{Lu}0-9 ]{2,20}\s*[►»▶|]\s*")
}

/// A leading track number: `01 - `, `01. `, `1) `.
fn track_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    re(&RE, r"^(\d{1,3})\s*(?:[.)]|\s-)\s*")
}

/// A bare leading track number (`01 Title`), trusted only inside an album folder.
fn bare_track_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    re(&RE, r"^(\d{1,3})\s+")
}

/// A disc/part prefix before a track number (`1-01`, `CD1/01`, or `Disc 2/02`).
fn compound_track_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    re(&RE, r"^(\d{1,3})\s*[-_.]\s*(\d{1,3})\s+")
}

fn generic_audio_title_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    re(
        &RE,
        r"(?i)^(?:(?:new\s+)?recording|track|voice(?:\s+memo)?|memo)\s*[-_ ]?\d+$|^audio[_ -]\d{4}[-_]\d{2}[-_]\d{2}(?:[_ -]\d{2}[-:]\d{2}[-:]\d{2})?$|^[0-9a-f]{8,32}$",
    )
}

fn release_year_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    re(&RE, r"\s*[\(\[](?:18|19|20)\d{2}[\)\]]\s*$")
}

/// `Fetty Wap -679- feat.` → `Fetty Wap - 679 feat.`.
fn dashed_word_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    re(&RE, r"\s-(\S[^-\s]*)-\s")
}

/// A bracketed group: `(…)` or `[…]`.
fn bracket_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    re(&RE, r"\s*[\(\[]([^\(\)\[\]]*)[\)\]]")
}

/// Bracket contents that are upload noise, not part of the title.
fn noise_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    re(
        &RE,
        r"(?i)\b(official|audio|video|lyrics?|hq|hd|4k|premiere|free|download|out now|visuali[sz]er|no copyright|copyright|release|monstercat|ncs)\b",
    )
}

/// Trailing upload labels that are separated from the title with a dash.
fn trailing_noise_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    re(
        &RE,
        r"(?i)\s*[-–—]\s*(?:official(?:\s+(?:audio|video))?|audio|video|lyrics?|hq|hd|4k|remaster(?:ed)?|download)\s*$",
    )
}

/// Bracket contents that name a version of the track, kept even when they also look like noise.
fn version_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    re(
        &RE,
        r"(?i)\b(remix|mix|edit|version|bootleg|flip|vip|cover|live|acoustic|instrumental|remaster(ed)?|rework)\b",
    )
}

/// A featured-artist clause, bracketed or bare up to the next bracket.
fn feat_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    re(
        &RE,
        r"(?i)\s*(?:[\(\[]\s*(?:ft\.?|feat\.?|featuring)\s+([^\)\]]+?)\s*[\)\]]|\b(?:ft\.|feat\.|ft|feat|featuring)\s+([^\(\[]+?)\s*(?:$|[\(\[]))",
    )
}

fn collapse_spaces(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Returns true for names commonly generated by voice memos, recording apps, or download tools.
pub fn is_generic_audio_title(value: &str) -> bool {
    let normalized = collapse_spaces(&value.replace('_', " "));
    let lower = normalized.trim().to_ascii_lowercase();
    lower.is_empty()
        || matches!(
            lower.as_str(),
            "unknown" | "untitled" | "unknown title" | "n/a" | "na" | "none"
        )
        || generic_audio_title_re().is_match(value.trim())
}

/// Returns true for a tag that is not useful as an audio identity.
pub fn is_placeholder_audio_tag(value: &str) -> bool {
    let normalized = collapse_spaces(&value.replace('_', " "))
        .trim()
        .to_ascii_lowercase();
    matches!(
        normalized.as_str(),
        "" | "unknown"
            | "unknown artist"
            | "unknown album"
            | "untitled"
            | "untitled album"
            | "n/a"
            | "na"
            | "none"
    ) || is_generic_audio_title(value)
}

fn trim_separators(s: &str) -> String {
    s.trim_matches(|c: char| c.is_whitespace() || matches!(c, '-' | '–' | '—' | '•' | '_' | '|'))
        .to_string()
}

/// The file name without its (possibly repeated) audio extension.
fn strip_audio_extensions(name: &str) -> &str {
    let mut stem = name;
    loop {
        let Some((head, ext)) = stem.rsplit_once('.') else {
            return stem;
        };
        if head.is_empty() || !AUDIO_EXTS.contains(&ext.to_ascii_lowercase().as_str()) {
            return stem;
        }
        stem = head;
    }
}

/// Undoes common filename damage: download suffixes, underscore brackets, mis-decoded dashes.
fn normalize(stem: &str) -> String {
    // macOS stores names decomposed (NFD); compose them so `â` is one character.
    let mut s: String = stem.nfc().collect();
    // Timestamps and copy markers can stack: `(1)_1504125376298`.
    loop {
        let before = s.clone();
        s = timestamp_re().replace(&s, "").into_owned();
        s = copy_marker_re().replace(&s, "").into_owned();
        s = s.trim_end().to_string();
        if s == before {
            break;
        }
    }
    // En/em dashes that went through a Latin-1 round trip.
    for bad in ["â€“", "â€”", "â--", "â€\u{93}", "â€\u{94}"] {
        s = s.replace(bad, " - ");
    }
    // A Latin-1 round trip leaves `Ã` plus a lost byte (`MÃ-` was `MØ`): keep the letter only.
    s = s.replace("Ã-", "Ã");
    s = s.replace(['–', '—'], "-");
    // ` _ ` separated a `|` or `&` the file system rejected; mark it before groups are found.
    const SEP: char = '\u{1}';
    s = s.replace(" _ ", &format!(" {SEP} "));
    // `_HQ_` → `(HQ)`, repeated for adjacent groups.
    loop {
        let next = underscore_group_re()
            .replace_all(&s, "$1($2)$3")
            .into_owned();
        if next == s {
            break;
        }
        s = next;
    }
    // Inside brackets the separator was an `&` (`Snavs & Toby Green Remix`), outside a `|`.
    let mut out = String::with_capacity(s.len());
    let mut depth = 0i32;
    for c in s.chars() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth -= 1,
            _ => {}
        }
        if c == SEP {
            out.push(if depth > 0 { '&' } else { '|' });
        } else {
            out.push(c);
        }
    }
    // Any remaining underscore is a space.
    s = out.replace('_', " ");
    s = dashed_word_re().replace(&s, " - $1 ").into_owned();
    collapse_spaces(&s)
}

/// Drops bracketed upload noise (`[Premiere]`, `(Official Video)`, `(HQ)`), keeping versions.
fn strip_noise(s: &str) -> String {
    let out = bracket_re().replace_all(s, |caps: &regex::Captures| {
        let inner = &caps[1];
        if noise_re().is_match(inner) && !version_re().is_match(inner) {
            String::new()
        } else {
            caps[0].to_string()
        }
    });
    collapse_spaces(&trailing_noise_re().replace(&out, ""))
}

/// Pulls featured artists out of `s`, returning the rest and the names.
fn take_featured(s: &str) -> (String, Vec<String>) {
    let mut names = Vec::new();
    let rest = feat_re().replace_all(s, |caps: &regex::Captures| {
        let raw = caps
            .get(1)
            .or_else(|| caps.get(2))
            .map_or("", |m| m.as_str());
        names.extend(
            raw.split([',', '&'])
                .map(trim_separators)
                .filter(|n| !n.is_empty()),
        );
        // A bare clause stopped at a bracket: keep the bracket that ended it.
        let whole = caps.get(0).map_or("", |m| m.as_str());
        match whole.chars().last() {
            Some(c @ ('(' | '[')) if caps.get(2).is_some() => format!(" {c}"),
            _ => String::new(),
        }
    });
    (collapse_spaces(&rest), names)
}

fn is_generic_folder(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    if lower.is_empty() || GENERIC_FOLDERS.contains(&lower.as_str()) {
        return true;
    }
    let compact = lower.replace([' ', '_', '-'], "");
    ["cd", "disc", "disk", "part"].iter().any(|prefix| {
        compact
            .strip_prefix(prefix)
            .is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
    })
}

fn clean_album_folder(name: &str) -> String {
    release_year_re()
        .replace(name.trim(), "")
        .trim()
        .to_string()
}

fn split_combined_album_folder(name: &str) -> Option<(String, String)> {
    let normalized = normalize(name);
    let (artist, album) = normalized.split_once(" - ")?;
    let artist = trim_separators(artist);
    let album = clean_album_folder(&trim_separators(album));
    if artist.is_empty()
        || album.is_empty()
        || is_generic_folder(&artist)
        || is_generic_folder(&album)
    {
        None
    } else {
        Some((artist, album))
    }
}

/// Parses an audio file's relative path (`Artist/Album/01 Title.mp3` or just a file name).
pub fn parse_audio_filename(relative_path: &str) -> ParsedAudioName {
    let path = Path::new(relative_path);
    let file_name = path
        .file_name()
        .and_then(|f| f.to_str())
        .unwrap_or(relative_path);
    let folders: Vec<&str> = path
        .parent()
        .map(|p| {
            p.components()
                .filter_map(|c| c.as_os_str().to_str())
                .filter(|c| !is_generic_folder(c))
                .collect()
        })
        .unwrap_or_default();
    let (folder_artist, folder_album) = match folders.as_slice() {
        [.., artist, album] => (Some(artist.to_string()), Some(clean_album_folder(album))),
        [folder] => split_combined_album_folder(folder)
            .map(|(artist, album)| (Some(artist), Some(album)))
            .unwrap_or((None, None)),
        _ => (None, None),
    };

    let mut parsed = parse_name(strip_audio_extensions(file_name), folder_album.is_some());
    if parsed.artist.is_none() {
        parsed.artist = folder_artist.clone();
    }
    parsed.album = folder_album;
    parsed.album_artist = folder_artist;
    parsed
}

/// Parses a title tag that may hold `Artist - Title` (no path, no extension handling).
pub fn parse_audio_title(title: &str) -> ParsedAudioName {
    parse_name(title, false)
}

/// Parses one name: artist, title, featured artists and a leading track number. A bare leading
/// number (`01 Title`) counts as a track number only when `in_album_folder`.
fn parse_name(name: &str, in_album_folder: bool) -> ParsedAudioName {
    let mut s = normalize(name);
    s = trim_separators(&s);
    s = leading_tag_re().replace(&s, "").into_owned();
    s = leading_label_re().replace(&s, "").into_owned();
    s = trim_separators(&s);

    let mut track_number = None;
    if in_album_folder {
        if let Some(caps) = compound_track_re().captures(&s) {
            track_number = caps[2].parse().ok();
            s = s[caps.get(0).map_or(0, |m| m.end())..].to_string();
        }
    }
    if track_number.is_none() {
        if let Some(caps) = track_re().captures(&s) {
            track_number = caps[1].parse().ok();
            s = s[caps.get(0).map_or(0, |m| m.end())..].to_string();
        } else if in_album_folder {
            if let Some(caps) = bare_track_re().captures(&s) {
                track_number = caps[1].parse().ok();
                s = s[caps.get(0).map_or(0, |m| m.end())..].to_string();
            }
        }
    }

    s = strip_noise(&s);
    let (artist_part, title_part) = match s.split_once(" - ") {
        Some((a, t)) if !trim_separators(a).is_empty() && !trim_separators(t).is_empty() => {
            (Some(a.to_string()), t.to_string())
        }
        _ => (None, s.clone()),
    };

    let mut featured = Vec::new();
    let artist = artist_part.map(|a| {
        let (rest, names) = take_featured(&a);
        featured.extend(names);
        trim_separators(&rest)
    });
    let (title_rest, names) = take_featured(&title_part);
    featured.extend(names);
    let mut title = trim_separators(&title_rest);
    if title.is_empty() {
        title = if name.trim().is_empty() {
            name.to_string()
        } else {
            name.trim().to_string()
        };
    }
    if !featured.is_empty() {
        title = format!("{title} (feat. {})", featured.join(", "));
    }

    ParsedAudioName {
        artist: artist.filter(|a| !a.is_empty()),
        title,
        featured,
        track_number,
        album: None,
        album_artist: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(name: &str) -> (Option<String>, String) {
        let r = parse_audio_filename(name);
        (r.artist, r.title)
    }

    fn at(artist: &str, title: &str) -> (Option<String>, String) {
        (Some(artist.to_string()), title.to_string())
    }

    #[test]
    fn artist_dash_title_with_download_damage() {
        assert_eq!(
            p("- EDRO - Subliminal [Premiere]_1504125383286.mp3.mp3"),
            at("EDRO", "Subliminal")
        );
        assert_eq!(
            p("- RIOT - Enigma (1)_1504125376298.mp3.mp3"),
            at("RIOT", "Enigma")
        );
        assert_eq!(p("- MEDASIN - Territory.mp3"), at("MEDASIN", "Territory"));
        assert_eq!(
            p("- YehMe2 & Ricky Remedy - H.I.T.P.mp3"),
            at("YehMe2 & Ricky Remedy", "H.I.T.P")
        );
        assert_eq!(
            p("- Haterade x Contrvbvnd - CLICK.mp3.mp3"),
            at("Haterade x Contrvbvnd", "CLICK")
        );
    }

    #[test]
    fn featured_artists_move_to_the_title() {
        let r = parse_audio_filename("- Slips & Slurs - Heartless (ft. Bright Lights).mp3.mp3");
        assert_eq!(r.artist.as_deref(), Some("Slips & Slurs"));
        assert_eq!(r.title, "Heartless (feat. Bright Lights)");
        assert_eq!(r.featured, vec!["Bright Lights".to_string()]);

        assert_eq!(
            p("- CRAVIN - MOSHPIT ft. Repack.mp3.mp3"),
            at("CRAVIN", "MOSHPIT (feat. Repack)")
        );
        assert_eq!(
            p("- Dustin Que ft. Buffalo Stille - I'm Just Rocking_1553650455618.mp3.mp3"),
            at("Dustin Que", "I'm Just Rocking (feat. Buffalo Stille)")
        );
        assert_eq!(
            p("- TheFatRat - Fly Away feat. Anjulie (1)_1510094552984.mp3.mp3"),
            at("TheFatRat", "Fly Away (feat. Anjulie)")
        );
        assert_eq!(
            p("- Lemay - Countless (feat. Krime Fyter)_1504125386378.mp3.mp3"),
            at("Lemay", "Countless (feat. Krime Fyter)")
        );
        assert_eq!(
            p("- Major Lazer & DJ Snake - Lean On (ft. Someone) (T-Mass Remix).mp3.mp3"),
            at(
                "Major Lazer & DJ Snake",
                "Lean On (T-Mass Remix) (feat. Someone)"
            )
        );
    }

    #[test]
    fn versions_stay_and_noise_goes() {
        assert_eq!(
            p("- KSHMR - Dhoom (WRECKVGE Remix)_1511384012236.mp3.mp3"),
            at("KSHMR", "Dhoom (WRECKVGE Remix)")
        );
        assert_eq!(
            p("- Silento - Watch Me (Whip - Nae Nae) (Sikdope Remix).mp3.mp3"),
            at("Silento", "Watch Me (Whip - Nae Nae) (Sikdope Remix)")
        );
        assert_eq!(
            p("Artist - Song (Official Music Video).mp3"),
            at("Artist", "Song")
        );
        assert_eq!(
            p("Artist - Song [Official Remix].mp3"),
            at("Artist", "Song [Official Remix]")
        );
    }

    #[test]
    fn leading_genre_tags_and_labels_are_dropped() {
        assert_eq!(
            p("- [HYBRID] Meroshi - Birdz_1504125380746.mp3.mp3"),
            at("Meroshi", "Birdz")
        );
        assert_eq!(
            p("- TRAP ► Julius Dreisig - In My Head (No Copyright).mp3"),
            at("Julius Dreisig", "In My Head")
        );
        assert_eq!(
            p("- [Trap] - Pegboard Nerds - Here It Comes _Snavs _ Toby Green Remix_ [Monstercat FREE EP Release] (1)_1543555291097.mp3.mp3"),
            at("Pegboard Nerds", "Here It Comes (Snavs & Toby Green Remix)")
        );
    }

    #[test]
    fn underscores_and_mangled_dashes() {
        assert_eq!(
            p("- PUNYASO - Konohas Kid _Naruto Tribute__1536774190109.mp3.mp3"),
            at("PUNYASO", "Konohas Kid (Naruto Tribute)")
        );
        assert_eq!(
            p("- Rude Boy & Jacksonâ--Lights (A.R.M.O.S. Remix)_1504125376298.mp3.mp3"),
            at("Rude Boy & Jackson", "Lights (A.R.M.O.S. Remix)")
        );
        assert_eq!(
            p("- Fetty Wap -679- feat. Remy Boyz (DJ Spider Remix).mp3.mp3"),
            at("Fetty Wap", "679 (DJ Spider Remix) (feat. Remy Boyz)")
        );
        let r = parse_audio_filename("- Here Comes The Boom-Nelly _HQ__1550846630152.mp3.mp3");
        assert_eq!(r.artist, None);
        assert_eq!(r.title, "Here Comes The Boom-Nelly");
        assert_eq!(
            p("- TRAP MUSIC MIX _1514040485627.mp3.mp3"),
            (None, "TRAP MUSIC MIX".into())
        );
    }

    #[test]
    fn decomposed_names_from_macos() {
        // `a` + combining circumflex, as the file system hands it over.
        assert_eq!(
            p("- Rude Boy & Jacksona\u{302}--Lights (A.R.M.O.S. Remix)_1504125376298.mp3.mp3"),
            at("Rude Boy & Jackson", "Lights (A.R.M.O.S. Remix)")
        );
    }

    #[test]
    fn titles_without_an_artist() {
        assert_eq!(
            p("- Darth Vader's Theme Song Trap Remix (The Imperial March).mp3.mp3"),
            (
                None,
                "Darth Vader's Theme Song Trap Remix (The Imperial March)".into()
            )
        );
        assert_eq!(p("Untitled.mp3"), (None, "Untitled".into()));
        assert_eq!(p("____.mp3"), (None, "____".into()));
    }

    #[test]
    fn track_numbers_and_album_folders() {
        let r = parse_audio_filename("Daft Punk/Discovery/03 Digital Love.flac");
        assert_eq!(r.artist.as_deref(), Some("Daft Punk"));
        assert_eq!(r.album.as_deref(), Some("Discovery"));
        assert_eq!(r.album_artist.as_deref(), Some("Daft Punk"));
        assert_eq!(r.track_number, Some(3));
        assert_eq!(r.title, "Digital Love");

        let r = parse_audio_filename("Music/Daft Punk/Discovery/01 - One More Time.mp3");
        assert_eq!(
            (r.artist.as_deref(), r.track_number),
            (Some("Daft Punk"), Some(1))
        );
        assert_eq!(r.title, "One More Time");

        // A number that is part of the name stays without an album folder.
        assert_eq!(p("50 Cent - In da Club.mp3"), at("50 Cent", "In da Club"));
        let r = parse_audio_filename("1. Intro.mp3");
        assert_eq!((r.track_number, r.title.as_str()), (Some(1), "Intro"));

        // One folder is an album guess for the caller, not an artist.
        let r = parse_audio_filename("PHANTOMAPIMUSIC/- Lookas - Genesis.mp3.mp3");
        assert_eq!((r.artist.as_deref(), r.album), (Some("Lookas"), None));
        // The filename's artist beats the folder's.
        let r = parse_audio_filename("Various/Mix Tape/02 - Lookas - Genesis.mp3");
        assert_eq!(r.artist.as_deref(), Some("Lookas"));

        let r = parse_audio_filename("Music/The Beatles/Abbey Road/1-01 Come Together.mp3");
        assert_eq!(
            (r.track_number, r.title.as_str()),
            (Some(1), "Come Together")
        );

        let r = parse_audio_filename("Music/Pink Floyd/The Wall/CD1/01 In the Flesh.mp3");
        assert_eq!(
            (r.artist.as_deref(), r.album.as_deref()),
            (Some("Pink Floyd"), Some("The Wall"))
        );

        let r =
            parse_audio_filename("Music/Fleetwood Mac - Rumours (1977)/01 - Second Hand News.mp3");
        assert_eq!(
            (r.artist.as_deref(), r.album.as_deref(), r.title.as_str()),
            (Some("Fleetwood Mac"), Some("Rumours"), "Second Hand News")
        );
    }

    #[test]
    fn generic_audio_titles_are_detected() {
        assert!(is_generic_audio_title("Track 05"));
        assert!(is_generic_audio_title("New Recording 3"));
        assert!(is_generic_audio_title("Voice 001"));
        assert!(is_generic_audio_title("audio_2023-05-01_12-30-45"));
        assert!(is_generic_audio_title("a1b2c3d4e5"));
        assert!(!is_generic_audio_title("Inertia Creeps"));
        assert!(!is_placeholder_audio_tag("Various Artists"));
    }

    #[test]
    fn trailing_upload_labels_are_removed_without_dropping_versions() {
        let r = parse_audio_filename("Led Zeppelin - Stairway to Heaven - Remaster.mp3");
        assert_eq!(r.title, "Stairway to Heaven");
        let r = parse_audio_filename("Porter Robinson - Shelter (Official Video).mp3");
        assert_eq!(r.title, "Shelter");
        let r = parse_audio_filename("Gorillaz - Feel Good Inc. (Remix).mp3");
        assert_eq!(r.title, "Feel Good Inc. (Remix)");
    }

    #[test]
    fn title_tags_holding_artist_and_title() {
        let r = parse_audio_title("Smookie Illson - Iron Triangle");
        assert_eq!(
            (r.artist.as_deref(), r.title.as_str()),
            (Some("Smookie Illson"), "Iron Triangle")
        );
        let r = parse_audio_title("AC/DC - Back in Black");
        assert_eq!(
            (r.artist.as_deref(), r.title.as_str()),
            (Some("AC/DC"), "Back in Black")
        );
        let r = parse_audio_title("Clair de Lune");
        assert_eq!((r.artist, r.title.as_str()), (None, "Clair de Lune"));
    }

    #[test]
    fn non_audio_dots_stay() {
        assert_eq!(strip_audio_extensions("H.I.T.P.mp3"), "H.I.T.P");
        assert_eq!(strip_audio_extensions("a.mp3.MP3"), "a");
        assert_eq!(strip_audio_extensions("Mr. Brightside"), "Mr. Brightside");
    }
}
