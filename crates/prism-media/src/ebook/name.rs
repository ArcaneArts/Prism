use std::path::Path;
use std::sync::OnceLock;

use regex::Regex;

use super::{extension, EbookScanResult};
use crate::is_opaque_name;

pub fn ebook_filename_title(filename: &Path) -> Option<String> {
    static COPY_SUFFIX: OnceLock<Regex> = OnceLock::new();
    static GENERIC: OnceLock<Regex> = OnceLock::new();
    let stem = filename.file_stem()?.to_string_lossy();
    let mut candidate = stem.trim();
    if matches!(extension(filename).as_str(), "epub" | "pdf") {
        let copy = COPY_SUFFIX.get_or_init(|| Regex::new(r"(?:\s*\(\d{1,3}\))+$").unwrap());
        if let Some(suffix) = copy.find(candidate) {
            candidate = &candidate[..suffix.start()];
        }
        let generic = GENERIC.get_or_init(|| {
            Regex::new(
                r"(?ix)^(?: (?:e[-_\s]?)?book
                    | scan[\s_-]*\d{4}[-_.]\d{2}[-_.]\d{2}
                      (?:[\s_t-]+\d{2}[.:_-]\d{2}(?:[.:_-]\d{2})?)?
                )$",
            )
            .unwrap()
        });
        if generic.is_match(candidate) {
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
    pub fn catalog_title(&self, filename: &Path) -> (String, bool) {
        let title = self
            .title
            .as_deref()
            .map(str::trim)
            .filter(|title| !is_opaque_name(title))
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
