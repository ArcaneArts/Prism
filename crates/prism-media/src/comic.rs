//! Comic archives: CBZ (zip), CBR (RAR) and CB7 (7z).
//!
//! The real format comes from the file's first bytes, not its extension: many `.cbr` files are
//! zips. Pages are the archive's images in natural order (`page2` before `page10`), skipping
//! macOS resource forks and hidden files. `ComicInfo.xml` (the ComicRack schema) supplies the
//! series, number, title, writer, year and reading direction.
//!
//! RAR support comes from the `unrar` crate, which builds RARLAB's own UnRAR source. Its
//! license allows extracting RAR archives but not creating them, which is all Prism does.

use std::cmp::Ordering;
use std::fs::File;
use std::io::{BufWriter, Read, Write};
use std::path::Path;

use prism_core::{PrismError, Result};
use quick_xml::events::Event;
use quick_xml::Reader;

use crate::ebook::EbookScanResult;

mod name;
pub(crate) use name::comic_metadata;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchiveFormat {
    Zip,
    Rar,
    SevenZ,
}

impl ArchiveFormat {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Zip => "zip",
            Self::Rar => "rar",
            Self::SevenZ => "7z",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "zip" => Some(Self::Zip),
            "rar" => Some(Self::Rar),
            "7z" => Some(Self::SevenZ),
            _ => None,
        }
    }

    /// The ebook format name stored for a comic in this archive.
    pub fn ebook_format(self) -> &'static str {
        match self {
            Self::Zip => "cbz",
            Self::Rar => "cbr",
            Self::SevenZ => "cb7",
        }
    }
}

pub fn is_comic_extension(ext: &str) -> bool {
    matches!(ext.to_ascii_lowercase().as_str(), "cbz" | "cbr" | "cb7")
}

/// The archive format from magic bytes.
pub fn sniff(head: &[u8]) -> Option<ArchiveFormat> {
    if head.starts_with(b"PK\x03\x04") || head.starts_with(b"PK\x05\x06") {
        Some(ArchiveFormat::Zip)
    } else if head.starts_with(b"Rar!\x1a\x07") {
        Some(ArchiveFormat::Rar)
    } else if head.starts_with(b"7z\xbc\xaf\x27\x1c") {
        Some(ArchiveFormat::SevenZ)
    } else {
        None
    }
}

pub fn sniff_file(path: &Path) -> Result<ArchiveFormat> {
    let mut head = [0u8; 8];
    let mut f = File::open(path).map_err(io_err(path))?;
    let n = f.read(&mut head).map_err(io_err(path))?;
    sniff(&head[..n]).ok_or_else(|| {
        PrismError::BadRequest(format!("{} isn't a zip, RAR or 7z archive", path.display()))
    })
}

fn io_err(path: &Path) -> impl Fn(std::io::Error) -> PrismError + '_ {
    move |e| PrismError::Internal(format!("{}: {e}", path.display()))
}

fn is_page(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    if lower.starts_with("__macosx/") || lower.contains("/__macosx/") {
        return false;
    }
    let base = lower.rsplit('/').next().unwrap_or(&lower);
    if base.starts_with('.') {
        return false;
    }
    matches!(
        base.rsplit('.').next(),
        Some("jpg" | "jpeg" | "png" | "webp" | "gif" | "avif" | "bmp")
    )
}

pub fn page_mime(name: &str) -> &'static str {
    match name
        .rsplit('.')
        .next()
        .map(|e| e.to_ascii_lowercase())
        .as_deref()
    {
        Some("png") => "image/png",
        Some("webp") => "image/webp",
        Some("gif") => "image/gif",
        Some("avif") => "image/avif",
        Some("bmp") => "image/bmp",
        _ => "image/jpeg",
    }
}

/// Natural order: digit runs compare as numbers, everything else case-insensitively.
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (mut x, mut y) = (a.as_bytes(), b.as_bytes());
    loop {
        match (x.first(), y.first()) {
            (None, None) => return a.cmp(b),
            (None, _) => return Ordering::Less,
            (_, None) => return Ordering::Greater,
            (Some(c), Some(d)) if c.is_ascii_digit() && d.is_ascii_digit() => {
                let xl = x.iter().take_while(|c| c.is_ascii_digit()).count();
                let yl = y.iter().take_while(|c| c.is_ascii_digit()).count();
                let xs = std::str::from_utf8(&x[..xl])
                    .unwrap()
                    .trim_start_matches('0');
                let ys = std::str::from_utf8(&y[..yl])
                    .unwrap()
                    .trim_start_matches('0');
                let ord = xs.len().cmp(&ys.len()).then_with(|| xs.cmp(ys));
                if ord != Ordering::Equal {
                    return ord;
                }
                x = &x[xl..];
                y = &y[yl..];
            }
            (Some(c), Some(d)) => {
                let ord = c.to_ascii_lowercase().cmp(&d.to_ascii_lowercase());
                if ord != Ordering::Equal {
                    return ord;
                }
                x = &x[1..];
                y = &y[1..];
            }
        }
    }
}

/// Every file in the archive with its unpacked size.
fn list_entries(path: &Path, format: ArchiveFormat) -> Result<Vec<(String, u64)>> {
    match format {
        ArchiveFormat::Zip => {
            let mut z = zip::ZipArchive::new(File::open(path).map_err(io_err(path))?)
                .map_err(|e| PrismError::Internal(format!("invalid zip: {e}")))?;
            let mut out = Vec::new();
            for index in 0..z.len() {
                // Raw: the directory alone, also of an entry with an unknown method or a password.
                let entry = z
                    .by_index_raw(index)
                    .map_err(|e| PrismError::Internal(format!("invalid zip: {e}")))?;
                if !entry.name().ends_with('/') {
                    out.push((entry.name().to_string(), entry.size()));
                }
            }
            Ok(out)
        }
        ArchiveFormat::Rar => {
            let listing = unrar::Archive::new(path)
                .open_for_listing()
                .map_err(|e| PrismError::Internal(format!("invalid RAR: {e}")))?;
            let mut out = Vec::new();
            for h in listing {
                let h = h.map_err(|e| PrismError::Internal(format!("invalid RAR: {e}")))?;
                if h.is_file() {
                    let name = h.filename.to_string_lossy().replace('\\', "/");
                    out.push((name, h.unpacked_size));
                }
            }
            Ok(out)
        }
        ArchiveFormat::SevenZ => {
            let r = sevenz_rust2::ArchiveReader::open(path, sevenz_rust2::Password::empty())
                .map_err(|e| PrismError::Internal(format!("invalid 7z: {e}")))?;
            Ok(r.archive()
                .files
                .iter()
                .filter(|e| !e.is_directory())
                .map(|e| (e.name().to_string(), e.size()))
                .collect())
        }
    }
}

/// Reads one entry's bytes.
pub fn read_entry(path: &Path, format: ArchiveFormat, name: &str) -> Result<Vec<u8>> {
    let missing = || PrismError::NotFound(format!("{name} isn't in the archive"));
    match format {
        ArchiveFormat::Zip => {
            let mut z = zip::ZipArchive::new(File::open(path).map_err(io_err(path))?)
                .map_err(|e| PrismError::Internal(format!("invalid zip: {e}")))?;
            let mut f = z.by_name(name).map_err(|_| missing())?;
            let mut buf = Vec::with_capacity(f.size() as usize);
            f.read_to_end(&mut buf)
                .map_err(|e| PrismError::Internal(format!("zip read failed: {e}")))?;
            Ok(buf)
        }
        ArchiveFormat::Rar => {
            let mut archive = unrar::Archive::new(path)
                .open_for_processing()
                .map_err(|e| PrismError::Internal(format!("invalid RAR: {e}")))?;
            while let Some(header) = archive
                .read_header()
                .map_err(|e| PrismError::Internal(format!("invalid RAR: {e}")))?
            {
                let entry = header.entry().filename.to_string_lossy().replace('\\', "/");
                if entry == name {
                    let (data, _) = header
                        .read()
                        .map_err(|e| PrismError::Internal(format!("RAR read failed: {e}")))?;
                    return Ok(data);
                }
                archive = header
                    .skip()
                    .map_err(|e| PrismError::Internal(format!("RAR read failed: {e}")))?;
            }
            Err(missing())
        }
        ArchiveFormat::SevenZ => {
            let mut r = sevenz_rust2::ArchiveReader::open(path, sevenz_rust2::Password::empty())
                .map_err(|e| PrismError::Internal(format!("invalid 7z: {e}")))?;
            r.read_file(name).map_err(|_| missing())
        }
    }
}

/// Extracts the named entries in one pass where the format allows it (RAR is read front to back
/// once instead of once per page), handing each to `sink` with its index in `names`.
pub fn extract_entries(
    path: &Path,
    format: ArchiveFormat,
    names: &[String],
    mut sink: impl FnMut(usize, Vec<u8>) -> Result<()>,
) -> Result<()> {
    match format {
        ArchiveFormat::Rar => {
            let index: std::collections::HashMap<&str, usize> = names
                .iter()
                .enumerate()
                .map(|(i, n)| (n.as_str(), i))
                .collect();
            let mut archive = unrar::Archive::new(path)
                .open_for_processing()
                .map_err(|e| PrismError::Internal(format!("invalid RAR: {e}")))?;
            while let Some(header) = archive
                .read_header()
                .map_err(|e| PrismError::Internal(format!("invalid RAR: {e}")))?
            {
                let entry = header.entry().filename.to_string_lossy().replace('\\', "/");
                archive = match index.get(entry.as_str()) {
                    Some(&i) => {
                        let (data, next) = header
                            .read()
                            .map_err(|e| PrismError::Internal(format!("RAR read failed: {e}")))?;
                        sink(i, data)?;
                        next
                    }
                    None => header
                        .skip()
                        .map_err(|e| PrismError::Internal(format!("RAR read failed: {e}")))?,
                };
            }
            Ok(())
        }
        _ => {
            for (i, n) in names.iter().enumerate() {
                sink(i, read_entry(path, format, n)?)?;
            }
            Ok(())
        }
    }
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct ComicInfo {
    pub title: Option<String>,
    pub series: Option<String>,
    pub number: Option<String>,
    pub volume: Option<String>,
    pub writer: Option<String>,
    pub publisher: Option<String>,
    pub year: Option<i32>,
    pub summary: Option<String>,
    pub language: Option<String>,
    pub right_to_left: bool,
    /// Page index ComicInfo marks as `FrontCover`.
    pub front_cover: Option<usize>,
    /// Pages ComicInfo marks `DoublePage="true"`: shown alone in spread view.
    pub double_pages: Vec<usize>,
}

/// One page of a comic, as stored in `ebook_details.comic_pages`.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ComicPage {
    /// Entry name inside the archive.
    pub name: String,
    #[serde(default)]
    pub double_page: bool,
    /// Unpacked bytes. Missing on comics scanned before downloads needed it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
}

const ZIP_LOCAL: u64 = 30;
const ZIP_DIRECTORY: u64 = 46;
const ZIP_END: u64 = 22;

/// A stored ZIP has two headers per page. For old scans and ZIP64, measure the actual archive
/// instead: the extra records in ZIP64 vary with entry sizes and offsets.
pub fn cbz_size(pages: &[ComicPage]) -> Option<u64> {
    if pages.len() >= u16::MAX as usize {
        return None;
    }
    let size = pages.iter().try_fold(ZIP_END, |sum, page| {
        let headers = ZIP_LOCAL + ZIP_DIRECTORY + 2 * u16::try_from(page.name.len()).ok()? as u64;
        sum.checked_add(headers)?.checked_add(page.size?)
    })?;
    (size < u32::MAX as u64).then_some(size)
}

/// Packs pages into a plain zip, uncompressed and always the same for the same pages.
pub fn write_cbz(
    path: &Path,
    pages: &[ComicPage],
    mut read: impl FnMut(usize) -> Result<Vec<u8>>,
) -> Result<()> {
    let failed = |e: zip::result::ZipError| PrismError::Storage(format!("write CBZ: {e}"));
    let mut zip = zip::ZipWriter::new(BufWriter::new(File::create(path).map_err(io_err(path))?));
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Stored)
        .last_modified_time(zip::DateTime::default());
    for (index, page) in pages.iter().enumerate() {
        let bytes = read(index)?;
        if page.size.is_some_and(|size| size != bytes.len() as u64) {
            return Err(PrismError::Conflict(
                "Comic changed. Scan its library again.".into(),
            ));
        }
        zip.start_file(
            page.name.as_str(),
            options.large_file(bytes.len() >= u32::MAX as usize),
        )
        .map_err(failed)?;
        zip.write_all(&bytes).map_err(io_err(path))?;
    }
    let mut out = zip.finish().map_err(failed)?;
    out.flush().map_err(io_err(path))
}

pub fn parse_comic_info(xml: &str) -> ComicInfo {
    let mut info = ComicInfo::default();
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);
    let mut current: Option<String> = None;
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                current = Some(String::from_utf8_lossy(e.local_name().as_ref()).to_string())
            }
            Ok(Event::Empty(e)) => {
                if e.local_name().as_ref() == b"Page" {
                    let mut image = None;
                    let mut cover = false;
                    let mut double = false;
                    for a in e.attributes().flatten() {
                        let v = a
                            .unescape_value()
                            .map(|v| v.to_string())
                            .unwrap_or_default();
                        match a.key.local_name().as_ref() {
                            b"Image" => image = v.parse::<usize>().ok(),
                            b"Type" => cover = v.eq_ignore_ascii_case("FrontCover"),
                            b"DoublePage" => double = v.eq_ignore_ascii_case("true"),
                            _ => {}
                        }
                    }
                    if cover && info.front_cover.is_none() {
                        info.front_cover = image;
                    }
                    if let (true, Some(i)) = (double, image) {
                        info.double_pages.push(i);
                    }
                }
            }
            Ok(Event::Text(t)) => {
                let text = t
                    .unescape()
                    .map(|s| s.trim().to_string())
                    .unwrap_or_default();
                if text.is_empty() {
                    continue;
                }
                match current.as_deref() {
                    Some("Title") => info.title = Some(text),
                    Some("Series") => info.series = Some(text),
                    Some("Number") => info.number = Some(text),
                    Some("Volume") => info.volume = Some(text),
                    Some("Writer") => info.writer = Some(text),
                    Some("Publisher") => info.publisher = Some(text),
                    Some("Year") => info.year = text.parse().ok(),
                    Some("Summary") => info.summary = Some(text),
                    Some("LanguageISO") => info.language = Some(text),
                    Some("Manga") => {
                        info.right_to_left = text.eq_ignore_ascii_case("YesAndRightToLeft")
                    }
                    _ => {}
                }
            }
            Ok(Event::End(_)) => current = None,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    info
}

#[derive(Debug, Clone)]
pub struct ComicScan {
    pub format: ArchiveFormat,
    pub pages: Vec<String>,
    /// The unpacked size of each page.
    pub sizes: Vec<u64>,
    pub info: ComicInfo,
}

impl ComicScan {
    /// The pages as stored in `ebook_details.comic_pages`.
    pub fn stored_pages(&self) -> Vec<ComicPage> {
        self.pages
            .iter()
            .zip(&self.sizes)
            .enumerate()
            .map(|(i, (name, size))| ComicPage {
                name: name.clone(),
                double_page: self.info.double_pages.contains(&i),
                size: Some(*size),
            })
            .collect()
    }
}

/// Lists pages and reads ComicInfo. Doesn't decode images.
pub fn scan_comic(path: &Path) -> Result<ComicScan> {
    let format = sniff_file(path)?;
    let entries = list_entries(path, format)?;
    let info = entries
        .iter()
        .map(|(name, _)| name)
        .find(|n| {
            n.rsplit('/')
                .next()
                .is_some_and(|b| b.eq_ignore_ascii_case("ComicInfo.xml"))
        })
        .and_then(|n| read_entry(path, format, n).ok())
        .map(|b| parse_comic_info(&String::from_utf8_lossy(&b)))
        .unwrap_or_default();
    let mut pages: Vec<_> = entries.into_iter().filter(|(n, _)| is_page(n)).collect();
    pages.sort_by(|(a, _), (b, _)| natural_cmp(a, b));
    let (pages, sizes) = pages.into_iter().unzip();
    Ok(ComicScan {
        format,
        pages,
        sizes,
        info,
    })
}

/// A comic as an ebook: metadata, page list and cover (the ComicInfo front cover, else page 1).
pub fn scan_comic_file(path: &Path) -> Result<EbookScanResult> {
    scan_comic_file_as(path, path)
}

pub(crate) fn scan_comic_file_as(path: &Path, filename: &Path) -> Result<EbookScanResult> {
    let scan = scan_comic(path)?;
    if scan.pages.is_empty() {
        return Err(PrismError::BadRequest(format!(
            "{} has no images",
            path.display()
        )));
    }
    let cover_page = scan
        .info
        .front_cover
        .filter(|i| *i < scan.pages.len())
        .unwrap_or(0);
    let cover = read_entry(path, scan.format, &scan.pages[cover_page])
        .ok()
        .map(|b| (page_mime(&scan.pages[cover_page]).to_string(), b));
    Ok(EbookScanResult {
        format: scan.format.ebook_format().to_string(),
        author: scan.info.writer.clone(),
        publisher: scan.info.publisher.clone(),
        language: scan.info.language.clone(),
        description: scan.info.summary.clone(),
        page_count: Some(scan.pages.len() as i32),
        cover,
        archive_format: Some(scan.format.as_str().to_string()),
        reading_direction: Some(
            if scan.info.right_to_left {
                "rtl"
            } else {
                "ltr"
            }
            .to_string(),
        ),
        comic_pages: Some(scan.stored_pages()),
        ..comic_metadata(filename, &scan.info)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn natural_order() {
        let mut v = vec![
            "page10.png",
            "page2.png",
            "Page1.png",
            "page02b.png",
            "a/page3.png",
        ];
        v.sort_by(|a, b| natural_cmp(a, b));
        // Whole paths compare, so a folder's pages stay together (chapter folders sort as names).
        assert_eq!(
            v,
            [
                "a/page3.png",
                "Page1.png",
                "page2.png",
                "page02b.png",
                "page10.png"
            ]
        );
    }

    #[test]
    fn sniffs_by_magic() {
        assert_eq!(sniff(b"PK\x03\x04rest"), Some(ArchiveFormat::Zip));
        assert_eq!(sniff(b"Rar!\x1a\x07\x01\x00"), Some(ArchiveFormat::Rar));
        assert_eq!(
            sniff(b"7z\xbc\xaf\x27\x1c\x00"),
            Some(ArchiveFormat::SevenZ)
        );
        assert_eq!(sniff(b"%PDF-1.4"), None);
    }

    #[test]
    fn comic_info() {
        let i = parse_comic_info(
            r#"<ComicInfo><Title>Seeds</Title><Series>Moon Garden</Series><Number>1</Number>
            <Writer>Rin Aoki</Writer><Year>2019</Year><Manga>YesAndRightToLeft</Manga>
            <Pages><Page Image="0" Type="FrontCover"/><Page Image="1" DoublePage="true"/></Pages></ComicInfo>"#,
        );
        assert_eq!(i.title.as_deref(), Some("Seeds"));
        assert_eq!(i.series.as_deref(), Some("Moon Garden"));
        assert_eq!(i.year, Some(2019));
        assert!(i.right_to_left);
        assert_eq!(i.front_cover, Some(0));
        assert_eq!(i.double_pages, vec![1]);
        assert!(!is_page("__MACOSX/._page1.png"));
        assert!(!is_page("dir/.hidden.jpg"));
        assert!(is_page("dir/Page 1.JPG"));
    }
}
