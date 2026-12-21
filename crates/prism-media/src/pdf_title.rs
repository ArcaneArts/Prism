//! A PDF's title, from the places a real one can be found, never from an opaque export id.
//!
//! Order: the Info dictionary's `Title`, the XMP `dc:title`, the largest heading on page 1, then
//! the first outline entry. Any candidate that looks like an id (ULID, UUID, long hex, a
//! timestamp, `…-export`) or an application stamp is skipped.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use lopdf::{Document, Object, ObjectId};
use regex::Regex;

/// Best title for `doc`, or `None` when the file has nothing better than its name.
pub fn pdf_title(doc: &Document, outline_first: Option<&str>) -> Option<String> {
    let info = info_title(doc);
    let candidates = [
        info.as_deref().map(clean_app_title),
        xmp_title(doc),
        first_page_heading(doc),
        outline_first.map(str::to_string),
    ];
    candidates
        .into_iter()
        .flatten()
        .map(|t| collapse(&t))
        .find(|t| is_usable_title(t))
}

/// True when `name` (a file stem or metadata value) is a machine id rather than a title.
pub fn is_opaque_name(name: &str) -> bool {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(
            r"(?ix)^(?:
                [0-9a-hjkmnp-tv-z]{26}                                     # ULID
              | [0-9a-f]{8}-?[0-9a-f]{4}-?[0-9a-f]{4}-?[0-9a-f]{4}-?[0-9a-f]{12} # UUID
              | [0-9a-f]{16,}                                              # hex digest
              | \d{8,14}                                                   # timestamp
              | (?:[a-z]*\d[a-z\d]*){1}[a-z\d]{15,}                        # long mixed token
              | (?:untitled|document|doc|scan|file|export|download|print)[\s_\-]*\d*
            )$",
        )
        .expect("valid regex")
    });
    let mut core = name.trim();
    for suffix in [
        "-export",
        "_export",
        " export",
        "-download",
        "-print",
        "-final",
    ] {
        if let Some(stripped) = core
            .to_ascii_lowercase()
            .strip_suffix(suffix)
            .map(|s| s.len())
        {
            core = &core[..stripped];
        }
    }
    let core = core.trim_matches(|c: char| c == '_' || c == '-' || c.is_whitespace());
    core.is_empty() || re.is_match(core)
}

fn is_usable_title(t: &str) -> bool {
    t.chars().filter(|c| c.is_alphabetic()).count() >= 3
        && !is_opaque_name(t)
        && !t.eq_ignore_ascii_case("unknown")
}

fn collapse(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `Microsoft Word - Annual Report.docx` → `Annual Report`.
fn clean_app_title(title: &str) -> String {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(r"(?i)^(?:microsoft\s+\w+|pages|keynote|numbers)\s+-\s+").expect("valid regex")
    });
    let t = re.replace(title.trim(), "");
    let stamped = t.len() != title.trim().len();
    let t = t
        .rsplit_once('.')
        .filter(|(_, ext)| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "doc" | "docx" | "pages" | "odt" | "rtf" | "txt" | "md" | "ppt" | "pptx" | "key"
            )
        })
        .map_or(t.as_ref(), |(head, _)| head);
    static EXPORT: OnceLock<Regex> = OnceLock::new();
    let export =
        EXPORT.get_or_init(|| Regex::new(r"^[A-Z0-9]{2,12}[_-](?i:final|draft|v\d+)$").unwrap());
    if stamped && export.is_match(t.trim()) {
        return String::new();
    }
    t.trim().to_string()
}

fn info_title(doc: &Document) -> Option<String> {
    let dict = match doc.trailer.get(b"Info").ok()? {
        Object::Reference(id) => doc.get_dictionary(*id).ok()?,
        Object::Dictionary(d) => d,
        _ => return None,
    };
    text_value(dict.get(b"Title").ok()?)
}

/// A PDF text string: UTF-16BE with a BOM, or PDFDocEncoding (close enough to Latin-1 here).
pub fn text_value(obj: &Object) -> Option<String> {
    let Object::String(bytes, _) = obj else {
        return None;
    };
    let s = if bytes.starts_with(&[0xFE, 0xFF]) {
        let units: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|c| u16::from_be_bytes([c[0], c[1]]))
            .collect();
        String::from_utf16_lossy(&units)
    } else if let Ok(utf8) = std::str::from_utf8(bytes) {
        utf8.to_string()
    } else {
        bytes.iter().map(|&b| b as char).collect()
    };
    let s = s.trim().to_string();
    (!s.is_empty()).then_some(s)
}

fn xmp_title(doc: &Document) -> Option<String> {
    let catalog = doc.catalog().ok()?;
    let id = catalog.get(b"Metadata").ok()?.as_reference().ok()?;
    let stream = doc.get_object(id).ok()?.as_stream().ok()?;
    let bytes = stream
        .decompressed_content()
        .unwrap_or_else(|_| stream.content.clone());
    let xml = String::from_utf8_lossy(&bytes);
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(r"(?s)<dc:title>.*?<rdf:li[^>]*>(.*?)</rdf:li>").expect("valid regex")
    });
    let raw = re.captures(&xml)?.get(1)?.as_str();
    let t = raw
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'");
    let t = t.trim().to_string();
    (!t.is_empty()).then_some(t)
}

/// One run of text drawn on a page: its effective font size, baseline and decoded text.
struct Run {
    size: f32,
    y: f32,
    text: String,
}

/// The heading of page 1: the longest line among those set in the largest type. Ties go to the
/// longer line, so a one-word brand mark at the same size loses to the real title.
fn first_page_heading(doc: &Document) -> Option<String> {
    let pages = doc.get_pages();
    let (_, &page_id) = pages.iter().next()?;
    let runs = page_runs(doc, page_id)?;
    let max = runs.iter().map(|r| r.size).fold(0.0f32, f32::max);
    if max <= 0.0 {
        return None;
    }
    // Lines in the largest size, keyed by rounded baseline, in drawing order.
    let mut lines: Vec<(i32, String)> = Vec::new();
    for r in runs.iter().filter(|r| (r.size - max).abs() < 0.5) {
        let key = r.y.round() as i32;
        match lines.iter_mut().find(|(k, _)| *k == key) {
            Some((_, line)) => {
                if !line.ends_with(' ') && !r.text.starts_with(' ') {
                    line.push(' ');
                }
                line.push_str(&r.text);
            }
            None => lines.push((key, r.text.clone())),
        }
    }
    lines
        .into_iter()
        .map(|(_, l)| collapse(&l))
        .filter(|l| is_usable_title(l))
        .max_by_key(|l| l.chars().count())
}

fn number(obj: &Object) -> Option<f32> {
    match obj {
        Object::Integer(i) => Some(*i as f32),
        Object::Real(r) => Some(*r),
        _ => None,
    }
}

/// Walks page 1's content stream, tracking the font, size and text matrix well enough to tell
/// headings from body text. Text is decoded with each font's encoding (ToUnicode when present).
fn page_runs(doc: &Document, page_id: ObjectId) -> Option<Vec<Run>> {
    let content = doc.get_and_decode_page_content(page_id).ok()?;
    let fonts: BTreeMap<Vec<u8>, &lopdf::Dictionary> = doc.get_page_fonts(page_id).ok()?;
    let mut encodings = BTreeMap::new();
    for (name, font) in &fonts {
        if let Ok(enc) = font.get_font_encoding(doc) {
            encodings.insert(name.clone(), enc);
        }
    }

    let mut runs = Vec::new();
    let mut font: Option<Vec<u8>> = None;
    let (mut size, mut scale, mut y, mut leading) = (0.0f32, 1.0f32, 0.0f32, 0.0f32);
    let mut stack: Vec<f32> = Vec::new(); // cm scale stack for q/Q
    let mut ctm = 1.0f32;
    for op in &content.operations {
        let num = |i: usize| op.operands.get(i).and_then(number).unwrap_or(0.0);
        match op.operator.as_str() {
            "q" => stack.push(ctm),
            "Q" => ctm = stack.pop().unwrap_or(1.0),
            "cm" => ctm *= num(3).abs().max(f32::EPSILON),
            "BT" => {
                scale = 1.0;
                y = 0.0;
            }
            "Tf" => {
                font = op
                    .operands
                    .first()
                    .and_then(|o| o.as_name().ok())
                    .map(<[u8]>::to_vec);
                size = num(1);
            }
            "TL" => leading = num(0),
            "Tm" => {
                scale = num(3).abs().max(f32::EPSILON);
                y = num(5);
            }
            "Td" => y += num(1),
            "TD" => {
                leading = -num(1);
                y += num(1);
            }
            "T*" | "'" | "\"" => y -= leading,
            _ => {}
        }
        let strings: Vec<&[u8]> = match op.operator.as_str() {
            "Tj" | "'" => op
                .operands
                .first()
                .and_then(|o| o.as_str().ok())
                .into_iter()
                .collect(),
            "\"" => op
                .operands
                .get(2)
                .and_then(|o| o.as_str().ok())
                .into_iter()
                .collect(),
            "TJ" => op
                .operands
                .first()
                .and_then(|o| o.as_array().ok())
                .map(|arr| arr.iter().filter_map(|o| o.as_str().ok()).collect())
                .unwrap_or_default(),
            _ => continue,
        };
        let enc = font.as_ref().and_then(|f| encodings.get(f));
        let mut text = String::new();
        for s in strings {
            match enc {
                Some(e) => text.push_str(&Document::decode_text(e, s).unwrap_or_default()),
                None => text.extend(s.iter().map(|&b| b as char)),
            }
        }
        if !text.trim().is_empty() {
            runs.push(Run {
                size: size * scale * ctm,
                y: y * ctm,
                text,
            });
        }
    }
    Some(runs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use lopdf::content::{Content, Operation};
    use lopdf::{dictionary, Stream};

    #[test]
    fn opaque_names() {
        for n in [
            "01M7TQ62A898AZ6JAVFW7H45AW-export",
            "01M7TQ62A898AZ6JAVFW7H45AW",
            "3f2504e0-4f89-11d3-9a0c-0305e82c3301",
            "d41d8cd98f00b204e9800998ecf8427e",
            "20261119201500",
            "1504125383286",
            "scan_0001",
            "Document 3",
            "untitled",
            "export",
            "a8Kd93kdLq02mZpQx7",
            "   ",
        ] {
            assert!(is_opaque_name(n), "{n} should be opaque");
        }
        for n in [
            "Annual Report 2026",
            "The Time Machine",
            "Sample Guide",
            "QA4 Follow-up Garden Check-in session report",
            "R2D2 Manual",
            "Moby-Dick",
            "Export Controls Handbook",
        ] {
            assert!(!is_opaque_name(n), "{n} should be a title");
        }
    }

    #[test]
    fn app_stamps_are_cleaned() {
        assert_eq!(
            clean_app_title("Microsoft Word - Annual Report.docx"),
            "Annual Report"
        );
        assert_eq!(clean_app_title("Pages - Trip Notes.pages"), "Trip Notes");
        assert_eq!(clean_app_title("Moby Dick"), "Moby Dick");
        assert_eq!(clean_app_title("v1.2 Release Notes"), "v1.2 Release Notes");
        assert_eq!(clean_app_title("Microsoft Word - RPT_final.docx"), "");
        assert_eq!(clean_app_title("RPT_final"), "RPT_final");
    }

    #[test]
    fn utf16_info_strings_decode() {
        let mut bytes = vec![0xFE, 0xFF];
        for u in "Été".encode_utf16() {
            bytes.extend(u.to_be_bytes());
        }
        assert_eq!(
            text_value(&Object::String(bytes, lopdf::StringFormat::Hexadecimal)).as_deref(),
            Some("Été")
        );
    }

    /// A one-page PDF drawing `(size, text)` lines top to bottom, optionally with Info/XMP titles.
    fn pdf(lines: &[(i64, &str)], info_title: Option<&str>, xmp: Option<&str>) -> Document {
        let mut doc = Document::with_version("1.5");
        let font_id = doc.add_object(dictionary! {
            "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica",
            "Encoding" => "WinAnsiEncoding",
        });
        let mut ops = vec![Operation::new("BT", vec![])];
        let mut y = 760;
        for (size, text) in lines {
            ops.push(Operation::new("Tf", vec!["F1".into(), (*size).into()]));
            ops.push(Operation::new(
                "Tm",
                vec![1.into(), 0.into(), 0.into(), 1.into(), 72.into(), y.into()],
            ));
            ops.push(Operation::new("Tj", vec![Object::string_literal(*text)]));
            y -= size * 2;
        }
        ops.push(Operation::new("ET", vec![]));
        let content = doc.add_object(Stream::new(
            dictionary! {},
            Content { operations: ops }.encode().unwrap(),
        ));
        let pages_id = doc.new_object_id();
        let page = doc.add_object(dictionary! {
            "Type" => "Page", "Parent" => pages_id, "Contents" => content,
            "Resources" => dictionary! { "Font" => dictionary! { "F1" => font_id } },
            "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
        });
        doc.objects.insert(
            pages_id,
            Object::Dictionary(
                dictionary! { "Type" => "Pages", "Kids" => vec![page.into()], "Count" => 1 },
            ),
        );
        let mut catalog = dictionary! { "Type" => "Catalog", "Pages" => pages_id };
        if let Some(x) = xmp {
            let xml = format!(
                r#"<x:xmpmeta><rdf:RDF><rdf:Description><dc:title><rdf:Alt><rdf:li xml:lang="x-default">{x}</rdf:li></rdf:Alt></dc:title></rdf:Description></rdf:RDF></x:xmpmeta>"#
            );
            let meta = doc.add_object(Stream::new(
                dictionary! { "Type" => "Metadata", "Subtype" => "XML" },
                xml.into_bytes(),
            ));
            catalog.set("Metadata", meta);
        }
        let catalog_id = doc.add_object(catalog);
        doc.trailer.set("Root", catalog_id);
        if let Some(t) = info_title {
            let info = doc.add_object(dictionary! { "Title" => Object::string_literal(t) });
            doc.trailer.set("Info", info);
        }
        doc
    }

    #[test]
    fn heading_beats_a_same_size_brand_mark() {
        let doc = pdf(
            &[
                (20, "CareMap"),
                (7, "GUIDE-PLAY REPORT"),
                (20, "QA4 Follow-up Garden Check-in session report"),
                (10, "Report details"),
                (8, "Guide: QA4 Follow-up Garden Check-in"),
            ],
            None,
            None,
        );
        assert_eq!(
            pdf_title(&doc, None).as_deref(),
            Some("QA4 Follow-up Garden Check-in session report")
        );
    }

    #[test]
    fn metadata_wins_when_it_is_a_real_title() {
        let lines = [(24, "Chapter One"), (10, "It was a dark and stormy night.")];
        let doc = pdf(&lines, Some("The Long Night"), Some("Ignored"));
        assert_eq!(pdf_title(&doc, None).as_deref(), Some("The Long Night"));
        let doc = pdf(&lines, None, Some("Night &amp; Day"));
        assert_eq!(pdf_title(&doc, None).as_deref(), Some("Night & Day"));
        // An id in the Info dictionary is skipped for the next source.
        let doc = pdf(&lines, Some("01M7TQ62A898AZ6JAVFW7H45AW-export"), None);
        assert_eq!(pdf_title(&doc, None).as_deref(), Some("Chapter One"));
    }

    #[test]
    fn outline_is_the_last_resort() {
        let doc = pdf(&[(10, "12")], None, None);
        assert_eq!(
            pdf_title(&doc, Some("Introduction")).as_deref(),
            Some("Introduction")
        );
        assert_eq!(pdf_title(&doc, None), None);
    }
}
