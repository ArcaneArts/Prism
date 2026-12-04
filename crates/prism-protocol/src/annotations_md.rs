//! Canonical ordering and Markdown export of highlights / bookmarks / notes.
//!
//! The TypeScript twin lives in `packages/player/src/annotationsMarkdown.ts`; both are checked
//! against the shared golden fixture in `tests/fixtures/annotations/`, so an export downloaded
//! from the worker and one generated offline in a client are byte-identical.

use std::cmp::Ordering;

use crate::{AnnotationDto, AnnotationKind, AnnotationLocatorDto};

/// Integers along an EPUB CFI's start point (path steps then character offset), ignoring
/// assertions in `[...]`. Comparing these lexicographically orders CFIs in reading order.
pub fn cfi_sort_key(cfi: &str) -> Vec<u64> {
    let inner = cfi.trim();
    let inner = inner.strip_prefix("epubcfi(").unwrap_or(inner);
    let inner = inner.strip_suffix(')').unwrap_or(inner);
    // Range CFIs are `parent,start,end`: the start point is parent + start.
    let mut parts = inner.splitn(3, ',');
    let parent = parts.next().unwrap_or("");
    let start = parts.next().unwrap_or("");
    let mut out = Vec::new();
    for segment in [parent, start] {
        let mut depth = 0usize;
        let mut current: Option<u64> = None;
        let mut after_dot = false;
        for ch in segment.chars() {
            match ch {
                '[' => depth += 1,
                ']' => depth = depth.saturating_sub(1),
                _ if depth > 0 => {}
                '0'..='9' if !after_dot => {
                    let d = ch as u64 - '0' as u64;
                    current = Some(current.unwrap_or(0).saturating_mul(10).saturating_add(d));
                }
                '0'..='9' => {}
                _ => {
                    if let Some(v) = current.take() {
                        out.push(v);
                    }
                    after_dot = ch == '.';
                }
            }
        }
        if let Some(v) = current.take() {
            out.push(v);
        }
    }
    out
}

fn locator_rank(l: &AnnotationLocatorDto) -> u8 {
    match l {
        AnnotationLocatorDto::EpubCfi { .. } => 0,
        AnnotationLocatorDto::PdfPage { .. } => 1,
        AnnotationLocatorDto::AudioTime { .. } => 2,
    }
}

fn pdf_top_left(rects: &[crate::PdfRectDto]) -> (f32, f32) {
    let y = rects.iter().map(|r| r.y).fold(f32::INFINITY, f32::min);
    let x = rects
        .iter()
        .filter(|r| r.y <= y + 0.005)
        .map(|r| r.x)
        .fold(f32::INFINITY, f32::min);
    (
        if y.is_finite() { y } else { 0.0 },
        if x.is_finite() { x } else { 0.0 },
    )
}

/// Reading order: EPUB by CFI, PDF by page then position on the page, audio by timestamp;
/// ties broken by creation time and id.
pub fn compare_annotations(a: &AnnotationDto, b: &AnnotationDto) -> Ordering {
    let by_locator = match (&a.locator, &b.locator) {
        (
            AnnotationLocatorDto::EpubCfi { cfi_range: x },
            AnnotationLocatorDto::EpubCfi { cfi_range: y },
        ) => cfi_sort_key(x).cmp(&cfi_sort_key(y)),
        (
            AnnotationLocatorDto::PdfPage {
                page_number: pa,
                rects: ra,
            },
            AnnotationLocatorDto::PdfPage {
                page_number: pb,
                rects: rb,
            },
        ) => pa.cmp(pb).then_with(|| {
            let (ya, xa) = pdf_top_left(ra);
            let (yb, xb) = pdf_top_left(rb);
            ya.total_cmp(&yb).then(xa.total_cmp(&xb))
        }),
        (
            AnnotationLocatorDto::AudioTime {
                position_ms: pa, ..
            },
            AnnotationLocatorDto::AudioTime {
                position_ms: pb, ..
            },
        ) => pa.cmp(pb),
        (x, y) => locator_rank(x).cmp(&locator_rank(y)),
    };
    by_locator
        .then(a.created_at.cmp(&b.created_at))
        .then(a.id.cmp(&b.id))
}

/// `h:mm:ss`
pub fn format_timestamp(ms: i64) -> String {
    let s = ms.max(0) / 1000;
    format!("{}:{:02}:{:02}", s / 3600, (s % 3600) / 60, s % 60)
}

fn non_empty(s: Option<&str>) -> Option<&str> {
    s.map(str::trim).filter(|s| !s.is_empty())
}

fn section_heading(a: &AnnotationDto) -> String {
    let chapter = non_empty(a.chapter_title.as_deref());
    match &a.locator {
        AnnotationLocatorDto::EpubCfi { .. } => chapter.unwrap_or("Untitled section").to_string(),
        AnnotationLocatorDto::PdfPage { page_number, .. } => chapter
            .map(str::to_string)
            .unwrap_or_else(|| format!("Page {page_number}")),
        AnnotationLocatorDto::AudioTime { .. } => chapter.unwrap_or("Bookmarks").to_string(),
    }
}

fn kind_label(k: AnnotationKind) -> &'static str {
    match k {
        AnnotationKind::Highlight => "Highlight",
        AnnotationKind::Bookmark => "Bookmark",
        AnnotationKind::Note => "Note",
    }
}

fn meta_line(a: &AnnotationDto) -> String {
    let mut parts = vec![kind_label(a.kind).to_string()];
    match &a.locator {
        AnnotationLocatorDto::EpubCfi { .. } => {}
        AnnotationLocatorDto::PdfPage { page_number, .. } => {
            parts.push(format!("p. {page_number}"))
        }
        AnnotationLocatorDto::AudioTime {
            position_ms,
            end_position_ms,
        } => parts.push(match end_position_ms {
            Some(end) if *end > *position_ms => format!(
                "{}–{}",
                format_timestamp(*position_ms),
                format_timestamp(*end)
            ),
            _ => format_timestamp(*position_ms),
        }),
    }
    if let Some(c) = non_empty(a.color.as_deref()) {
        parts.push(c.to_string());
    }
    parts.push(a.created_at.format("%Y-%m-%d").to_string());
    format!("<sub>{}</sub>", parts.join(" · "))
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// Markdown for one title's annotations. `level` is the heading level of the title (1 for a
/// single-title export, 2 when nested in a library export). Tombstones are skipped.
pub fn render_item_markdown(
    title: &str,
    author: Option<&str>,
    annotations: &[AnnotationDto],
    level: usize,
) -> String {
    let mut live: Vec<&AnnotationDto> = annotations
        .iter()
        .filter(|a| a.deleted_at.is_none())
        .collect();
    live.sort_by(|a, b| compare_annotations(a, b));
    let h = "#".repeat(level.max(1));
    let mut out = format!("{h} {}\n\n", title.trim());
    let count = plural(live.len(), "annotation", "annotations");
    match non_empty(author) {
        Some(author) => out.push_str(&format!("_{author} · {count}_\n\n")),
        None => out.push_str(&format!("_{count}_\n\n")),
    }
    let mut current_section: Option<String> = None;
    for a in live {
        let heading = section_heading(a);
        if current_section.as_deref() != Some(heading.as_str()) {
            out.push_str(&format!("{h}# {heading}\n\n"));
            current_section = Some(heading);
        }
        if let Some(text) = non_empty(a.selected_text.as_deref()) {
            let quoted: Vec<String> = text
                .lines()
                .map(|l| {
                    let l = l.trim_end();
                    if l.is_empty() {
                        ">".to_string()
                    } else {
                        format!("> {l}")
                    }
                })
                .collect();
            out.push_str(&quoted.join("\n"));
            out.push_str("\n\n");
        }
        if let Some(note) = non_empty(a.note_markdown.as_deref()) {
            out.push_str(note);
            out.push_str("\n\n");
        }
        out.push_str(&meta_line(a));
        out.push_str("\n\n");
    }
    format!("{}\n", out.trim_end())
}

/// One title's worth of annotations for a library-wide export.
pub struct AnnotatedTitle<'a> {
    pub title: &'a str,
    pub author: Option<&'a str>,
    pub annotations: &'a [AnnotationDto],
}

/// Markdown for every annotated title (titles in the given order).
pub fn render_library_markdown(titles: &[AnnotatedTitle<'_>]) -> String {
    let total: usize = titles
        .iter()
        .map(|t| {
            t.annotations
                .iter()
                .filter(|a| a.deleted_at.is_none())
                .count()
        })
        .sum();
    let mut out = format!(
        "# Prism annotations\n\n_{} · {}_\n",
        plural(titles.len(), "title", "titles"),
        plural(total, "annotation", "annotations")
    );
    for t in titles {
        out.push('\n');
        out.push_str(&render_item_markdown(t.title, t.author, t.annotations, 2));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cfi_keys_order_numerically_not_lexically() {
        let a = cfi_sort_key("epubcfi(/6/4!/4/2,/1:5,/1:9)");
        let b = cfi_sort_key("epubcfi(/6/10!/4/2/1:0)");
        let c = cfi_sort_key("epubcfi(/6/4!/4/2,/1:12,/1:20)");
        let d = cfi_sort_key("epubcfi(/6/4[ch1]!/4[body]/10,/3:0,/3:4)");
        assert_eq!(a, vec![6, 4, 4, 2, 1, 5]);
        assert_eq!(d, vec![6, 4, 4, 10, 3, 0]);
        assert!(a < c && c < d && d < b, "{a:?} {c:?} {d:?} {b:?}");
    }

    #[test]
    fn timestamps() {
        assert_eq!(format_timestamp(0), "0:00:00");
        assert_eq!(format_timestamp(65_999), "0:01:05");
        assert_eq!(format_timestamp(3_723_000), "1:02:03");
    }

    #[derive(serde::Deserialize)]
    struct GoldenInput {
        title: String,
        author: Option<String>,
        annotations: Vec<AnnotationDto>,
    }

    fn fixture(name: &str) -> String {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/annotations")
            .join(name);
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
    }

    #[test]
    fn golden_markdown_export_matches_typescript_fixture() {
        let input: GoldenInput = serde_json::from_str(&fixture("export_input.json")).unwrap();
        let md = render_item_markdown(&input.title, input.author.as_deref(), &input.annotations, 1);
        assert_eq!(md, fixture("export_expected.md"));
    }

    #[test]
    fn library_export_nests_titles() {
        let input: GoldenInput = serde_json::from_str(&fixture("export_input.json")).unwrap();
        let md = render_library_markdown(&[
            AnnotatedTitle {
                title: &input.title,
                author: input.author.as_deref(),
                annotations: &input.annotations,
            },
            AnnotatedTitle {
                title: "Empty",
                author: None,
                annotations: &[],
            },
        ]);
        assert!(
            md.starts_with(
                "# Prism annotations\n\n_2 titles · 5 annotations_\n\n## A Tale of Prism\n"
            ),
            "{md}"
        );
        assert!(md.contains("\n### Chapter 1: Ownership\n"));
        assert!(md.ends_with("## Empty\n\n_0 annotations_\n"));
    }
}
