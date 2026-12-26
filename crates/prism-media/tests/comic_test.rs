//! Comic archives from `tests/fixtures/generate_comic_fixtures.py`: a CBZ, a real RAR5 CBR, a
//! zip named `.cbr`, and a CB7 written here.

use std::path::{Path, PathBuf};
use std::process::Command;

use prism_media::comic::{cbz_size, read_entry, scan_comic, sniff_file, write_cbz, ArchiveFormat};
use prism_media::ebook::scan_ebook_name;
use prism_media::scan_ebook_file;

fn fixtures() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let script = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/generate_comic_fixtures.py");
    let ok = Command::new("python3")
        .arg(&script)
        .arg(dir.path())
        .status()
        .unwrap()
        .success();
    assert!(ok, "fixture script failed");
    let p = dir.path().to_path_buf();
    (dir, p)
}

#[test]
fn cbz_pages_in_natural_order_with_comic_info() {
    let (_d, dir) = fixtures();
    let path = dir.join("Starfall Rangers 001.cbz");
    assert_eq!(sniff_file(&path).unwrap(), ArchiveFormat::Zip);
    let scan = scan_ebook_file(&path).unwrap();
    assert_eq!(scan.format, "cbz");
    assert_eq!(scan.archive_format.as_deref(), Some("zip"));
    assert_eq!(scan.reading_direction.as_deref(), Some("ltr"));
    assert_eq!(
        scan.title.as_deref(),
        Some("Starfall Rangers #1: First Light")
    );
    assert_eq!(scan.author.as_deref(), Some("Ada Vance"));
    assert_eq!(scan.series_name.as_deref(), Some("Starfall Rangers"));
    assert_eq!(scan.series_index, Some(1.0));
    assert_eq!(scan.page_count, Some(11));
    let pages = scan.comic_pages.unwrap();
    let names: Vec<&str> = pages.iter().map(|p| p.name.as_str()).collect();
    let want: Vec<String> = (1..=11).map(|i| format!("page{i}.png")).collect();
    assert_eq!(names, want, "natural order, resource fork skipped");
    let doubles: Vec<usize> = pages
        .iter()
        .enumerate()
        .filter(|(_, p)| p.double_page)
        .map(|(i, _)| i)
        .collect();
    assert_eq!(doubles, vec![5]);
    // The cover is the ComicInfo front cover (page 1), byte for byte.
    let (mime, cover) = scan.cover.unwrap();
    assert_eq!(mime, "image/png");
    assert_eq!(
        cover,
        read_entry(&path, ArchiveFormat::Zip, "page1.png").unwrap()
    );
}

fn check_offline_archive(path: &Path) {
    let scan = scan_comic(path).unwrap();
    let pages = scan.stored_pages();
    let copy = path.with_extension("cbz");
    let make_copy = || {
        write_cbz(&copy, &pages, |i| {
            read_entry(path, scan.format, &pages[i].name)
        })
        .unwrap();
        std::fs::read(&copy).unwrap()
    };
    let bytes = make_copy();
    assert_eq!(cbz_size(&pages), Some(bytes.len() as u64));
    assert_eq!(make_copy(), bytes);
    assert_eq!(scan_comic(&copy).unwrap().pages, scan.pages);
    for page in &pages {
        let original = read_entry(path, scan.format, &page.name).unwrap();
        assert_eq!(page.size, Some(original.len() as u64));
        assert_eq!(
            read_entry(&copy, ArchiveFormat::Zip, &page.name).unwrap(),
            original
        );
    }
}

#[test]
fn cbr_is_read_with_unrar_and_is_right_to_left() {
    let (_d, dir) = fixtures();
    let path = dir.join("Moon Garden v01.cbr");
    check_offline_archive(&path);
    assert_eq!(sniff_file(&path).unwrap(), ArchiveFormat::Rar);
    let scan = scan_ebook_file(&path).unwrap();
    assert_eq!(scan.format, "cbr");
    assert_eq!(scan.reading_direction.as_deref(), Some("rtl"));
    assert_eq!(scan.title.as_deref(), Some("Moon Garden #1: Seeds"));
    assert_eq!(scan.page_count, Some(6));
    let pages = scan.comic_pages.unwrap();
    assert_eq!(pages[0].name, "mg_1.png");
    let png = read_entry(&path, ArchiveFormat::Rar, "mg_3.png").unwrap();
    assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
    assert!(read_entry(&path, ArchiveFormat::Rar, "nope.png").is_err());
}

#[test]
fn a_zip_named_cbr_opens_as_zip_and_takes_its_name() {
    let (_d, dir) = fixtures();
    let path = dir.join("Starfall Rangers 002.cbr");
    let scan = scan_ebook_file(&path).unwrap();
    assert_eq!(
        scan.format, "cbz",
        "format follows the bytes, not the extension"
    );
    assert_eq!(scan.title.as_deref(), Some("Starfall Rangers #2"));
    assert_eq!(scan.series_name.as_deref(), Some("Starfall Rangers"));
    assert_eq!(scan.series_index, Some(2.0));
    assert_eq!(scan.page_count, Some(4));
    assert_eq!(scan.author, None);
}

#[test]
fn name_only_scan_needs_no_archive() {
    let book = scan_ebook_name(Path::new("Books/Forest 004 (of 6) [Digital].CB7"));
    assert_eq!(book.format, "cb7");
    assert_eq!(book.title.as_deref(), Some("Forest #4"));
    assert_eq!(book.series_name.as_deref(), Some("Forest"));
    assert_eq!(book.series_index, Some(4.0));
    assert!(book.comic_pages.is_none());
    assert!(book.archive_format.is_none());
    assert!(scan_ebook_name(Path::new("Forest 004.pdf"))
        .series_index
        .is_none());
}

#[test]
fn untagged_issues_keep_the_number_before_release_notes() {
    let (_dir, comics) = fixtures();
    let original = comics.join("Starfall Rangers 002.cbr");
    for name in [
        "Northern Lights 007 (2017) (Digital) (Blue-Team).cbr",
        "Northern Lights 07 (of 10).cbr",
        "Northern_Lights_007_[2017].cbr",
        "Northern Lights #007 (Digital).cbr",
    ] {
        let path = comics.join(name);
        std::fs::copy(&original, &path).unwrap();
        let book = scan_ebook_file(&path).unwrap();
        assert_eq!(book.title.as_deref(), Some("Northern Lights #7"), "{name}");
        assert_eq!(book.series_name.as_deref(), Some("Northern Lights"));
        assert_eq!(book.series_index, Some(7.0));
        assert_eq!(book.format, "cbz");
    }
}

#[test]
fn cb7_pages_and_entries() {
    let (_d, dir) = fixtures();
    let src = dir.join("cb7-src");
    std::fs::create_dir_all(&src).unwrap();
    let cbz = dir.join("Starfall Rangers 001.cbz");
    for i in [1, 2, 10] {
        let name = format!("page{i}.png");
        std::fs::write(
            src.join(&name),
            read_entry(&cbz, ArchiveFormat::Zip, &name).unwrap(),
        )
        .unwrap();
    }
    let path = dir.join("Tide Pool 003.cb7");
    sevenz_rust2::compress_to_path(&src, &path).unwrap();
    check_offline_archive(&path);
    assert_eq!(sniff_file(&path).unwrap(), ArchiveFormat::SevenZ);
    let scan = scan_comic(&path).unwrap();
    assert_eq!(scan.pages, ["page1.png", "page2.png", "page10.png"]);
    let ebook = scan_ebook_file(&path).unwrap();
    assert_eq!(ebook.format, "cb7");
    assert_eq!(ebook.title.as_deref(), Some("Tide Pool #3"));
    assert_eq!(
        read_entry(&path, ArchiveFormat::SevenZ, "page10.png").unwrap(),
        std::fs::read(src.join("page10.png")).unwrap()
    );
}
