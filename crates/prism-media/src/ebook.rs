use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::path::Path;

use prism_core::{PrismError, Result};
use prism_protocol::TocEntryDto;
use quick_xml::events::Event;
use quick_xml::Reader;
use zip::ZipArchive;

use crate::audio::parse_opf_metadata;

mod name;
pub use name::ebook_filename_title;

#[derive(Debug, Clone, Default)]
pub struct EbookScanResult {
    pub format: String,
    pub title: Option<String>,
    pub author: Option<String>,
    pub series_name: Option<String>,
    pub series_index: Option<f32>,
    pub publisher: Option<String>,
    pub isbn: Option<String>,
    pub language: Option<String>,
    pub description: Option<String>,
    pub page_count: Option<i32>,
    pub spine_count: Option<i32>,
    pub has_drm: bool,
    pub toc: Vec<TocEntryDto>,
    pub cover: Option<(String, Vec<u8>)>,
    /// Comics: `zip`, `rar` or `7z` (from the file's magic bytes, not its extension).
    pub archive_format: Option<String>,
    /// Comics: `ltr` or `rtl` (ComicInfo `Manga=YesAndRightToLeft`).
    pub reading_direction: Option<String>,
    /// Comics: pages in reading order.
    pub comic_pages: Option<Vec<crate::comic::ComicPage>>,
}

/// Dispatches EPUB or PDF pure-Rust scanning based on file extension.
pub fn scan_ebook_file(path: &Path) -> Result<EbookScanResult> {
    scan_ebook_file_as(path, path)
}

fn extension(filename: &Path) -> String {
    filename
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
}

pub fn scan_ebook_name(filename: &Path) -> EbookScanResult {
    let format = extension(filename);
    let metadata = if crate::comic::is_comic_extension(&format) {
        crate::comic::comic_metadata(filename, &Default::default())
    } else {
        EbookScanResult::default()
    };
    EbookScanResult { format, ..metadata }
}

pub fn scan_ebook_file_as(path: &Path, filename: &Path) -> Result<EbookScanResult> {
    match extension(filename).as_str() {
        "epub" => scan_epub_file(path),
        "pdf" => scan_pdf_file(path),
        ext if crate::comic::is_comic_extension(ext) => {
            crate::comic::scan_comic_file_as(path, filename)
        }
        other => Err(PrismError::BadRequest(format!(
            "unsupported ebook extension: {other}"
        ))),
    }
}

/// Pure-Rust EPUB 2/3 scanner using `zip` + `quick-xml`.
/// Extracts OPF metadata, spine count, NCX/NAV table of contents, cover image bytes, and DRM status.
pub fn scan_epub_file(path: &Path) -> Result<EbookScanResult> {
    let file = File::open(path).map_err(|e| {
        PrismError::Internal(format!("failed to open epub {}: {e}", path.display()))
    })?;
    let mut archive = ZipArchive::new(file)
        .map_err(|e| PrismError::Internal(format!("invalid epub zip archive: {e}")))?;

    let has_drm = detect_epub_drm(&mut archive);

    let container_xml = read_zip_string(&mut archive, "META-INF/container.xml")
        .ok_or_else(|| PrismError::Internal("EPUB missing META-INF/container.xml".into()))?;
    let opf_path = extract_rootfile_path(&container_xml).ok_or_else(|| {
        PrismError::Internal("EPUB container.xml missing rootfile full-path".into())
    })?;
    let opf_dir = Path::new(&opf_path)
        .parent()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default();

    let opf_xml = read_zip_string(&mut archive, &opf_path)
        .ok_or_else(|| PrismError::Internal(format!("EPUB missing OPF at {opf_path}")))?;

    let parsed = parse_epub_opf(&opf_xml);

    // Extract cover image bytes if declared in manifest
    let cover = parsed.cover_href.as_ref().and_then(|href| {
        let full = join_zip_path(&opf_dir, href);
        let bytes = read_zip_bytes(&mut archive, &full)?;
        let mime = parsed
            .cover_mime
            .clone()
            .unwrap_or_else(|| guess_image_mime(&full).to_string());
        Some((mime, bytes))
    });

    // Extract TOC from EPUB 3 nav.xhtml or EPUB 2 toc.ncx
    let mut toc = Vec::new();
    if let Some(ref nav_href) = parsed.nav_href {
        let full = join_zip_path(&opf_dir, nav_href);
        if let Some(nav_xml) = read_zip_string(&mut archive, &full) {
            toc = parse_epub3_nav_toc(&nav_xml);
        }
    }
    if toc.is_empty() {
        if let Some(ref ncx_href) = parsed.ncx_href {
            let full = join_zip_path(&opf_dir, ncx_href);
            if let Some(ncx_xml) = read_zip_string(&mut archive, &full) {
                toc = parse_epub2_ncx_toc(&ncx_xml);
            }
        }
    }

    let mut result = EbookScanResult {
        format: "epub".into(),
        title: parsed.title,
        author: parsed.author,
        series_name: parsed.series_name,
        series_index: parsed.series_index,
        publisher: parsed.publisher,
        isbn: parsed.isbn,
        language: parsed.language,
        description: parsed.description,
        page_count: None,
        spine_count: Some(parsed.spine_count as i32),
        has_drm,
        toc,
        cover,
        ..Default::default()
    };

    merge_calibre_opf_sidecar(path, &mut result);
    Ok(result)
}

/// Pure-Rust PDF scanner using `lopdf`: extracts title, author, page count, outline/TOC, and DRM encryption flag.
pub fn scan_pdf_file(path: &Path) -> Result<EbookScanResult> {
    let doc = lopdf::Document::load(path).map_err(|e| {
        PrismError::Internal(format!("failed to parse pdf {}: {e}", path.display()))
    })?;

    let has_drm = doc.is_encrypted();
    let pages = doc.get_pages();
    let page_count = Some(pages.len() as i32);

    let mut author = None;
    let mut description = None;

    if let Ok(info_ref) = doc.trailer.get(b"Info") {
        let info_dict = match info_ref {
            lopdf::Object::Reference(id) => doc.get_dictionary(*id).ok(),
            lopdf::Object::Dictionary(d) => Some(d),
            _ => None,
        };
        if let Some(dict) = info_dict {
            author = extract_pdf_text(dict, b"Author");
            description = extract_pdf_text(dict, b"Subject");
        }
    }

    let toc = extract_pdf_outlines(&doc);
    // The Info title only when it is a real one; otherwise XMP, the page-1 heading or the outline.
    let title = crate::pdf_title::pdf_title(&doc, toc.first().map(|t| t.title.as_str()));

    let mut result = EbookScanResult {
        format: "pdf".into(),
        title,
        author,
        series_name: None,
        series_index: None,
        publisher: None,
        isbn: None,
        language: None,
        description,
        page_count,
        spine_count: None,
        has_drm,
        toc,
        cover: None,
        ..Default::default()
    };

    merge_calibre_opf_sidecar(path, &mut result);
    Ok(result)
}

fn merge_calibre_opf_sidecar(ebook_path: &Path, result: &mut EbookScanResult) {
    let Some(dir) = ebook_path.parent() else {
        return;
    };
    let candidate = dir.join("metadata.opf");
    if candidate.is_file() {
        if let Ok(xml) = std::fs::read_to_string(&candidate) {
            if let Some(meta) = parse_opf_metadata(&xml) {
                if result.title.is_none() {
                    result.title = meta.title;
                }
                if result.author.is_none() {
                    result.author = meta.author;
                }
                if result.publisher.is_none() {
                    result.publisher = meta.publisher;
                }
                if result.isbn.is_none() {
                    result.isbn = meta.isbn;
                }
                if result.description.is_none() {
                    result.description = meta.description;
                }
            }
        }
    }
}

fn extract_pdf_text(dict: &lopdf::Dictionary, key: &[u8]) -> Option<String> {
    crate::pdf_title::text_value(dict.get(key).ok()?)
}

fn extract_pdf_outlines(doc: &lopdf::Document) -> Vec<TocEntryDto> {
    let mut out = Vec::new();
    let Ok(catalog) = doc.catalog() else {
        return out;
    };
    let Ok(outlines_ref) = catalog.get(b"Outlines") else {
        return out;
    };
    let outlines_dict = match outlines_ref {
        lopdf::Object::Reference(id) => doc.get_dictionary(*id).ok(),
        lopdf::Object::Dictionary(d) => Some(d),
        _ => None,
    };
    let Some(root) = outlines_dict else {
        return out;
    };
    let mut cursor = root.get(b"First").ok().and_then(|o| o.as_reference().ok());
    let mut safety = 0usize;
    while let Some(id) = cursor {
        safety += 1;
        if safety > 256 {
            break;
        }
        let Ok(node) = doc.get_dictionary(id) else {
            break;
        };
        if let Some(title) = extract_pdf_text(node, b"Title") {
            out.push(TocEntryDto {
                title,
                href: None,
                page_number: None,
                level: 0,
            });
        }
        cursor = node.get(b"Next").ok().and_then(|o| o.as_reference().ok());
    }
    out
}

fn detect_epub_drm(archive: &mut ZipArchive<File>) -> bool {
    if read_zip_string(archive, "META-INF/rights.xml").is_some()
        || read_zip_string(archive, "META-INF/license.lcpl").is_some()
    {
        return true;
    }
    if let Some(enc_xml) = read_zip_string(archive, "META-INF/encryption.xml") {
        let lower = enc_xml.to_ascii_lowercase();
        let has_xmlenc = lower.contains("xmlenc#aes") || lower.contains("xmlenc#rsa");
        let only_font_obfuscation = !has_xmlenc
            && (lower.contains("idpf.org/2008/embedding")
                || lower.contains("ns.adobe.com/pdf/enc#rc"));
        if has_xmlenc || !only_font_obfuscation {
            return true;
        }
    }
    false
}

fn read_zip_bytes(archive: &mut ZipArchive<File>, name: &str) -> Option<Vec<u8>> {
    let mut entry = archive.by_name(name).ok()?;
    let mut buf = Vec::new();
    entry.read_to_end(&mut buf).ok()?;
    Some(buf)
}

fn read_zip_string(archive: &mut ZipArchive<File>, name: &str) -> Option<String> {
    let bytes = read_zip_bytes(archive, name)?;
    String::from_utf8(bytes).ok()
}

fn join_zip_path(dir: &str, href: &str) -> String {
    let clean_href = href.trim_start_matches('/');
    if dir.is_empty() {
        clean_href.to_string()
    } else {
        format!("{}/{}", dir.trim_end_matches('/'), clean_href)
    }
}

fn guess_image_mime(path: &str) -> &'static str {
    let lower = path.to_ascii_lowercase();
    if lower.ends_with(".png") {
        "image/png"
    } else if lower.ends_with(".webp") {
        "image/webp"
    } else {
        "image/jpeg"
    }
}

fn extract_rootfile_path(container_xml: &str) -> Option<String> {
    let mut reader = Reader::from_str(container_xml);
    loop {
        match reader.read_event() {
            Ok(Event::Start(ref e)) | Ok(Event::Empty(ref e)) => {
                if e.local_name().as_ref().eq_ignore_ascii_case(b"rootfile") {
                    for attr in e.attributes().flatten() {
                        if attr.key.as_ref().eq_ignore_ascii_case(b"full-path") {
                            return Some(String::from_utf8_lossy(&attr.value).to_string());
                        }
                    }
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    None
}

#[derive(Default)]
struct ParsedOpf {
    title: Option<String>,
    author: Option<String>,
    series_name: Option<String>,
    series_index: Option<f32>,
    publisher: Option<String>,
    isbn: Option<String>,
    language: Option<String>,
    description: Option<String>,
    spine_count: usize,
    cover_href: Option<String>,
    cover_mime: Option<String>,
    nav_href: Option<String>,
    ncx_href: Option<String>,
}

fn parse_epub_opf(xml: &str) -> ParsedOpf {
    let mut out = ParsedOpf::default();
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);

    let mut current_tag = String::new();
    let mut cover_id_meta: Option<String> = None;
    let mut manifest: HashMap<String, (String, String)> = HashMap::new();

    loop {
        match reader.read_event() {
            Ok(Event::Start(ref e)) | Ok(Event::Empty(ref e)) => {
                let name = String::from_utf8_lossy(e.local_name().as_ref()).to_ascii_lowercase();
                match name.as_str() {
                    "meta" => {
                        let mut attr_name = None;
                        let mut attr_content = None;
                        for attr in e.attributes().flatten() {
                            let k = String::from_utf8_lossy(attr.key.as_ref()).to_ascii_lowercase();
                            let v = String::from_utf8_lossy(&attr.value).to_string();
                            if k == "name" {
                                attr_name = Some(v);
                            } else if k == "content" {
                                attr_content = Some(v);
                            }
                        }
                        if let (Some(n), Some(c)) = (attr_name, attr_content) {
                            match n.to_ascii_lowercase().as_str() {
                                "cover" => cover_id_meta = Some(c),
                                "calibre:series" => out.series_name = Some(c),
                                "calibre:series_index" => {
                                    out.series_index = c.parse::<f32>().ok();
                                }
                                _ => {}
                            }
                        }
                    }
                    "item" => {
                        let mut id = None;
                        let mut href = None;
                        let mut media_type = None;
                        let mut props = None;
                        for attr in e.attributes().flatten() {
                            let k = String::from_utf8_lossy(attr.key.as_ref()).to_ascii_lowercase();
                            let v = String::from_utf8_lossy(&attr.value).to_string();
                            match k.as_str() {
                                "id" => id = Some(v),
                                "href" => href = Some(v),
                                "media-type" => media_type = Some(v),
                                "properties" => props = Some(v),
                                _ => {}
                            }
                        }
                        if let (Some(id_s), Some(href_s)) = (id, href) {
                            let mt = media_type.unwrap_or_default();
                            if let Some(ref p) = props {
                                let pl = p.to_ascii_lowercase();
                                if pl.split_whitespace().any(|tok| tok == "cover-image") {
                                    out.cover_href = Some(href_s.clone());
                                    out.cover_mime = Some(mt.clone());
                                }
                                if pl.split_whitespace().any(|tok| tok == "nav") {
                                    out.nav_href = Some(href_s.clone());
                                }
                            }
                            if mt == "application/x-dtbncx+xml" {
                                out.ncx_href = Some(href_s.clone());
                            }
                            manifest.insert(id_s, (href_s, mt));
                        }
                    }
                    "itemref" => {
                        out.spine_count += 1;
                    }
                    _ => current_tag = name,
                }
            }
            Ok(Event::Text(ref e)) => {
                let text = e
                    .unescape()
                    .map(|c| c.trim().to_string())
                    .unwrap_or_default();
                if text.is_empty() {
                    continue;
                }
                match current_tag.as_str() {
                    "title" if out.title.is_none() => out.title = Some(text),
                    "creator" if out.author.is_none() => out.author = Some(text),
                    "publisher" if out.publisher.is_none() => out.publisher = Some(text),
                    "language" if out.language.is_none() => out.language = Some(text),
                    "description" if out.description.is_none() => out.description = Some(text),
                    "identifier" if out.isbn.is_none() => {
                        let digits: String = text
                            .chars()
                            .filter(|c| c.is_ascii_digit() || *c == 'X')
                            .collect();
                        if digits.len() == 10 || digits.len() == 13 {
                            out.isbn = Some(digits);
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::End(_)) => current_tag.clear(),
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }

    if out.cover_href.is_none() {
        if let Some(cid) = cover_id_meta {
            if let Some((href, mt)) = manifest.get(&cid) {
                out.cover_href = Some(href.clone());
                out.cover_mime = Some(mt.clone());
            }
        }
    }
    out
}

fn parse_epub3_nav_toc(nav_xml: &str) -> Vec<TocEntryDto> {
    let mut reader = Reader::from_str(nav_xml);
    reader.config_mut().trim_text(true);
    let mut in_toc_nav = false;
    let mut ol_depth: i32 = 0;
    let mut current_href: Option<String> = None;
    let mut out = Vec::new();

    loop {
        match reader.read_event() {
            Ok(Event::Start(ref e)) => {
                let name = String::from_utf8_lossy(e.local_name().as_ref()).to_ascii_lowercase();
                if name == "nav" {
                    for attr in e.attributes().flatten() {
                        let v = String::from_utf8_lossy(&attr.value).to_ascii_lowercase();
                        if v.contains("toc") {
                            in_toc_nav = true;
                        }
                    }
                } else if in_toc_nav && name == "ol" {
                    ol_depth += 1;
                } else if in_toc_nav && name == "a" {
                    for attr in e.attributes().flatten() {
                        if attr.key.as_ref().eq_ignore_ascii_case(b"href") {
                            current_href = Some(String::from_utf8_lossy(&attr.value).to_string());
                        }
                    }
                }
            }
            Ok(Event::Text(ref e)) => {
                if in_toc_nav {
                    if let Some(href) = current_href.take() {
                        let title = e
                            .unescape()
                            .map(|c| c.trim().to_string())
                            .unwrap_or_default();
                        if !title.is_empty() {
                            out.push(TocEntryDto {
                                title,
                                href: Some(href),
                                page_number: None,
                                level: (ol_depth - 1).max(0),
                            });
                        }
                    }
                }
            }
            Ok(Event::End(ref e)) => {
                let name = String::from_utf8_lossy(e.local_name().as_ref()).to_ascii_lowercase();
                if name == "nav" {
                    in_toc_nav = false;
                } else if in_toc_nav && name == "ol" {
                    ol_depth = (ol_depth - 1).max(0);
                } else if name == "a" {
                    current_href = None;
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    out
}

fn parse_epub2_ncx_toc(ncx_xml: &str) -> Vec<TocEntryDto> {
    let mut reader = Reader::from_str(ncx_xml);
    reader.config_mut().trim_text(true);
    let mut in_text = false;
    let mut pending_title: Option<String> = None;
    let mut out = Vec::new();

    loop {
        match reader.read_event() {
            Ok(Event::Start(ref e)) | Ok(Event::Empty(ref e)) => {
                let name = String::from_utf8_lossy(e.local_name().as_ref()).to_ascii_lowercase();
                if name == "text" {
                    in_text = true;
                } else if name == "content" {
                    if let Some(title) = pending_title.take() {
                        let href = e.attributes().flatten().find_map(|a| {
                            if a.key.as_ref().eq_ignore_ascii_case(b"src") {
                                Some(String::from_utf8_lossy(&a.value).to_string())
                            } else {
                                None
                            }
                        });
                        out.push(TocEntryDto {
                            title,
                            href,
                            page_number: None,
                            level: 0,
                        });
                    }
                }
            }
            Ok(Event::Text(ref e)) => {
                if in_text {
                    let t = e
                        .unescape()
                        .map(|c| c.trim().to_string())
                        .unwrap_or_default();
                    if !t.is_empty() {
                        pending_title = Some(t);
                    }
                }
            }
            Ok(Event::End(ref e)) => {
                if e.local_name().as_ref().eq_ignore_ascii_case(b"text") {
                    in_text = false;
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    out
}
