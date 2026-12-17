//! Title, author, narrator, series and ASIN from an audiobook's path, for books whose tags and
//! sidecars don't say. Tags and sidecars always win; this only fills the gaps.
//!
//! The layouts read are the ones Audiobookshelf documents:
//! - `Author/Title/…` and `Author/Series/Title/…`
//! - `Author - Title`, `Title by Author`
//! - `Series 1 - Title`, `Book 1 - Title` (its series is the folder above), `2001 - Title` (year)
//! - `[B06XYBR9H4]` (an Audible ASIN), `(Narrated by …)` and `{Narrator}`

use std::path::Path;
use std::sync::OnceLock;

use regex::Regex;

use crate::parser::normalize_title;

/// What an audiobook's path says about it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ParsedAudiobookName {
    pub title: String,
    pub author: Option<String>,
    pub narrator: Option<String>,
    pub series: Option<String>,
    pub series_index: Option<f32>,
    pub year: Option<i32>,
    /// An Audible ASIN (`B0…`) found in brackets.
    pub asin: Option<String>,
    /// True when author and title came from an `X - Y` name where both sides could be a
    /// person's name (`Atomic Habits - James Clear`), so the order is a guess a catalog can
    /// settle.
    pub order_guessed: bool,
}

const AUDIO_EXTS: &[&str] = &[
    "mp3", "m4a", "m4b", "aac", "flac", "ogg", "oga", "opus", "wav", "aiff", "wma",
];

/// Folders that say nothing about the book.
const GENERIC_FOLDERS: &[&str] = &[
    "audiobooks",
    "audiobook",
    "audio books",
    "audio book",
    "books",
    "unabridged",
    "abridged",
    "downloads",
    "download",
    "media",
    "audio",
    "library",
    "listen",
    "new folder",
    "mp3",
    "m4b",
];

/// Words that don't appear in a person's name.
const STOPWORDS: &[&str] = &[
    "the", "of", "and", "a", "an", "in", "on", "to", "for", "with", "from", "at", "my", "your",
    "is", "how", "why", "what", "part", "book", "volume", "vol", "chapter",
];

fn re(cell: &'static OnceLock<Regex>, pattern: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pattern).expect("valid regex"))
}

fn asin_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    re(&RE, r"\s*[\[\(\{]\s*(B0[0-9A-Z]{8})\s*[\]\)\}]")
}

fn narrated_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    re(
        &RE,
        r"(?i)\s*(?:[\(\[]\s*(?:narrated|read|performed)\s+by\s+([^\)\]]+?)\s*[\)\]]|\s-\s+(?:narrated|read|performed)\s+by\s+(.+)$)",
    )
}

/// `{Narrator}`, Audiobookshelf's way of naming the narrator.
fn braced_narrator_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    re(&RE, r"\s*\{([^{}]+)\}")
}

/// `(Unabridged)`, `[64k]`, `(m4b)`: nothing about the book.
fn noise_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    re(
        &RE,
        r"(?i)\s*[\(\[]\s*(?:un)?abridged\s*[\)\]]|\s*[\(\[]\s*(?:\d{2,3}\s*k(?:bps)?|m4b|mp3|aac|audiobook|retail)\s*[\)\]]",
    )
}

/// `(2017)` after the title.
fn year_suffix_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    re(&RE, r"\s*[\(\[]((?:19|20)\d{2})[\)\]]$")
}

/// `2001 - American Gods`.
fn year_prefix_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    re(&RE, r"^((?:19|20)\d{2})\s*[-.]\s+(.+)$")
}

/// `Book 1 - Title`: a position in the series named by the folder above.
fn numbered_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    re(
        &RE,
        r"(?i)^(?:book|vol\.?|volume|#)\s*(\d{1,3}(?:\.\d)?)\s*[-:.]\s+(.+)$",
    )
}

/// `Mistborn 1 - The Final Empire`, `Earthsea #1 - …`, `Dune Book 2 - …`.
fn series_prefix_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    re(
        &RE,
        r"(?i)^(.*?[^\d\s].*?)\s+(?:#|book\s+|vol\.?\s*|volume\s+)?(\d{1,3}(?:\.\d)?)\s*[-:]\s+(.+)$",
    )
}

/// `The Final Empire (Mistborn #1)` or `(Mistborn, Book 1)`.
fn series_suffix_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    re(
        &RE,
        r"(?i)\s*[\(\[]([^\(\)\[\]]+?),?\s+(?:#|book\s+)(\d{1,3}(?:\.\d)?)[\)\]]$",
    )
}

/// `Disc 2`, `CD1`, `Part 3`: a folder inside the book's folder.
fn disc_folder_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    re(&RE, r"(?i)^(?:cd|disc|disk|part)\s*\d{1,3}$")
}

fn collapse(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn trim_separators(s: &str) -> String {
    collapse(
        s.trim_matches(|c: char| c.is_whitespace() || matches!(c, '-' | '_' | '.' | ',' | ':')),
    )
}

fn strip_audio_ext(name: &str) -> &str {
    match name.rsplit_once('.') {
        Some((head, ext))
            if !head.is_empty() && AUDIO_EXTS.contains(&ext.to_ascii_lowercase().as_str()) =>
        {
            head
        }
        _ => name,
    }
}

fn is_generic(folder: &str) -> bool {
    let lower = folder.trim().to_ascii_lowercase();
    lower.is_empty() || GENERIC_FOLDERS.contains(&lower.as_str())
}

/// Underscores as spaces, dashes of every kind as ` - `.
fn tidy(s: &str) -> String {
    let s = s.replace('_', " ").replace(['–', '—'], "-");
    collapse(&s)
}

/// True for something that reads like a person's name: two to four capitalized words or
/// initials (`J.K. Rowling`, `Ursula K. Le Guin`), no digits and no title words.
pub fn looks_like_person(s: &str) -> bool {
    let words: Vec<&str> = s.split_whitespace().collect();
    if words.is_empty() || words.len() > 5 || s.chars().any(|c| c.is_ascii_digit()) {
        return false;
    }
    // `J.K.` counts as two initials.
    let parts: usize = words
        .iter()
        .map(|w| w.split('.').filter(|p| !p.is_empty()).count().max(1))
        .sum();
    if parts < 2 {
        return false;
    }
    words.iter().all(|w| {
        let lower = w.to_lowercase();
        let first = w.chars().next().unwrap_or(' ');
        !STOPWORDS.contains(&lower.trim_matches('.'))
            && (first.is_uppercase()
                || ["le", "de", "van", "von", "da", "di", "du"].contains(&lower.as_str()))
    })
}

fn same(a: &str, b: &str) -> bool {
    let (a, b) = (normalize_title(a), normalize_title(b));
    !a.is_empty() && a == b
}

/// Parses an audiobook's path relative to its source. `folder_book` is true when the book is a
/// folder of parts, so the file's own name is a chapter, not the book.
pub fn parse_audiobook_path(relative_path: &str, folder_book: bool) -> ParsedAudiobookName {
    let path = Path::new(relative_path);
    let file_name = path
        .file_name()
        .and_then(|f| f.to_str())
        .unwrap_or(relative_path);
    let stem = tidy(strip_audio_ext(file_name));
    let mut dirs: Vec<String> = path
        .parent()
        .map(|p| {
            p.components()
                .filter_map(|c| c.as_os_str().to_str())
                .filter(|c| !is_generic(c))
                .map(tidy)
                .collect()
        })
        .unwrap_or_default();
    if folder_book && dirs.last().is_some_and(|d| disc_folder_re().is_match(d)) {
        dirs.pop();
    }

    // The book's own name, and the folders above it (author, then series).
    let (book_name, above): (String, Vec<String>) = if folder_book {
        match dirs.split_last() {
            Some((last, rest)) => (last.clone(), rest.to_vec()),
            None => (stem.clone(), Vec::new()),
        }
    } else {
        // A lone file in a folder named after it (`The Martian/The Martian.m4b`, or
        // `Andy Weir - Project Hail Mary/Project Hail Mary.m4b`): the folder is the book's.
        let stem_key = normalize_title(&stem);
        match dirs.split_last() {
            Some((last, rest))
                if !stem_key.is_empty() && normalize_title(last).contains(&stem_key) =>
            {
                (last.clone(), rest.to_vec())
            }
            _ => (stem.clone(), dirs.clone()),
        }
    };

    let mut out = ParsedAudiobookName::default();
    let mut name = book_name;
    if let Some(caps) = asin_re().captures(&name) {
        out.asin = Some(caps[1].to_string());
        name = asin_re().replace(&name, "").into_owned();
    }
    if let Some(caps) = narrated_re().captures(&name) {
        out.narrator = caps
            .get(1)
            .or_else(|| caps.get(2))
            .map(|m| trim_separators(m.as_str()));
        name = narrated_re().replace(&name, "").into_owned();
    }
    if let Some(caps) = braced_narrator_re().captures(&name) {
        out.narrator
            .get_or_insert_with(|| trim_separators(&caps[1]));
        name = braced_narrator_re().replace(&name, "").into_owned();
    }
    name = noise_re().replace_all(&name, "").into_owned();
    if let Some(caps) = year_suffix_re().captures(&name) {
        out.year = caps[1].parse().ok();
        name = year_suffix_re().replace(&name, "").into_owned();
    }
    name = trim_separators(&name);
    if let Some(caps) = year_prefix_re().captures(&name) {
        out.year = caps[1].parse().ok();
        name = caps[2].to_string();
    }
    if let Some(caps) = series_suffix_re().captures(&name) {
        out.series = Some(trim_separators(&caps[1]));
        out.series_index = caps[2].parse().ok();
        name = series_suffix_re().replace(&name, "").into_owned();
    }

    // Folders above: `Author/` or `Author/Series/`.
    let (folder_author, folder_series) = match above.as_slice() {
        [.., author, series] => (Some(author.clone()), Some(series.clone())),
        [author] => (Some(author.clone()), None),
        [] => (None, None),
    };

    if let Some(caps) = numbered_re().captures(&name) {
        out.series_index = caps[1].parse().ok();
        out.series = out.series.take().or_else(|| folder_series.clone());
        name = caps[2].to_string();
    } else if let Some(caps) = series_prefix_re().captures(&name) {
        let series = trim_separators(&caps[1]);
        // `Andy Weir 2 - …` is not a series; an author's name before a number is rare enough
        // that a name-like prefix with no folder author is left alone.
        let is_author = folder_author.as_deref().is_some_and(|a| same(a, &series));
        if !is_author && !looks_like_person(&series) {
            out.series = Some(series);
            out.series_index = caps[2].parse().ok();
            name = caps[3].to_string();
        }
    }
    if out.series.is_none() {
        out.series = folder_series;
    }

    // `Title by Author`.
    let mut author = folder_author;
    if let Some(idx) = name.to_lowercase().rfind(" by ") {
        let (title, by) = (&name[..idx], &name[idx + 4..]);
        let by = trim_separators(by);
        if !title.trim().is_empty()
            && looks_like_person(&by)
            && (author.is_none() || author.as_deref().is_some_and(|a| same(a, &by)))
        {
            author = Some(by);
            name = title.to_string();
        }
    }

    // `Author - Title`.
    if let Some((left, right)) = name.split_once(" - ") {
        let (left, right) = (trim_separators(left), trim_separators(right));
        if !left.is_empty() && !right.is_empty() {
            match author.as_deref() {
                Some(a) if same(a, &left) => name = right,
                Some(a) if same(a, &right) => name = left,
                Some(_) => {}
                None => {
                    let (l, r) = (looks_like_person(&left), looks_like_person(&right));
                    if l || r {
                        let (who, what) = if l { (left, right) } else { (right, left) };
                        out.order_guessed = l && r;
                        author = Some(who);
                        name = what;
                    }
                }
            }
        }
    }

    out.title = trim_separators(&name);
    if out.title.is_empty() {
        out.title = stem;
    }
    out.author = author.filter(|a| !a.is_empty());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(path: &str, folder: bool) -> ParsedAudiobookName {
        parse_audiobook_path(path, folder)
    }

    #[test]
    fn author_and_series_folders() {
        let b = p(
            "Audiobooks/Brandon Sanderson/Mistborn 1 - The Final Empire/01 - Chapter 1.mp3",
            true,
        );
        assert_eq!(b.title, "The Final Empire");
        assert_eq!(b.author.as_deref(), Some("Brandon Sanderson"));
        assert_eq!(b.series.as_deref(), Some("Mistborn"));
        assert_eq!(b.series_index, Some(1.0));

        let b = p(
            "Audiobooks/J.K. Rowling/Harry Potter/Book 1 - Harry Potter and the Philosopher's Stone/Part 01.mp3",
            true,
        );
        assert_eq!(b.title, "Harry Potter and the Philosopher's Stone");
        assert_eq!(b.author.as_deref(), Some("J.K. Rowling"));
        assert_eq!(b.series.as_deref(), Some("Harry Potter"));
        assert_eq!(b.series_index, Some(1.0));

        let b = p("Audiobooks/Ursula K. Le Guin/Earthsea 1 - A Wizard of Earthsea/A Wizard of Earthsea - 01.mp3", true);
        assert_eq!(b.title, "A Wizard of Earthsea");
        assert_eq!(b.author.as_deref(), Some("Ursula K. Le Guin"));
        assert_eq!(b.series.as_deref(), Some("Earthsea"));

        let b = p(
            "Audiobooks/Neil Gaiman/2001 - American Gods/American Gods.m4b",
            false,
        );
        assert_eq!((b.title.as_str(), b.year), ("American Gods", Some(2001)));
        assert_eq!(b.author.as_deref(), Some("Neil Gaiman"));

        let b = p("Audiobooks/Andy Weir/The Martian/The Martian.m4b", false);
        assert_eq!(b.title, "The Martian");
        assert_eq!(b.author.as_deref(), Some("Andy Weir"));

        let b = p("Audiobooks/Stephen King/The Shining.m4b", false);
        assert_eq!(b.title, "The Shining");
        assert_eq!(b.author.as_deref(), Some("Stephen King"));

        let b = p("Audiobooks/Becoming/Disc 2/03.mp3", true);
        assert_eq!(b.title, "Becoming");
    }

    #[test]
    fn names_carry_author_narrator_and_asin() {
        let b = p(
            "Audiobooks/Martha Wells - All Systems Red [B06XYBR9H4]/All Systems Red.m4b",
            false,
        );
        assert_eq!(b.title, "All Systems Red");
        assert_eq!(b.author.as_deref(), Some("Martha Wells"));
        assert_eq!(b.asin.as_deref(), Some("B06XYBR9H4"));
        assert!(b.order_guessed, "both sides read as names");

        let b = p(
            "Audiobooks/Stephen King - The Shining (Narrated by Campbell Scott).m4b",
            false,
        );
        assert_eq!(b.title, "The Shining");
        assert_eq!(b.author.as_deref(), Some("Stephen King"));
        assert_eq!(b.narrator.as_deref(), Some("Campbell Scott"));
        assert!(!b.order_guessed);

        let b = p("Audiobooks/Unabridged/Educated by Tara Westover.m4b", false);
        assert_eq!(b.title, "Educated");
        assert_eq!(b.author.as_deref(), Some("Tara Westover"));

        let b = p("Downloads/Atomic Habits - James Clear.m4b", false);
        assert_eq!(b.author.as_deref(), Some("Atomic Habits"));
        assert_eq!(b.title, "James Clear");
        assert!(
            b.order_guessed,
            "a catalog settles which side is the author"
        );

        let b = p("Audiobooks/Michelle Obama - Becoming/Part 1.mp3", true);
        assert_eq!(b.title, "Becoming");
        assert_eq!(b.author.as_deref(), Some("Michelle Obama"));

        let b = p(
            "Audiobooks/Project Hail Mary {Ray Porter} (Unabridged).m4b",
            false,
        );
        assert_eq!(b.title, "Project Hail Mary");
        assert_eq!(b.narrator.as_deref(), Some("Ray Porter"));

        let b = p("Audiobooks/The Final Empire (Mistborn #1).m4b", false);
        assert_eq!(b.title, "The Final Empire");
        assert_eq!(b.series.as_deref(), Some("Mistborn"));
    }

    #[test]
    fn plain_titles_stay_whole() {
        assert_eq!(p("Downloads/The Hobbit.m4b", false).title, "The Hobbit");
        let b = p("Audiobooks/Sapiens/Sapiens Part 1.mp3", true);
        assert_eq!((b.title.as_str(), b.author.as_deref()), ("Sapiens", None));
        let b = p(
            "Audiobooks/Sapiens - A Brief History of Humankind.m4b",
            false,
        );
        assert_eq!(b.title, "Sapiens - A Brief History of Humankind");
        assert_eq!(b.author, None);
        assert!(looks_like_person("J.R.R. Tolkien"));
        assert!(!looks_like_person("The Shining"));
        assert!(!looks_like_person("Dune"));
    }
}
