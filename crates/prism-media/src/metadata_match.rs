//! Deciding whether an online catalog entry (MusicBrainz recording, OpenLibrary work) is the
//! same thing as a local file. Pure functions, so every threshold is unit-tested.
//!
//! A match is **confident** only when the titles agree, the artist or author agrees, and (for
//! music) the durations agree; then it can be applied without asking. Entries that merely look
//! related become **suggestions** for Pending. Anything less is dropped, so an unrelated search
//! hit never puts an item up for review.

use std::collections::HashSet;
use std::sync::OnceLock;

use regex::Regex;
use unicode_normalization::UnicodeNormalization;

/// Title similarity at or above which an entry is worth suggesting.
pub const SUGGEST_MIN_TITLE: f32 = 0.6;
/// ...and when no artist or author is known to back the title up.
pub const SUGGEST_MIN_TITLE_ALONE: f32 = 0.8;

/// The title similarity a suggestion needs, given whether a name corroborates it.
fn suggest_min(has_name: bool) -> f32 {
    if has_name {
        SUGGEST_MIN_TITLE
    } else {
        SUGGEST_MIN_TITLE_ALONE
    }
}
/// Title similarity required for a confident match.
pub const CONFIDENT_MIN_TITLE: f32 = 0.95;
/// Largest duration difference (ms) of a confident music match.
pub const CONFIDENT_MAX_DURATION_DIFF_MS: i64 = 5_000;
/// Suggestions kept per item.
pub const MAX_SUGGESTIONS: usize = 3;

/// What we know about a local track.
#[derive(Debug, Clone, Default)]
pub struct TrackQuery {
    pub title: String,
    pub artist: Option<String>,
    pub duration_ms: Option<i64>,
}

/// One catalog recording (MusicBrainz, Deezer or iTunes), reduced to what matching and applying
/// need.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RecordingCandidate {
    /// `musicbrainz`, `deezer` or `itunes`.
    pub provider: String,
    pub recording_id: String,
    pub title: String,
    /// Full artist credit as MusicBrainz writes it (`A feat. B`).
    pub artist_credit: String,
    /// The individual credited artists.
    pub artists: Vec<String>,
    pub length_ms: Option<i64>,
    pub release_id: Option<String>,
    pub release_title: Option<String>,
    /// The album's artist when it differs from the track's (`Various Artists` on a compilation).
    pub album_artist: Option<String>,
    /// Album cover, as large as the catalog offers.
    pub cover_url: Option<String>,
    pub track_number: Option<i32>,
    pub year: Option<i32>,
    /// Search score, 0–100 (100 for catalogs that rank without scoring).
    pub score: u32,
}

impl RecordingCandidate {
    /// On a compilation (`Various Artists`, a label's best-of) rather than the artist's own release.
    pub fn on_compilation(&self) -> bool {
        self.album_artist
            .as_deref()
            .is_some_and(|a| normalize_for_match(a) == "various artists")
    }
}

/// What we know about a local book.
#[derive(Debug, Clone, Default)]
pub struct BookQuery {
    pub title: String,
    pub author: Option<String>,
    pub isbn: Option<String>,
}

/// One OpenLibrary work.
#[derive(Debug, Clone, PartialEq)]
pub struct BookCandidate {
    /// Work id without the `/works/` prefix.
    pub work_id: String,
    pub title: String,
    pub authors: Vec<String>,
    pub year: Option<i32>,
    pub cover_url: Option<String>,
    /// True when the candidate came from an exact ISBN lookup.
    pub by_isbn: bool,
}

/// The verdict on a set of candidates.
#[derive(Debug, Clone, PartialEq)]
pub enum MatchVerdict<T> {
    /// Apply this one.
    Confident(T),
    /// Related entries, best first, for someone to pick from.
    Suggestions(Vec<(T, f32)>),
    /// Nothing related.
    NoMatch,
}

fn feat_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)[\(\[]?\s*\b(?:ft\.?|feat\.?|featuring)\s+[^\)\]]*[\)\]]?").expect("regex")
    })
}

fn neutral_version_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)[\(\[]\s*(?:original mix|radio edit|album version|official (?:audio|video))\s*[\)\]]")
            .expect("regex")
    })
}

/// Lowercase, accents stripped, featured artists and neutral version labels (`Original Mix`)
/// dropped, punctuation folded to spaces.
pub fn normalize_for_match(s: &str) -> String {
    let neutral = neutral_version_re().replace_all(s, " ");
    let no_feat = feat_re().replace_all(&neutral, " ");
    let folded: String = no_feat
        .nfkd()
        .filter(|c| !unicode_normalization::char::is_combining_mark(*c))
        .map(|c| {
            if c.is_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                ' '
            }
        })
        .collect();
    let words: Vec<&str> = folded.split_whitespace().collect();
    let words = match words.first() {
        Some(&"the") | Some(&"a") | Some(&"an") if words.len() > 1 => &words[1..],
        _ => &words[..],
    };
    words.join(" ")
}

/// 1.0 for equal titles after normalizing, else the Dice coefficient of their word sets.
pub fn title_similarity(a: &str, b: &str) -> f32 {
    let (na, nb) = (normalize_for_match(a), normalize_for_match(b));
    if na.is_empty() || nb.is_empty() {
        return 0.0;
    }
    if na == nb {
        return 1.0;
    }
    let wa: HashSet<&str> = na.split(' ').collect();
    let wb: HashSet<&str> = nb.split(' ').collect();
    let common = wa.intersection(&wb).count() as f32;
    2.0 * common / (wa.len() + wb.len()) as f32
}

fn name_separator_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"(?i)\s*(?:&|,|;|/|\bx\b|\band\b|\bvs\.?|\bwith\b|\bft\.?|\bfeat\.?|\bfeaturing\b)\s*",
        )
        .expect("regex")
    })
}

/// The individual names in an artist or author string: `A & B`, `A x B`, `A, B and C`, `A feat. B`.
pub fn split_names(s: &str) -> Vec<String> {
    name_separator_re()
        .split(s)
        .map(normalize_for_match)
        .filter(|n| !n.is_empty())
        .collect()
}

/// The first credited name as written, to search by: catalogs join collaborators differently
/// (`x`, `&`, `feat.`), so a search on the whole credit can miss.
pub fn primary_name(s: &str) -> Option<String> {
    name_separator_re()
        .split(s)
        .map(str::trim)
        .find(|n| !n.is_empty())
        .map(str::to_string)
}

/// A title to search for: featured artists dropped, since catalogs credit them as artists.
pub fn search_title(t: &str) -> String {
    feat_re()
        .replace_all(t, " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// True when the two credits share an artist (or author). A multi-word name also matches when
/// all its words appear on the other side, so `Herbert, Frank` matches `Frank Herbert`.
pub fn names_overlap(a: &str, b: &[String]) -> bool {
    let left = split_names(a);
    let right: Vec<String> = b.iter().flat_map(|n| split_names(n)).collect();
    if left.iter().any(|n| right.contains(n)) {
        return true;
    }
    let words = |names: &[String]| -> HashSet<String> {
        names
            .iter()
            .flat_map(|n| n.split(' ').map(str::to_string))
            .collect()
    };
    let (lw, rw) = (words(&left), words(&right));
    let covered = |name: &String, pool: &HashSet<String>| {
        let ws: Vec<&str> = name.split(' ').collect();
        ws.len() >= 2 && ws.iter().all(|w| pool.contains(*w))
    };
    right.iter().any(|n| covered(n, &lw)) || left.iter().any(|n| covered(n, &rw))
}

fn duration_ok(query: Option<i64>, candidate: Option<i64>) -> Option<bool> {
    match (query, candidate) {
        (Some(q), Some(c)) => Some((q - c).abs() <= CONFIDENT_MAX_DURATION_DIFF_MS),
        _ => None,
    }
}

/// 0–1 likeness of a recording to the local track: mostly title, then artist, then duration.
pub fn score_recording(q: &TrackQuery, c: &RecordingCandidate) -> f32 {
    let title = title_similarity(&q.title, &c.title);
    let artist = match &q.artist {
        Some(a) => {
            if names_overlap(a, &c.artists)
                || names_overlap(a, std::slice::from_ref(&c.artist_credit))
            {
                1.0
            } else {
                0.0
            }
        }
        None => 0.5,
    };
    let duration = match duration_ok(q.duration_ms, c.length_ms) {
        Some(true) => 1.0,
        Some(false) => 0.0,
        None => 0.5,
    };
    // Among equal matches the artist's own release beats a compilation that repeats it.
    let compilation = if c.on_compilation() { 0.02 } else { 0.0 };
    0.55 * title + 0.3 * artist + 0.15 * duration - compilation
}

/// Confident when the best recording has the same title, a shared artist, a matching duration
/// (when both are known) and a strong search score. Re-releases of one recording on several
/// albums are normal, so a runner-up with the same title is not a conflict.
pub fn judge_recordings(
    q: &TrackQuery,
    candidates: &[RecordingCandidate],
) -> MatchVerdict<RecordingCandidate> {
    let mut scored: Vec<(RecordingCandidate, f32)> = candidates
        .iter()
        .filter(|c| title_similarity(&q.title, &c.title) >= suggest_min(q.artist.is_some()))
        .filter(|c| match &q.artist {
            Some(a) => {
                names_overlap(a, &c.artists)
                    || names_overlap(a, std::slice::from_ref(&c.artist_credit))
            }
            None => true,
        })
        .map(|c| (c.clone(), score_recording(q, c)))
        .collect();
    scored.sort_by(|a, b| b.1.total_cmp(&a.1));
    let Some((best, _)) = scored.first() else {
        return MatchVerdict::NoMatch;
    };
    let confident = q.artist.is_some()
        && title_similarity(&q.title, &best.title) >= CONFIDENT_MIN_TITLE
        && duration_ok(q.duration_ms, best.length_ms) != Some(false)
        && best.score >= 90;
    if confident {
        return MatchVerdict::Confident(best.clone());
    }
    scored.truncate(MAX_SUGGESTIONS);
    MatchVerdict::Suggestions(scored)
}

/// The part of a book title before a subtitle (`Dune: Deluxe Edition` → `Dune`).
fn main_title(t: &str) -> &str {
    t.split([':', '—']).next().unwrap_or(t).trim()
}

fn book_title_similarity(a: &str, b: &str) -> f32 {
    title_similarity(a, b).max(title_similarity(main_title(a), main_title(b)))
}

/// Confident for an ISBN hit, or for the same title by a shared author. Without a known author a
/// title alone is only a suggestion: many books share a title.
pub fn judge_books(q: &BookQuery, candidates: &[BookCandidate]) -> MatchVerdict<BookCandidate> {
    if let [only] = candidates {
        if only.by_isbn {
            return MatchVerdict::Confident(only.clone());
        }
    }
    let mut scored: Vec<(BookCandidate, f32)> = candidates
        .iter()
        .map(|c| {
            let title = book_title_similarity(&q.title, &c.title);
            let author = match &q.author {
                Some(a) if names_overlap(a, &c.authors) => 1.0,
                Some(_) => 0.0,
                None => 0.5,
            };
            (c.clone(), title, 0.7 * title + 0.3 * author)
        })
        .filter(|(_, title, _)| *title >= suggest_min(q.author.is_some()))
        .filter(|(c, _, _)| match &q.author {
            Some(a) => names_overlap(a, &c.authors),
            None => true,
        })
        .map(|(c, _, score)| (c, score))
        .collect();
    scored.sort_by(|a, b| b.1.total_cmp(&a.1));
    let Some((best, _)) = scored.first() else {
        return MatchVerdict::NoMatch;
    };
    if q.author.is_some() && book_title_similarity(&q.title, &best.title) >= CONFIDENT_MIN_TITLE {
        return MatchVerdict::Confident(best.clone());
    }
    scored.truncate(MAX_SUGGESTIONS);
    MatchVerdict::Suggestions(scored)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(title: &str, artist: &str, length_ms: Option<i64>, score: u32) -> RecordingCandidate {
        RecordingCandidate {
            recording_id: format!("rec-{title}-{artist}"),
            title: title.into(),
            artist_credit: artist.into(),
            artists: split_names(artist),
            length_ms,
            release_id: Some("rel".into()),
            release_title: Some("Album".into()),
            year: Some(2017),
            score,
            ..Default::default()
        }
    }

    fn track(title: &str, artist: Option<&str>, ms: i64) -> TrackQuery {
        TrackQuery {
            title: title.into(),
            artist: artist.map(Into::into),
            duration_ms: Some(ms),
        }
    }

    #[test]
    fn normalizing() {
        assert_eq!(normalize_for_match("Fly Away (feat. Anjulie)"), "fly away");
        assert_eq!(normalize_for_match("The Imperial March"), "imperial march");
        assert_eq!(normalize_for_match("Beyoncé – Halo!"), "beyonce halo");
        assert_eq!(title_similarity("H.I.T.P", "h i t p"), 1.0);
        assert!(title_similarity("Prism Sample Guide", "A Tale of Prism") < SUGGEST_MIN_TITLE);
        assert_eq!(
            split_names("Major Lazer & DJ Snake"),
            vec!["major lazer", "dj snake"]
        );
        assert_eq!(
            split_names("Haterade x Contrvbvnd"),
            vec!["haterade", "contrvbvnd"]
        );
        assert!(names_overlap(
            "TheFatRat",
            &["TheFatRat feat. Anjulie".into()]
        ));
        assert!(!names_overlap("Lookas", &["Lookas Jr".into()]));
        assert_eq!(
            primary_name("Haterade x Contrvbvnd").as_deref(),
            Some("Haterade")
        );
        assert_eq!(primary_name("Slips & Slurs").as_deref(), Some("Slips"));
        assert_eq!(search_title("Fly Away (feat. Anjulie)"), "Fly Away");
        assert_eq!(
            search_title("679 (DJ Spider Remix) (feat. Remy Boyz)"),
            "679 (DJ Spider Remix)"
        );
    }

    #[test]
    fn same_song_same_artist_same_length_is_confident() {
        let q = track("Fly Away (feat. Anjulie)", Some("TheFatRat"), 200_000);
        let c = rec("Fly Away", "TheFatRat feat. Anjulie", Some(201_500), 100);
        assert_eq!(
            judge_recordings(&q, std::slice::from_ref(&c)),
            MatchVerdict::Confident(c)
        );
    }

    #[test]
    fn a_wrong_length_or_weak_score_is_only_a_suggestion() {
        let q = track("Genesis", Some("Lookas"), 180_000);
        let long = rec("Genesis", "Lookas", Some(400_000), 100);
        assert!(
            matches!(judge_recordings(&q, &[long]), MatchVerdict::Suggestions(s) if s.len() == 1)
        );
        let weak = rec("Genesis", "Lookas", Some(180_000), 70);
        assert!(matches!(
            judge_recordings(&q, &[weak]),
            MatchVerdict::Suggestions(_)
        ));
    }

    #[test]
    fn no_artist_never_auto_applies() {
        let q = track("TRAP MUSIC MIX", None, 3_600_000);
        let c = rec("Trap Music Mix", "Someone", Some(3_600_000), 100);
        assert!(matches!(
            judge_recordings(&q, &[c]),
            MatchVerdict::Suggestions(_)
        ));
    }

    #[test]
    fn unrelated_hits_are_dropped() {
        let q = track("Subliminal", Some("EDRO"), 200_000);
        let other_artist = rec("Subliminal", "Somebody Else", Some(200_000), 100);
        let other_song = rec("Moonlight Sonata", "EDRO", Some(200_000), 100);
        assert_eq!(
            judge_recordings(&q, &[other_artist, other_song]),
            MatchVerdict::NoMatch
        );
        assert_eq!(judge_recordings(&q, &[]), MatchVerdict::NoMatch);
        // Without an artist, a title that only shares words is not a suggestion.
        let q = track("TRAP MUSIC MIX", None, 3_600_000);
        let c = rec(
            "Middle East (Original Futurestep Trap Music Mix)",
            "Soundgarden",
            None,
            48,
        );
        assert_eq!(judge_recordings(&q, &[c]), MatchVerdict::NoMatch);
        // An untagged test tone named after its file never draws suggestions from unrelated music.
        let q = track("track01", None, 3_000);
        assert_eq!(
            judge_recordings(&q, &[rec("Moonlight Sonata", "Beethoven", None, 95)]),
            MatchVerdict::NoMatch
        );
    }

    #[test]
    fn suggestions_are_capped_and_ordered() {
        let q = track("Lean On", Some("Major Lazer"), 176_000);
        let cands = vec![
            rec("Lean On (Remix)", "Major Lazer", Some(300_000), 80),
            rec("Lean On", "Major Lazer & DJ Snake", Some(176_000), 85),
            rec("Lean On (Live)", "Major Lazer", None, 60),
            rec("Lean On (Acoustic)", "Major Lazer", None, 60),
        ];
        let MatchVerdict::Suggestions(s) = judge_recordings(&q, &cands) else {
            panic!()
        };
        assert_eq!(s.len(), MAX_SUGGESTIONS);
        assert_eq!(s[0].0.title, "Lean On");
    }

    fn book(title: &str, authors: &[&str], by_isbn: bool) -> BookCandidate {
        BookCandidate {
            work_id: format!("OL-{title}"),
            title: title.into(),
            authors: authors.iter().map(|a| a.to_string()).collect(),
            year: Some(1965),
            cover_url: None,
            by_isbn,
        }
    }

    #[test]
    fn books() {
        let q = BookQuery {
            title: "Dune".into(),
            author: Some("Frank Herbert".into()),
            isbn: None,
        };
        let dune = book("Dune", &["Frank Herbert"], false);
        assert_eq!(
            judge_books(&q, std::slice::from_ref(&dune)),
            MatchVerdict::Confident(dune)
        );
        let q = BookQuery {
            title: "Dune: Deluxe Edition".into(),
            author: Some("Herbert, Frank".into()),
            ..Default::default()
        };
        assert!(matches!(
            judge_books(&q, &[book("Dune", &["Frank Herbert"], false)]),
            MatchVerdict::Suggestions(_) | MatchVerdict::Confident(_)
        ));
        // Title only: suggest, never apply.
        let q = BookQuery {
            title: "Dune".into(),
            ..Default::default()
        };
        assert!(matches!(
            judge_books(&q, &[book("Dune", &["Frank Herbert"], false)]),
            MatchVerdict::Suggestions(_)
        ));
        // An exact ISBN hit is enough.
        let hit = book("Something Else", &["X"], true);
        assert_eq!(
            judge_books(&q, std::slice::from_ref(&hit)),
            MatchVerdict::Confident(hit)
        );
        // A report is not a book.
        let q = BookQuery {
            title: "QA4 Follow-up Garden Check-in session report".into(),
            ..Default::default()
        };
        assert_eq!(
            judge_books(
                &q,
                &[book(
                    "The Secret Garden",
                    &["Frances Hodgson Burnett"],
                    false
                )]
            ),
            MatchVerdict::NoMatch
        );
    }
}
