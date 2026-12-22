use std::path::Path;
use std::sync::OnceLock;

use regex::Regex;

use super::{extension, EbookScanResult};
use crate::audiobook_name::looks_like_person;
use crate::isbn::{looks_like_isbn, normalize_isbn};
use crate::{is_opaque_name, normalize_title};

fn without_copy_suffix(stem: &str) -> &str {
    static COPY_SUFFIX: OnceLock<Regex> = OnceLock::new();
    let copy = COPY_SUFFIX.get_or_init(|| Regex::new(r"(?:\s*\(\d{1,3}\))+$").unwrap());
    let stem = stem.trim();
    copy.find(stem)
        .map_or(stem, |suffix| &stem[..suffix.start()])
}

fn series_volume_title(stem: &str) -> Option<&str> {
    let (prefix, title) = stem.split_once(" - ")?;
    let words: Vec<&str> = prefix.split_whitespace().collect();
    let number = words.last()?.parse::<u16>().ok()?;
    if number > 999 || words.len() < 2 {
        return None;
    }
    let first = words.first()?.chars().next()?;
    first.is_alphabetic().then_some(title.trim())
}

fn ebook_filename_title(filename: &Path) -> Option<String> {
    static GENERIC: OnceLock<Regex> = OnceLock::new();
    let stem = filename.file_stem()?.to_string_lossy();
    let mut candidate = stem.trim();
    let mut title_candidate = candidate;
    if matches!(extension(filename).as_str(), "epub" | "pdf") {
        candidate = without_copy_suffix(candidate);
        let generic = GENERIC.get_or_init(|| {
            Regex::new(
                r"(?ix)^(?: (?:e[-_\s]?)?book | unknown
                    | scan[\s_-]*\d{4}[-_.]\d{2}[-_.]\d{2}
                      (?:[\s_t-]+\d{2}[.:_-]\d{2}(?:[.:_-]\d{2})?)?
                )$",
            )
            .unwrap()
        });
        if generic.is_match(candidate) || looks_like_isbn(candidate) {
            return None;
        }
        title_candidate = series_volume_title(candidate).unwrap_or(title_candidate);
    }
    if is_opaque_name(candidate) {
        return None;
    }
    Some(
        title_candidate
            .replace('_', " ")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" "),
    )
}

fn display_slug_part(part: &str) -> String {
    let mut characters = part.chars();
    let Some(first) = characters.next() else {
        return String::new();
    };
    format!(
        "{}{}",
        first.to_ascii_uppercase(),
        characters.as_str().to_ascii_lowercase()
    )
}

fn slug_credit(name: &str) -> Option<(String, String)> {
    if !name
        .chars()
        .all(|character| character.is_ascii_lowercase() || character == '-')
    {
        return None;
    }
    let parts: Vec<&str> = name.split('-').filter(|part| !part.is_empty()).collect();
    if parts.len() < 4 {
        return None;
    }
    let (title_parts, author_parts) = parts.split_at(parts.len() - 2);
    let title = title_parts
        .iter()
        .map(|part| display_slug_part(part))
        .collect::<Vec<_>>()
        .join(" ");
    let author = author_parts
        .iter()
        .map(|part| display_slug_part(part))
        .collect::<Vec<_>>()
        .join(" ");
    Some((title, author))
}

pub(super) fn usable_title(value: &str) -> bool {
    !value.trim().eq_ignore_ascii_case("unknown")
}

pub(super) fn non_placeholder_credit(value: &str) -> bool {
    !matches!(
        normalize_title(value).as_str(),
        "" | "unknown" | "unknown author"
    )
}

fn plausible_author(name: &str) -> bool {
    looks_like_person(name)
        && name.chars().all(|character| {
            character.is_alphabetic() || matches!(character, ' ' | '.' | '-' | '\'' | '’')
        })
        && !name.split_whitespace().any(|word| {
            matches!(
                word.to_ascii_lowercase().as_str(),
                "edition"
                    | "guide"
                    | "manual"
                    | "version"
                    | "title"
                    | "unknown"
                    | "retail"
                    | "draft"
                    | "pdf"
                    | "epub"
            )
        })
}

enum FilenameCredit {
    Named { title: String, author: String },
    Unordered(UnorderedCredit),
}

pub struct UnorderedCredit {
    left: String,
    right: String,
}

impl UnorderedCredit {
    pub fn from_stem(stem: &str) -> Option<Self> {
        match filename_credit(stem, &EbookScanResult::default())? {
            FilenameCredit::Unordered(credit) => Some(credit),
            FilenameCredit::Named { .. } => None,
        }
    }

    pub(crate) fn orders(&self) -> [(&str, &str); 2] {
        [(&self.left, &self.right), (&self.right, &self.left)]
    }

    pub fn agrees_with(&self, title: &str, author: &str) -> bool {
        let title = normalize_title(title);
        let author = normalize_title(author);
        self.orders().into_iter().any(|(name, person)| {
            normalize_title(name) == title && normalize_title(person) == author
        })
    }
}

fn filename_credit(name: &str, metadata: &EbookScanResult) -> Option<FilenameCredit> {
    static HOST: OnceLock<Regex> = OnceLock::new();
    static RETAIL: OnceLock<Regex> = OnceLock::new();
    let host =
        HOST.get_or_init(|| Regex::new(r"(?i)^(?:[a-z0-9-]+\.)+(?:com|org|net)\s+").unwrap());
    let retail = RETAIL.get_or_init(|| Regex::new(r"(?i)\s*\[retail\]$").unwrap());
    let name = host.replace(name, "");
    let name = retail.replace(&name, "");
    let consistent = |title: &str, author: &str| {
        non_placeholder_credit(title)
            && !is_opaque_name(title)
            && !looks_like_isbn(title)
            && plausible_author(author)
            && metadata
                .title
                .as_deref()
                .is_none_or(|known| normalize_title(known) == normalize_title(title))
            && metadata
                .author
                .as_deref()
                .is_none_or(|known| normalize_title(known) == normalize_title(author))
    };
    let named = |title: &str, author: &str| FilenameCredit::Named {
        title: title.to_owned(),
        author: author.to_owned(),
    };
    if let Some(index) = name.to_ascii_lowercase().rfind(" by ") {
        let (title, author) = (&name[..index], &name[index + 4..]);
        if consistent(title, author) {
            return Some(named(title, author));
        }
    }
    if let Some((title, author)) = name
        .strip_suffix(')')
        .and_then(|stem| stem.rsplit_once(" ("))
    {
        if consistent(title, author) {
            return Some(named(title, author));
        }
        if metadata
            .title
            .as_deref()
            .is_some_and(|known| normalize_title(known) == normalize_title(title))
        {
            let lead_author = author.split(',').next().map(str::trim).filter(|value| {
                value.len() >= 3
                    && value.chars().all(|character| {
                        character.is_alphabetic() || matches!(character, '-' | '\'' | '’')
                    })
            });
            if let Some(lead_author) = lead_author {
                return Some(named(title, lead_author));
            }
        }
    }
    if let Some((title, author)) = slug_credit(&name) {
        if consistent(&title, &author) {
            return Some(named(&title, &author));
        }
    }
    let (left, right) = name.split_once(" - ")?;
    if right.contains(" - ") {
        return None;
    }
    if let Some((last, first)) = left.split_once(", ") {
        let author = format!("{first} {last}");
        if consistent(right, &author) {
            return Some(named(right, &author));
        }
    }
    match (consistent(right, left), consistent(left, right)) {
        (true, false) => Some(named(right, left)),
        (false, true) => Some(named(left, right)),
        (true, true) if normalize_title(left) != normalize_title(right) => {
            Some(FilenameCredit::Unordered(UnorderedCredit {
                left: left.to_owned(),
                right: right.to_owned(),
            }))
        }
        _ => None,
    }
}

impl EbookScanResult {
    pub(super) fn with_filename_metadata(mut self, filename: &Path) -> Self {
        if !matches!(self.format.as_str(), "epub" | "pdf") {
            return self;
        }
        if self.isbn.is_none() {
            self.isbn = self.title.as_deref().and_then(normalize_isbn);
            if self.isbn.is_none() && self.title.as_deref().is_none_or(is_opaque_name) {
                self.isbn = filename
                    .file_stem()
                    .and_then(|stem| stem.to_str())
                    .and_then(|stem| normalize_isbn(without_copy_suffix(stem)));
            }
        }
        self.title = self
            .title
            .filter(|value| !is_opaque_name(value) && !looks_like_isbn(value));
        if self.title.is_none() || self.author.is_none() {
            if let Some(FilenameCredit::Named { title, author }) =
                ebook_filename_title(filename).and_then(|name| filename_credit(&name, &self))
            {
                self.title.get_or_insert(title);
                self.author.get_or_insert(author);
            }
        }
        self
    }

    pub fn catalog_title(&self, filename: &Path) -> (String, bool) {
        let title = self
            .title
            .as_deref()
            .map(str::trim)
            .filter(|title| !is_opaque_name(title) && !looks_like_isbn(title))
            .map(str::to_owned)
            .or_else(|| ebook_filename_title(filename));
        match title {
            Some(title) => (title, false),
            None => (
                format!("Untitled {}", self.format.to_ascii_uppercase()),
                true,
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ebook::scan_ebook_name;

    fn title(scanned: Option<&str>, name: &str) -> (String, bool) {
        let filename = Path::new(name);
        let mut book = scan_ebook_name(filename);
        book.title = scanned.map(str::to_owned);
        book.catalog_title(filename)
    }

    #[test]
    fn read_credits_from_the_original_ebook_name() {
        for (filename, expected, author) in [
            (
                "A Walk by the River by Lee Green.pdf",
                "A Walk by the River",
                "Lee Green",
            ),
            (
                "García Márquez, Gabriel - One Hundred Years.epub",
                "One Hundred Years",
                "Gabriel García Márquez",
            ),
            (
                "Notes (Ada Byron Lovelace).epub",
                "Notes",
                "Ada Byron Lovelace",
            ),
            (
                "J.R.R. Tolkien - The Hobbit.pdf",
                "The Hobbit",
                "J.R.R. Tolkien",
            ),
            (
                "The Dispossessed - Ursula K. Le Guin.epub",
                "The Dispossessed",
                "Ursula K. Le Guin",
            ),
            (
                "books.example.org_An_Island_-_Robin_Lake_[Retail].epub",
                "An Island",
                "Robin Lake",
            ),
        ] {
            let path = Path::new(filename);
            let scan = scan_ebook_name(path);
            assert_eq!(
                scan.catalog_title(path),
                (expected.to_owned(), false),
                "{filename}"
            );
            assert_eq!(scan.author.as_deref(), Some(author), "{filename}");
        }
    }

    #[test]
    fn do_not_turn_subtitles_or_ambiguous_words_into_local_authors() {
        for stem in [
            "History (Second Edition)",
            "The Lighthouse (Revised Edition)",
            "The Road - Study Guide",
            "Learn by Doing",
            "Step by Step",
            "The Mountain (Volume Two)",
            "Winter Garden - Alice Brown",
            "The Trial - Part 1",
            "A Book (2021)",
            "Unknown Worlds",
            "An Example - Another Title",
            "An Island - Unknown Author",
            "Unknown Author - Winter Garden",
            "Winter Garden - Unknown Author",
        ] {
            let filename = format!("{stem}.epub");
            let path = Path::new(&filename);
            let scan = scan_ebook_name(path);
            assert_eq!(scan.catalog_title(path).0, stem);
            assert_eq!(scan.author, None, "{stem}");
        }
    }

    #[test]
    fn skip_placeholder_fields_without_losing_later_embedded_values() {
        let embedded = crate::ebook::parse_epub_opf(
            "<package><metadata>
            <dc:title>Unknown</dc:title><dc:creator>Unknown Author</dc:creator>
            <dc:title>Unknown Worlds</dc:title><dc:creator>Robin Lake</dc:creator>
        </metadata></package>",
        );
        assert_eq!(embedded.title.as_deref(), Some("Unknown Worlds"));
        assert_eq!(embedded.author.as_deref(), Some("Robin Lake"));
    }

    #[test]
    fn unrelated_identifiers_do_not_hide_the_real_isbn() {
        let xml = "<package><metadata>
            <dc:identifier>urn:uuid:0306406152</dc:identifier>
            <dc:identifier>urn:isbn:9780306406158</dc:identifier>
            <dc:identifier>urn:isbn:0-8044-2957-x</dc:identifier>
        </metadata></package>";
        let embedded = crate::ebook::parse_epub_opf(xml);
        let sidecar = crate::audio::parse_opf_metadata(xml).unwrap();
        assert_eq!(embedded.isbn.as_deref(), Some("080442957X"));
        assert_eq!(sidecar.isbn, embedded.isbn);
    }

    #[test]
    fn isbn_names_are_evidence_not_titles() {
        let filename = Path::new("ISBN-10 0-8044-2957-x (2).epub");
        let book = scan_ebook_name(filename);
        assert_eq!(book.isbn.as_deref(), Some("080442957X"));
        assert_eq!(book.catalog_title(filename), ("Untitled EPUB".into(), true));
        let invalid = Path::new("ISBN-10 0-8044-2957-9.pdf");
        assert!(scan_ebook_name(invalid).isbn.is_none());
        assert!(ebook_filename_title(invalid).is_none());
        let mut titled = scan_ebook_name(Path::new("book.epub"));
        titled.title = Some("Local Title".into());
        assert!(titled.with_filename_metadata(filename).isbn.is_none());
        assert!(scan_ebook_name(Path::new("9780306406157.cbz"))
            .isbn
            .is_none());
    }

    #[test]
    fn titles_from_metadata_then_name_then_untitled() {
        assert_eq!(
            title(Some("Moby Dick"), "x.epub"),
            ("Moby Dick".into(), false)
        );
        assert_eq!(title(Some("Book"), "book (5).pdf"), ("Book".into(), false));
        assert_eq!(
            title(None, "Sample_Guide.pdf"),
            ("Sample Guide".into(), false)
        );
        assert_eq!(
            title(None, "01M7TQ62A898AZ6JAVFW7H45AW-export.pdf"),
            ("Untitled PDF".into(), true)
        );
        assert_eq!(
            title(
                Some("3f2504e0-4f89-11d3-9a0c-0305e82c3301"),
                "scan_0001.epub"
            ),
            ("Untitled EPUB".into(), true)
        );
    }

    #[test]
    fn generic_copies_and_scanner_dates_are_not_titles() {
        for name in [
            "Book.epub",
            "E-Book (17).PDF",
            "ebook (1) (2).epub",
            "document (1).pdf",
            "3f2504e0-4f89-11d3-9a0c-0305e82c3301 (2).epub",
            "Scan 2025-02-18 13.15.09.pdf",
            "Scan_2024_11_30_09-10-11 (2).pdf",
            "scan-2024-12-12.pdf",
        ] {
            assert!(ebook_filename_title(Path::new(name)).is_none(), "{name}");
        }
        for name in [
            "Book 2",
            "The Book",
            "1984",
            "It",
            "Book (2024)",
            "Scan Results 2024-12-12",
            "Scan 2024-12-12 Notes",
            "Scanner",
            "Book of Days (1)",
        ] {
            assert_eq!(title(None, &format!("{name}.epub")), (name.into(), false));
        }
        assert_eq!(
            ebook_filename_title(Path::new("Book.cbz")).as_deref(),
            Some("Book")
        );
    }

    #[test]
    fn normalizes_slug_credits_and_series_volume_prefixes() {
        let slug = Path::new("the-three-body-problem-cixin-liu.epub");
        let scan = scan_ebook_name(slug);
        assert_eq!(
            scan.catalog_title(slug),
            ("The Three Body Problem".into(), false)
        );
        assert_eq!(scan.author.as_deref(), Some("Cixin Liu"));

        let series = Path::new("Discworld 01 - The Colour of Magic.epub");
        let scan = scan_ebook_name(series);
        assert_eq!(
            scan.catalog_title(series),
            ("The Colour of Magic".into(), false)
        );
    }

    #[test]
    fn uses_a_parenthetical_lead_author_when_the_embedded_title_agrees() {
        let filename = Path::new("Deep Learning (Goodfellow, Bengio, Courville).pdf");
        let mut scan = scan_ebook_name(filename);
        scan.title = Some("Deep Learning".into());
        let scan = scan.with_filename_metadata(filename);
        assert_eq!(scan.author.as_deref(), Some("Goodfellow"));
    }
}
