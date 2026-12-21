use std::path::Path;
use std::sync::OnceLock;

use regex::Regex;

use super::{extension, EbookScanResult};
use crate::is_opaque_name;
use crate::isbn::{looks_like_isbn, normalize_isbn};

fn without_copy_suffix(stem: &str) -> &str {
    static COPY_SUFFIX: OnceLock<Regex> = OnceLock::new();
    let copy = COPY_SUFFIX.get_or_init(|| Regex::new(r"(?:\s*\(\d{1,3}\))+$").unwrap());
    let stem = stem.trim();
    copy.find(stem)
        .map_or(stem, |suffix| &stem[..suffix.start()])
}

pub fn ebook_filename_title(filename: &Path) -> Option<String> {
    static GENERIC: OnceLock<Regex> = OnceLock::new();
    let stem = filename.file_stem()?.to_string_lossy();
    let mut candidate = stem.trim();
    if matches!(extension(filename).as_str(), "epub" | "pdf") {
        candidate = without_copy_suffix(candidate);
        let generic = GENERIC.get_or_init(|| {
            Regex::new(
                r"(?ix)^(?: (?:e[-_\s]?)?book
                    | scan[\s_-]*\d{4}[-_.]\d{2}[-_.]\d{2}
                      (?:[\s_t-]+\d{2}[.:_-]\d{2}(?:[.:_-]\d{2})?)?
                )$",
            )
            .unwrap()
        });
        if generic.is_match(candidate) || looks_like_isbn(candidate) {
            return None;
        }
    }
    if is_opaque_name(candidate) {
        return None;
    }
    Some(
        stem.replace('_', " ")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" "),
    )
}

impl EbookScanResult {
    pub(super) fn with_filename_isbn(mut self, filename: &Path) -> Self {
        if matches!(self.format.as_str(), "epub" | "pdf") && self.isbn.is_none() {
            self.isbn = self.title.as_deref().and_then(normalize_isbn);
            if self.isbn.is_none() && self.title.as_deref().is_none_or(is_opaque_name) {
                self.isbn = filename
                    .file_stem()
                    .and_then(|stem| stem.to_str())
                    .and_then(|stem| normalize_isbn(without_copy_suffix(stem)));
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
        assert!(titled.with_filename_isbn(filename).isbn.is_none());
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
}
