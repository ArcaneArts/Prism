//! Identification benchmark (Phase 6). Ignored by default; run it on demand to get the numbers an
//! identification change has to come with:
//!
//! ```sh
//! cargo test -p prism-worker-lib --test identification_bench_test -- --ignored --nocapture
//! ```
//!
//! It builds every file listed in `tests/fixtures/identification/corpus.txt` (tiny real videos of
//! the right length, tagged audio, EPUBs, PDFs, comics and sidecars), points every metadata
//! provider at a local mock that answers from `catalog.json`, scans the folder with a real worker
//! and grades each file against what the corpus expects:
//!
//! * **correct**: filed as expected;
//! * **incomplete**: the right thing, but a field is missing (a year, an author, an album, a
//!   series, lyrics), a multi-episode file covers only some of its episodes, or parts of one item
//!   landed on several;
//! * **pending**: left for a person;
//! * **wrong**: filed as something it isn't (or, for junk, filed at all);
//! * **missing**: neither filed nor in Pending.
//!
//! Two modes run by default: `tmdb` (a TMDB key is set) and `keyless` (TVmaze and file names).
//! Wrong answers and missing files are checked separately against `baseline.json`
//! for every kind and mode.
//!
//! Environment:
//! * `PRISM_BENCH_MODES=tmdb,keyless`: the modes to run;
//! * `PRISM_BENCH_ONLY=<text>`: only fixtures whose path contains the text (skips the baseline);
//! * `PRISM_BENCH_REPORT=<file.md>`: also write the tables and details as Markdown;
//! * `PRISM_BENCH_WRITE_BASELINE=1`: store this run's counts as the new baseline.

mod common;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::extract::{Path as UrlPath, Query, State};
use axum::http::{StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use common::Harness;
use prism_core::WorkerRuntimeConfig;
use prism_protocol::PendingObjectDto;
use serde_json::{json, Value};
use sqlx::PgPool;
use uuid::Uuid;

const VIDEO_EXTS: &[&str] = &[
    "mkv", "mp4", "avi", "mov", "m4v", "ts", "wmv", "webm", "mpg",
];
const AUDIO_EXTS: &[&str] = &["mp3", "m4a", "m4b", "flac", "ogg", "opus", "wav"];

fn fixtures_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/identification")
}

// ---------------------------------------------------------------------------------------------
// Corpus
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone)]
enum Expect {
    Movie {
        title: String,
        year: i32,
    },
    Episode {
        series: String,
        season: i32,
        episodes: Vec<i32>,
    },
    Extra {
        parent: String,
    },
    Sub {
        parent: String,
    },
    Track {
        artist: String,
        title: String,
        album: Option<String>,
    },
    Audiobook {
        author: String,
        title: String,
    },
    Podcast {
        show: String,
        title: Option<String>,
    },
    Ebook {
        author: Option<String>,
        title: String,
    },
    Pending,
    Ignore,
}

#[derive(Debug, Clone)]
struct Fixture {
    line: usize,
    path: String,
    expect: Expect,
    opts: BTreeMap<String, String>,
}

impl Fixture {
    fn ext(&self) -> String {
        Path::new(&self.path)
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .unwrap_or_default()
    }

    fn is_video(&self) -> bool {
        VIDEO_EXTS.contains(&self.ext().as_str())
    }

    fn is_audio(&self) -> bool {
        AUDIO_EXTS.contains(&self.ext().as_str())
    }

    /// The row this file is counted under.
    fn kind_label(&self) -> &'static str {
        match &self.expect {
            Expect::Movie { .. } => "movie",
            Expect::Episode { .. } => "episode",
            Expect::Extra { .. } => "extra",
            Expect::Sub { .. } => "subtitle",
            Expect::Track { .. } => "track",
            Expect::Audiobook { .. } => "audiobook",
            Expect::Podcast { .. } => "podcast",
            Expect::Ebook { .. } if self.ext() == "cbz" => "comic",
            Expect::Ebook { .. } => "ebook",
            Expect::Pending => "pending",
            Expect::Ignore => "ignore",
        }
    }

    /// Media length in seconds.
    fn duration(&self) -> u32 {
        if let Some(d) = self.opts.get("dur") {
            return d
                .parse()
                .unwrap_or_else(|_| panic!("line {}: bad dur", self.line));
        }
        match (&self.expect, self.is_video()) {
            (Expect::Movie { .. }, _) => 6600,
            (Expect::Episode { .. }, _) => 2640,
            (Expect::Extra { .. }, _) => 300,
            (Expect::Podcast { .. }, true) => 1800,
            (Expect::Podcast { .. }, false) => 1500,
            (Expect::Track { .. }, _) => 200,
            (Expect::Audiobook { .. }, _) => 900,
            (Expect::Pending, true) => 120,
            (Expect::Pending, false) => 30,
            _ => 30,
        }
    }

    fn tags(&self) -> Vec<(&str, &str)> {
        self.opts
            .iter()
            .filter_map(|(k, v)| k.strip_prefix("tag.").map(|k| (k, v.as_str())))
            .collect()
    }

    fn describe_expected(&self) -> String {
        match &self.expect {
            Expect::Movie { title, year } => format!("movie \"{title}\" ({year})"),
            Expect::Episode {
                series,
                season,
                episodes,
            } => {
                let eps: Vec<String> = episodes.iter().map(|e| format!("E{e:02}")).collect();
                let year = self
                    .opts
                    .get("year")
                    .map(|y| format!(" ({y})"))
                    .unwrap_or_default();
                format!("episode \"{series}\"{year} S{season:02}{}", eps.join(""))
            }
            Expect::Extra { parent } => format!("extra of \"{parent}\""),
            Expect::Sub { parent } => format!("subtitle of \"{parent}\""),
            Expect::Track {
                artist,
                title,
                album,
            } => format!(
                "track \"{artist} - {title}\"{}",
                album
                    .as_ref()
                    .map(|a| format!(" [{a}]"))
                    .unwrap_or_default()
            ),
            Expect::Audiobook { author, title } => format!("audiobook \"{title}\" by {author}"),
            Expect::Podcast { show, title } => format!(
                "podcast \"{show}\"{}",
                title
                    .as_ref()
                    .map(|t| format!(": \"{t}\""))
                    .unwrap_or_default()
            ),
            Expect::Ebook { author, title } => format!(
                "ebook \"{title}\"{}",
                author
                    .as_ref()
                    .map(|a| format!(" by {a}"))
                    .unwrap_or_default()
            ),
            Expect::Pending => "Pending".into(),
            Expect::Ignore => "ignored".into(),
        }
    }
}

fn field(s: &str) -> Option<String> {
    let t = s.trim();
    (!t.is_empty() && t != "-").then(|| t.to_string())
}

fn parse_corpus(text: &str) -> Vec<Fixture> {
    let mut out = Vec::new();
    for (idx, raw) in text.lines().enumerate() {
        let line = idx + 1;
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let cols: Vec<&str> = trimmed.split(" | ").map(str::trim).collect();
        assert!(cols.len() >= 2, "line {line}: needs a path and a kind");
        let kind = cols[1];
        let arity = match kind {
            "movie" | "audiobook" | "podcast" | "ebook" => 2,
            "episode" | "track" => 3,
            "extra" | "sub" => 1,
            "pending" | "ignore" => 0,
            other => panic!("line {line}: unknown kind {other:?}"),
        };
        assert!(
            cols.len() >= 2 + arity && cols.len() <= 3 + arity,
            "line {line}: {kind} takes {arity} fields and an optional options column"
        );
        let f = &cols[2..2 + arity];
        let req =
            |i: usize| field(f[i]).unwrap_or_else(|| panic!("line {line}: field {i} is required"));
        let num = |i: usize| -> i32 {
            req(i)
                .parse()
                .unwrap_or_else(|_| panic!("line {line}: field {i} must be a number"))
        };
        let expect = match kind {
            "movie" => Expect::Movie {
                title: req(0),
                year: num(1),
            },
            "episode" => Expect::Episode {
                series: req(0),
                season: num(1),
                episodes: req(2)
                    .split(',')
                    .map(|e| e.trim().parse().expect("episode number"))
                    .collect(),
            },
            "extra" => Expect::Extra { parent: req(0) },
            "sub" => Expect::Sub { parent: req(0) },
            "track" => Expect::Track {
                artist: req(0),
                title: req(1),
                album: field(f[2]),
            },
            "audiobook" => Expect::Audiobook {
                author: req(0),
                title: req(1),
            },
            "podcast" => Expect::Podcast {
                show: req(0),
                title: field(f[1]),
            },
            "ebook" => Expect::Ebook {
                author: field(f[0]),
                title: req(1),
            },
            "pending" => Expect::Pending,
            _ => Expect::Ignore,
        };
        let mut opts = BTreeMap::new();
        if let Some(raw_opts) = cols.get(2 + arity) {
            for part in raw_opts.split(';') {
                let part = part.trim();
                if part.is_empty() {
                    continue;
                }
                let (k, v) = part
                    .split_once('=')
                    .unwrap_or_else(|| panic!("line {line}: option {part:?} needs key=value"));
                opts.insert(k.trim().to_string(), v.trim().to_string());
            }
        }
        out.push(Fixture {
            line,
            path: cols[0].to_string(),
            expect,
            opts,
        });
    }
    let mut seen = BTreeSet::new();
    for fx in &out {
        assert!(seen.insert(fx.path.clone()), "duplicate path {}", fx.path);
    }
    out
}

// ---------------------------------------------------------------------------------------------
// Names: the scorer's and the mock catalogs' notion of "the same words"
// ---------------------------------------------------------------------------------------------

fn fold_char(c: char) -> Option<&'static str> {
    Some(match c {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' => "a",
        'æ' => "ae",
        'ç' => "c",
        'è' | 'é' | 'ê' | 'ë' | 'ē' => "e",
        'ì' | 'í' | 'î' | 'ï' | 'ī' => "i",
        'ñ' => "n",
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' => "o",
        'ù' | 'ú' | 'û' | 'ü' | 'ū' => "u",
        'ý' | 'ÿ' => "y",
        'ß' => "ss",
        'œ' => "oe",
        _ => return None,
    })
}

/// Lowercase words with accents folded, apostrophes dropped, `&` read as `and` and leading zeros
/// taken off numbers.
fn tokens(s: &str) -> Vec<String> {
    let mut out = String::new();
    for c in s.chars().flat_map(char::to_lowercase) {
        match c {
            '\'' | '’' | '‘' | '`' => {}
            '&' => out.push_str(" and "),
            c if c.is_ascii_alphanumeric() => out.push(c),
            c => match fold_char(c) {
                Some(f) => out.push_str(f),
                None if c.is_alphanumeric() => out.push(c),
                None => out.push(' '),
            },
        }
    }
    out.split_whitespace()
        .map(|t| {
            if t.chars().all(|c| c.is_ascii_digit()) {
                let z = t.trim_start_matches('0');
                if z.is_empty() {
                    "0".to_string()
                } else {
                    z.to_string()
                }
            } else {
                t.to_string()
            }
        })
        .collect()
}

fn norm(s: &str) -> String {
    tokens(s).join(" ")
}

fn subset(a: &[String], b: &[String]) -> bool {
    !a.is_empty() && a.iter().all(|t| b.contains(t))
}

fn same_title(expected: &str, actual: &str) -> bool {
    norm(expected) == norm(actual)
}

/// Book and audiobook titles: a subtitle on one side only doesn't count against it.
fn same_title_loose(expected: &str, actual: &str) -> bool {
    let head = |s: &str| norm(s.split(':').next().unwrap_or(s));
    same_title(expected, actual) || head(actual) == norm(expected) || head(expected) == norm(actual)
}

/// People and shows: one name's words all appear in the other's ("Neil Gaiman" in "Neil Gaiman,
/// Terry Pratchett").
fn same_name(expected: &str, actual: &str) -> bool {
    let e = tokens(expected);
    let a = tokens(actual);
    subset(&e, &a) || subset(&a, &e)
}

const PLACEHOLDERS: &[&str] = &[
    "unknown artist",
    "unknown album",
    "unknown",
    "various artists",
    "untitled pdf",
    "untitled epub",
];

/// A field's value, or `None` when it is empty or a placeholder.
fn real(v: Option<&str>) -> Option<&str> {
    v.map(str::trim)
        .filter(|s| !s.is_empty() && !PLACEHOLDERS.contains(&norm(s).as_str()))
}

// ---------------------------------------------------------------------------------------------
// Fixture files
// ---------------------------------------------------------------------------------------------

fn par_each<T: Sync>(items: &[T], f: impl Fn(usize, &T) + Sync) {
    let next = AtomicUsize::new(0);
    let threads = std::thread::available_parallelism()
        .map_or(4, |n| n.get())
        .min(12);
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::SeqCst);
                if i >= items.len() {
                    break;
                }
                f(i, &items[i]);
            });
        }
    });
}

fn run(cmd: &mut Command, what: &str) {
    let out = cmd.output().unwrap_or_else(|e| panic!("{what}: {e}"));
    assert!(
        out.status.success(),
        "{what}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// A black 16x16, one-frame-a-second H.264 video `secs` long (tens of KB even for a film).
fn video_template(path: &Path, secs: u32) {
    run(
        Command::new("ffmpeg")
            .args([
                "-loglevel",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "color=c=black:s=16x16:r=1",
                "-t",
                &secs.to_string(),
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-g",
                "600",
                "-pix_fmt",
                "yuv420p",
                "-f",
                "matroska",
            ])
            .arg(path),
        &format!("video template {secs}s"),
    );
}

fn audio_file(path: &Path, ext: &str, secs: u32, tags: &[(&str, &str)]) {
    let mut cmd = Command::new("ffmpeg");
    cmd.args([
        "-loglevel",
        "error",
        "-y",
        "-f",
        "lavfi",
        "-i",
        "anullsrc=r=8000:cl=mono",
        "-t",
        &secs.to_string(),
        "-map_metadata",
        "-1",
    ]);
    match ext {
        "mp3" => {
            cmd.args(["-c:a", "libmp3lame", "-b:a", "8k"]);
            if tags.is_empty() {
                cmd.args(["-id3v2_version", "0", "-write_xing", "0"]);
            } else {
                cmd.args(["-id3v2_version", "3"]);
            }
        }
        "m4a" | "m4b" => {
            cmd.args(["-c:a", "aac", "-b:a", "12k", "-f", "mp4"]);
        }
        "flac" => {
            cmd.args(["-c:a", "flac"]);
        }
        "ogg" => {
            cmd.args(["-c:a", "libopus", "-b:a", "8k", "-f", "ogg"]);
        }
        "opus" => {
            cmd.args(["-c:a", "libopus", "-b:a", "8k", "-f", "opus"]);
        }
        _ => {
            cmd.args(["-c:a", "pcm_u8", "-f", "wav"]);
        }
    }
    for (k, v) in tags {
        cmd.arg("-metadata").arg(format!("{k}={v}"));
    }
    cmd.arg(path);
    run(&mut cmd, &format!("audio {}", path.display()));
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn epub_file(path: &Path, opts: &BTreeMap<String, String>) {
    use std::io::Write;
    use zip::write::SimpleFileOptions;
    let mut zip = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
    let stored = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    let deflated = SimpleFileOptions::default();
    zip.start_file("mimetype", stored).unwrap();
    zip.write_all(b"application/epub+zip").unwrap();
    zip.start_file("META-INF/container.xml", deflated).unwrap();
    zip.write_all(br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#).unwrap();
    let mut meta = String::new();
    match opts.get("opf.isbn") {
        Some(isbn) => {
            let _ = write!(meta, "<dc:identifier id=\"bookid\">urn:isbn:{}</dc:identifier>", xml_escape(isbn));
        }
        None => meta.push_str("<dc:identifier id=\"bookid\">urn:uuid:00000000-0000-4000-8000-000000000000</dc:identifier>"),
    }
    if let Some(t) = opts.get("opf.title") {
        let _ = write!(meta, "<dc:title>{}</dc:title>", xml_escape(t));
    }
    if let Some(c) = opts.get("opf.creator") {
        let _ = write!(meta, "<dc:creator>{}</dc:creator>", xml_escape(c));
    }
    meta.push_str("<dc:language>en</dc:language>");
    zip.start_file("OEBPS/content.opf", deflated).unwrap();
    write!(
        zip,
        r#"<?xml version="1.0"?><package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="bookid"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/">{meta}</metadata><manifest><item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c1"/></spine></package>"#
    )
    .unwrap();
    zip.start_file("OEBPS/c1.xhtml", deflated).unwrap();
    zip.write_all(br#"<?xml version="1.0"?><html xmlns="http://www.w3.org/1999/xhtml"><head><title>1</title></head><body><p>Chapter one.</p></body></html>"#).unwrap();
    zip.finish().unwrap();
}

fn pdf_file(path: &Path, opts: &BTreeMap<String, String>) {
    let mut lines: Vec<(u32, &str)> = Vec::new();
    if let Some(b) = opts.get("pdf.brand") {
        lines.push((20, b));
    }
    if let Some(h) = opts.get("pdf.heading") {
        lines.push((20, h));
        lines.push((10, "Details"));
    }
    let mut info: Vec<(&str, &str)> = Vec::new();
    if let Some(t) = opts.get("pdf.title") {
        info.push(("Title", t));
    }
    if let Some(a) = opts.get("pdf.author") {
        info.push(("Author", a));
    }
    common::write_pdf(path, &lines, &info);
}

/// A 1x1 transparent PNG.
const PNG_1X1: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4,
    0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x00, 0x01, 0x00, 0x00,
    0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE,
    0x42, 0x60, 0x82,
];

fn cbz_file(path: &Path, opts: &BTreeMap<String, String>) {
    use std::io::Write;
    use zip::write::SimpleFileOptions;
    let mut zip = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
    let o = SimpleFileOptions::default();
    for page in ["001.png", "002.png"] {
        zip.start_file(page, o).unwrap();
        zip.write_all(PNG_1X1).unwrap();
    }
    let fields = [
        ("cbz.series", "Series"),
        ("cbz.number", "Number"),
        ("cbz.title", "Title"),
        ("cbz.writer", "Writer"),
        ("cbz.year", "Year"),
    ];
    if fields.iter().any(|(k, _)| opts.contains_key(*k)) {
        let mut xml = String::from("<?xml version=\"1.0\"?><ComicInfo>");
        for (k, tag) in fields {
            if let Some(v) = opts.get(k) {
                let _ = write!(xml, "<{tag}>{}</{tag}>", xml_escape(v));
            }
        }
        xml.push_str("</ComicInfo>");
        zip.start_file("ComicInfo.xml", o).unwrap();
        zip.write_all(xml.as_bytes()).unwrap();
    }
    zip.finish().unwrap();
}

/// Writes every fixture under `root`. Videos are copies of a template of their length with a
/// unique tail, so no two files share a fingerprint.
fn write_fixtures(fixtures: &[Fixture], root: &Path, scratch: &Path) {
    let lengths: Vec<u32> = fixtures
        .iter()
        .filter(|f| f.is_video())
        .map(Fixture::duration)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    par_each(&lengths, |_, secs| {
        video_template(&scratch.join(format!("video-{secs}.mkv")), *secs)
    });
    par_each(fixtures, |idx, fx| {
        let path = root.join(&fx.path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let ext = fx.ext();
        if let Some(text) = fx.opts.get("text") {
            std::fs::write(&path, text.replace("\\n", "\n")).unwrap();
        } else if fx.is_video() {
            let mut bytes =
                std::fs::read(scratch.join(format!("video-{}.mkv", fx.duration()))).unwrap();
            bytes.extend_from_slice(format!("PRISM-BENCH-{idx:08}").as_bytes());
            std::fs::write(&path, bytes).unwrap();
        } else if fx.is_audio() {
            audio_file(&path, &ext, fx.duration(), &fx.tags());
        } else if ext == "epub" {
            epub_file(&path, &fx.opts);
        } else if ext == "pdf" {
            pdf_file(&path, &fx.opts);
        } else if ext == "cbz" {
            cbz_file(&path, &fx.opts);
        } else {
            std::fs::write(&path, format!("placeholder {idx}\n")).unwrap();
        }
    });
}

// ---------------------------------------------------------------------------------------------
// Mock catalogs (TMDB, TVmaze, Deezer, iTunes, MusicBrainz, Open Library, Audnexus, LRCLIB)
// ---------------------------------------------------------------------------------------------

struct Movie {
    id: i64,
    title: String,
    original: Option<String>,
    alt: Vec<String>,
    year: i32,
    runtime: i64,
    pop: f64,
    imdb: Option<String>,
}

struct Show {
    id: i64,
    tvmaze_id: i64,
    title: String,
    original: Option<String>,
    alt: Vec<String>,
    year: i32,
    seasons: BTreeMap<i32, i32>,
    titles: HashMap<String, String>,
    airdates: HashMap<String, String>,
    runtime: i64,
    pop: f64,
    /// ISO 3166-1 code, when the catalog gives one (TMDB `origin_country`, TVmaze network).
    country: Option<String>,
}

impl Show {
    fn episode_count(&self, season: i32) -> i32 {
        self.seasons.get(&season).copied().unwrap_or(0)
    }

    fn episode_title(&self, s: i32, e: i32) -> String {
        self.titles
            .get(&format!("{s}x{e}"))
            .cloned()
            .unwrap_or_else(|| format!("Episode {e}"))
    }

    fn airdate(&self, s: i32, e: i32) -> String {
        self.airdates
            .get(&format!("{s}x{e}"))
            .cloned()
            .unwrap_or_else(|| {
                let year = self.year + (s - 1).max(0);
                let month = 1 + ((e - 1) / 4) % 12;
                let day = 1 + ((e - 1) % 4) * 7;
                let date = format!("{year:04}-{month:02}-{day:02}");
                // A made-up date never repeats one the catalog lists for another episode.
                if self.airdates.values().any(|d| *d == date) {
                    format!("{year:04}-{month:02}-{:02}", day + 1)
                } else {
                    date
                }
            })
    }

    fn episode_id(&self, s: i32, e: i32) -> i64 {
        self.id * 100_000 + i64::from(s) * 1_000 + i64::from(e)
    }

    fn names(&self) -> impl Iterator<Item = &String> {
        std::iter::once(&self.title)
            .chain(self.original.iter())
            .chain(self.alt.iter())
    }
}

struct Track {
    id: i64,
    artist: String,
    title: String,
    album: String,
    album_id: i64,
    album_artist: Option<String>,
    record_type: String,
    year: i32,
    duration: i64,
    pop: f64,
}

struct Book {
    key: String,
    title: String,
    alt: Vec<String>,
    authors: Vec<String>,
    year: i32,
    isbn: Vec<String>,
}

struct Catalog {
    movies: Vec<Movie>,
    shows: Vec<Show>,
    tracks: Vec<Track>,
    books: Vec<Book>,
    audiobooks: Vec<Value>,
    podcasts: Vec<Value>,
    lyrics: Vec<Value>,
    hits: Mutex<BTreeMap<String, usize>>,
}

fn s_of(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).map(ToString::to_string)
}

fn strs_of(v: &Value, k: &str) -> Vec<String> {
    v.get(k)
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(ToString::to_string))
                .collect()
        })
        .unwrap_or_default()
}

fn str_map(v: &Value, k: &str) -> HashMap<String, String> {
    v.get(k)
        .and_then(Value::as_object)
        .map(|o| {
            o.iter()
                .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
                .collect()
        })
        .unwrap_or_default()
}

impl Catalog {
    fn load(v: &Value) -> Self {
        let list = |k: &str| v[k].as_array().cloned().unwrap_or_default();
        let movies = list("movies")
            .iter()
            .enumerate()
            .map(|(i, m)| Movie {
                id: m["id"].as_i64().unwrap_or(100_000 + i as i64),
                title: s_of(m, "title").expect("movie title"),
                original: s_of(m, "original"),
                alt: strs_of(m, "alt"),
                year: m["year"].as_i64().expect("movie year") as i32,
                runtime: m["runtime"].as_i64().unwrap_or(100),
                pop: m["pop"].as_f64().unwrap_or(20.0),
                imdb: s_of(m, "imdb"),
            })
            .collect();
        let shows = list("shows")
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let mut seasons = BTreeMap::new();
                match &s["seasons"] {
                    Value::Array(a) => {
                        for (n, c) in a.iter().enumerate() {
                            seasons.insert(n as i32 + 1, c.as_i64().unwrap_or(0) as i32);
                        }
                    }
                    Value::Object(o) => {
                        for (n, c) in o {
                            seasons.insert(n.parse().unwrap(), c.as_i64().unwrap_or(0) as i32);
                        }
                    }
                    _ => {}
                }
                if let Some(sp) = s["specials"].as_i64() {
                    seasons.insert(0, sp as i32);
                }
                Show {
                    id: 200_000 + i as i64,
                    tvmaze_id: 300_000 + i as i64,
                    title: s_of(s, "title").expect("show title"),
                    original: s_of(s, "original"),
                    alt: strs_of(s, "alt"),
                    year: s["year"].as_i64().expect("show year") as i32,
                    seasons,
                    titles: str_map(s, "titles"),
                    airdates: str_map(s, "airdates"),
                    runtime: s["runtime"].as_i64().unwrap_or(45),
                    pop: s["pop"].as_f64().unwrap_or(20.0),
                    country: s_of(s, "country"),
                }
            })
            .collect();
        let mut album_ids: HashMap<(String, String), i64> = HashMap::new();
        let tracks = list("tracks")
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let artist = s_of(t, "artist").expect("track artist");
                let album = s_of(t, "album").expect("track album");
                let album_artist = s_of(t, "album_artist");
                let key = (
                    norm(album_artist.as_deref().unwrap_or(&artist)),
                    norm(&album),
                );
                let next = 500_000 + album_ids.len() as i64;
                let album_id = *album_ids.entry(key).or_insert(next);
                Track {
                    id: 400_000 + i as i64,
                    title: s_of(t, "title").expect("track title"),
                    artist,
                    album,
                    album_id,
                    album_artist,
                    record_type: s_of(t, "type").unwrap_or_else(|| "album".into()),
                    year: t["year"].as_i64().unwrap_or(2000) as i32,
                    duration: t["duration"].as_i64().unwrap_or(200),
                    pop: t["pop"].as_f64().unwrap_or(50.0),
                }
            })
            .collect();
        let books = list("books")
            .iter()
            .enumerate()
            .map(|(i, b)| Book {
                key: format!("/works/OL{}W", 900_000 + i),
                title: s_of(b, "title").expect("book title"),
                alt: strs_of(b, "alt"),
                authors: strs_of(b, "authors"),
                year: b["year"].as_i64().unwrap_or(2000) as i32,
                isbn: strs_of(b, "isbn"),
            })
            .collect();
        Self {
            movies,
            shows,
            tracks,
            books,
            audiobooks: list("audiobooks"),
            podcasts: list("podcasts"),
            lyrics: list("lyrics"),
            hits: Mutex::new(BTreeMap::new()),
        }
    }

    fn hit(&self, what: &str) {
        *self
            .hits
            .lock()
            .unwrap()
            .entry(what.to_string())
            .or_default() += 1;
    }

    fn take_hits(&self) -> BTreeMap<String, usize> {
        std::mem::take(&mut *self.hits.lock().unwrap())
    }

    fn movie(&self, id: i64) -> Option<&Movie> {
        self.movies.iter().find(|m| m.id == id)
    }

    fn show(&self, id: i64) -> Option<&Show> {
        self.shows.iter().find(|s| s.id == id)
    }

    fn show_tvmaze(&self, id: i64) -> Option<&Show> {
        self.shows.iter().find(|s| s.tvmaze_id == id)
    }
}

type Cat = State<Arc<Catalog>>;
type Q = Query<HashMap<String, String>>;

fn not_found() -> Response {
    (
        StatusCode::NOT_FOUND,
        Json(json!({"status_message": "not found"})),
    )
        .into_response()
}

/// Every query word appears among the name's words, the way the catalogs' searches behave: extra
/// release noise in a query finds nothing.
fn search_hit<'a>(query: &[String], mut names: impl Iterator<Item = &'a String>) -> bool {
    names.any(|n| subset(query, &tokens(n)))
}

fn exact_hit<'a>(query: &[String], mut names: impl Iterator<Item = &'a String>) -> bool {
    names.any(|n| tokens(n) == query)
}

fn tmdb_movie_json(m: &Movie) -> Value {
    json!({
        "id": m.id, "title": m.title, "original_title": m.original.clone().unwrap_or_else(|| m.title.clone()),
        "release_date": format!("{}-06-15", m.year), "overview": "", "popularity": m.pop,
        "poster_path": null, "backdrop_path": null,
    })
}

fn tmdb_show_json(s: &Show) -> Value {
    json!({
        "id": s.id, "name": s.title, "original_name": s.original.clone().unwrap_or_else(|| s.title.clone()),
        "first_air_date": format!("{}-01-01", s.year), "overview": "", "popularity": s.pop,
        "poster_path": null, "backdrop_path": null,
        "origin_country": s.country.iter().collect::<Vec<_>>(),
    })
}

async fn tmdb_search_movie(State(c): Cat, Query(q): Q) -> Response {
    c.hit("tmdb search/movie");
    let query = tokens(q.get("query").map(String::as_str).unwrap_or(""));
    let year: Option<i32> = q.get("year").and_then(|y| y.parse().ok());
    let mut found: Vec<&Movie> = c
        .movies
        .iter()
        .filter(|m| {
            search_hit(
                &query,
                std::iter::once(&m.title)
                    .chain(m.original.iter())
                    .chain(m.alt.iter()),
            )
        })
        .filter(|m| year.is_none_or(|y| m.year == y))
        .collect();
    found.sort_by(|a, b| {
        let ea = exact_hit(&query, std::iter::once(&a.title).chain(a.alt.iter()));
        let eb = exact_hit(&query, std::iter::once(&b.title).chain(b.alt.iter()));
        eb.cmp(&ea).then(b.pop.total_cmp(&a.pop))
    });
    let results: Vec<Value> = found.into_iter().take(20).map(tmdb_movie_json).collect();
    Json(json!({"page": 1, "results": results})).into_response()
}

async fn tmdb_search_tv(State(c): Cat, Query(q): Q) -> Response {
    c.hit("tmdb search/tv");
    let query = tokens(q.get("query").map(String::as_str).unwrap_or(""));
    let year: Option<i32> = q.get("first_air_date_year").and_then(|y| y.parse().ok());
    let mut found: Vec<&Show> = c
        .shows
        .iter()
        .filter(|s| search_hit(&query, s.names()))
        .filter(|s| year.is_none_or(|y| s.year == y))
        .collect();
    found.sort_by(|a, b| {
        let ea = exact_hit(&query, std::iter::once(&a.title).chain(a.alt.iter()));
        let eb = exact_hit(&query, std::iter::once(&b.title).chain(b.alt.iter()));
        eb.cmp(&ea).then(b.pop.total_cmp(&a.pop))
    });
    let results: Vec<Value> = found.into_iter().take(20).map(tmdb_show_json).collect();
    Json(json!({"page": 1, "results": results})).into_response()
}

async fn tmdb_movie(State(c): Cat, UrlPath(id): UrlPath<i64>) -> Response {
    c.hit("tmdb movie");
    let Some(m) = c.movie(id) else {
        return not_found();
    };
    let mut v = tmdb_movie_json(m);
    v["runtime"] = json!(m.runtime);
    v["vote_average"] = json!(7.0);
    v["genres"] = json!([]);
    v["release_dates"] = json!({"results": []});
    v["belongs_to_collection"] = Value::Null;
    v["imdb_id"] = json!(m.imdb);
    Json(v).into_response()
}

fn tmdb_episode_json(s: &Show, season: i32, e: i32) -> Value {
    json!({
        "id": s.episode_id(season, e), "name": s.episode_title(season, e), "overview": "",
        "air_date": s.airdate(season, e), "season_number": season, "episode_number": e,
        "runtime": s.runtime, "still_path": null,
    })
}

async fn tmdb_tv(State(c): Cat, UrlPath(id): UrlPath<i64>) -> Response {
    c.hit("tmdb tv");
    let Some(s) = c.show(id) else {
        return not_found();
    };
    let mut v = tmdb_show_json(s);
    v["vote_average"] = json!(7.5);
    v["status"] = json!("Ended");
    v["genres"] = json!([]);
    v["content_ratings"] = json!({"results": []});
    v["episode_run_time"] = json!([s.runtime]);
    v["seasons"] = s
        .seasons
        .iter()
        .map(|(n, count)| json!({"season_number": n, "episode_count": count, "name": if *n == 0 { "Specials".to_string() } else { format!("Season {n}") }}))
        .collect();
    v["number_of_seasons"] = json!(s.seasons.keys().filter(|n| **n > 0).count());
    v["number_of_episodes"] = json!(s
        .seasons
        .iter()
        .filter(|(n, _)| **n > 0)
        .map(|(_, c)| c)
        .sum::<i32>());
    Json(v).into_response()
}

async fn tmdb_season(State(c): Cat, UrlPath((id, season)): UrlPath<(i64, i32)>) -> Response {
    c.hit("tmdb season");
    let Some(s) = c.show(id) else {
        return not_found();
    };
    let count = s.episode_count(season);
    if count == 0 {
        return not_found();
    }
    let episodes: Vec<Value> = (1..=count)
        .map(|e| tmdb_episode_json(s, season, e))
        .collect();
    Json(json!({"season_number": season, "episodes": episodes})).into_response()
}

async fn tmdb_episode(
    State(c): Cat,
    UrlPath((id, season, e)): UrlPath<(i64, i32, i32)>,
) -> Response {
    c.hit("tmdb episode");
    let Some(s) = c.show(id) else {
        return not_found();
    };
    if e < 1 || e > s.episode_count(season) {
        return not_found();
    }
    Json(tmdb_episode_json(s, season, e)).into_response()
}

async fn tmdb_find(State(c): Cat, UrlPath(ext): UrlPath<String>) -> Response {
    c.hit("tmdb find");
    let movies: Vec<Value> = c
        .movies
        .iter()
        .filter(|m| m.imdb.as_deref() == Some(ext.as_str()))
        .map(tmdb_movie_json)
        .collect();
    Json(json!({"movie_results": movies, "tv_results": [], "tv_episode_results": []}))
        .into_response()
}

/// TMDB's other names for a title: the catalog's original and alternate titles.
fn tmdb_alt_titles<'a>(names: impl Iterator<Item = &'a String>) -> Vec<Value> {
    names
        .map(|n| json!({"iso_3166_1": "US", "title": n, "type": ""}))
        .collect()
}

async fn tmdb_movie_alternative_titles(State(c): Cat, UrlPath(id): UrlPath<i64>) -> Response {
    c.hit("tmdb movie alternative_titles");
    let Some(m) = c.movie(id) else {
        return not_found();
    };
    let titles = tmdb_alt_titles(m.original.iter().chain(m.alt.iter()));
    Json(json!({"id": id, "titles": titles})).into_response()
}

async fn tmdb_tv_alternative_titles(State(c): Cat, UrlPath(id): UrlPath<i64>) -> Response {
    c.hit("tmdb tv alternative_titles");
    let Some(s) = c.show(id) else {
        return not_found();
    };
    let results = tmdb_alt_titles(s.original.iter().chain(s.alt.iter()));
    Json(json!({"id": id, "results": results})).into_response()
}

async fn tvmaze_akas(State(c): Cat, UrlPath(id): UrlPath<i64>) -> Response {
    c.hit("tvmaze akas");
    let Some(s) = c.show_tvmaze(id) else {
        return not_found();
    };
    let akas: Vec<Value> = s
        .original
        .iter()
        .chain(s.alt.iter())
        .map(|n| json!({"name": n, "country": null}))
        .collect();
    Json(Value::Array(akas)).into_response()
}

fn tvmaze_show_json(s: &Show) -> Value {
    json!({
        "id": s.tvmaze_id, "name": s.title, "premiered": format!("{}-01-01", s.year),
        "summary": "", "status": "Ended", "genres": [], "rating": {"average": 7.5}, "image": null,
        "network": s.country.as_ref().map(|c| json!({"name": "Network", "country": {"code": c}})),
    })
}

fn tvmaze_episode_json(s: &Show, season: i32, e: i32) -> Value {
    json!({
        "id": s.episode_id(season, e), "name": s.episode_title(season, e), "season": season,
        "number": e, "airdate": s.airdate(season, e), "runtime": s.runtime, "summary": "",
        "image": null,
    })
}

fn tvmaze_search<'a>(c: &'a Catalog, q: &str) -> Vec<&'a Show> {
    let query = tokens(q);
    let mut found: Vec<&Show> = c
        .shows
        .iter()
        .filter(|s| search_hit(&query, s.names()))
        .collect();
    found.sort_by(|a, b| {
        let ea = exact_hit(&query, a.names());
        let eb = exact_hit(&query, b.names());
        eb.cmp(&ea).then(b.pop.total_cmp(&a.pop))
    });
    found
}

async fn tvmaze_search_shows(State(c): Cat, Query(q): Q) -> Response {
    c.hit("tvmaze search");
    let hits: Vec<Value> = tvmaze_search(&c, q.get("q").map(String::as_str).unwrap_or(""))
        .into_iter()
        .take(10)
        .map(|s| json!({"score": 1.0, "show": tvmaze_show_json(s)}))
        .collect();
    Json(Value::Array(hits)).into_response()
}

async fn tvmaze_singlesearch(State(c): Cat, Query(q): Q) -> Response {
    c.hit("tvmaze singlesearch");
    match tvmaze_search(&c, q.get("q").map(String::as_str).unwrap_or("")).first() {
        Some(s) => Json(tvmaze_show_json(s)).into_response(),
        None => not_found(),
    }
}

async fn tvmaze_show(State(c): Cat, UrlPath(id): UrlPath<i64>) -> Response {
    c.hit("tvmaze show");
    match c.show_tvmaze(id) {
        Some(s) => Json(tvmaze_show_json(s)).into_response(),
        None => not_found(),
    }
}

async fn tvmaze_images(State(c): Cat, UrlPath(_id): UrlPath<i64>) -> Response {
    c.hit("tvmaze images");
    Json(json!([])).into_response()
}

async fn tvmaze_episode_by_number(
    State(c): Cat,
    UrlPath(id): UrlPath<i64>,
    Query(q): Q,
) -> Response {
    c.hit("tvmaze episodebynumber");
    let Some(s) = c.show_tvmaze(id) else {
        return not_found();
    };
    let season: i32 = q.get("season").and_then(|v| v.parse().ok()).unwrap_or(-1);
    let number: i32 = q.get("number").and_then(|v| v.parse().ok()).unwrap_or(-1);
    if number < 1 || number > s.episode_count(season) {
        return not_found();
    }
    Json(tvmaze_episode_json(s, season, number)).into_response()
}

async fn tvmaze_episodes_by_date(
    State(c): Cat,
    UrlPath(id): UrlPath<i64>,
    Query(q): Q,
) -> Response {
    c.hit("tvmaze episodesbydate");
    let Some(s) = c.show_tvmaze(id) else {
        return not_found();
    };
    let date = q.get("date").cloned().unwrap_or_default();
    let found: Vec<Value> = s
        .seasons
        .iter()
        .flat_map(|(season, count)| (1..=*count).map(move |e| (*season, e)))
        .filter(|(season, e)| s.airdate(*season, *e) == date)
        .map(|(season, e)| tvmaze_episode_json(s, season, e))
        .collect();
    if found.is_empty() {
        not_found()
    } else {
        Json(Value::Array(found)).into_response()
    }
}

async fn tvmaze_episodes(State(c): Cat, UrlPath(id): UrlPath<i64>, Query(q): Q) -> Response {
    c.hit("tvmaze episodes");
    let Some(s) = c.show_tvmaze(id) else {
        return not_found();
    };
    let specials = q.get("specials").is_some_and(|v| v == "1");
    let all: Vec<Value> = s
        .seasons
        .iter()
        .filter(|(season, _)| specials || **season > 0)
        .flat_map(|(season, count)| (1..=*count).map(move |e| (*season, e)))
        .map(|(season, e)| tvmaze_episode_json(s, season, e))
        .collect();
    Json(Value::Array(all)).into_response()
}

/// `artist:"A" track:"T"` or free text.
fn deezer_query(q: &str) -> (Option<String>, Option<String>, String) {
    let quoted = |key: &str| -> Option<String> {
        let start = q.find(&format!("{key}:\""))? + key.len() + 2;
        let end = q[start..].find('"')? + start;
        Some(q[start..end].to_string())
    };
    (quoted("artist"), quoted("track"), q.to_string())
}

fn deezer_track_json(t: &Track) -> Value {
    json!({
        "id": t.id, "title": t.title, "duration": t.duration,
        "artist": {"name": t.artist, "picture_xl": null},
        "album": {"id": t.album_id, "title": t.album, "cover_xl": null},
    })
}

async fn deezer_search(State(c): Cat, Query(q): Q) -> Response {
    c.hit("deezer search");
    let raw = q.get("q").cloned().unwrap_or_default();
    let (artist, track, text) = deezer_query(&raw);
    let mut found: Vec<&Track> = c
        .tracks
        .iter()
        .filter(|t| match (&artist, &track) {
            (Some(a), Some(tr)) => {
                let (qa, ta) = (tokens(a), tokens(&t.artist));
                (subset(&qa, &ta) || subset(&ta, &qa)) && subset(&tokens(tr), &tokens(&t.title))
            }
            _ => subset(
                &tokens(&text),
                &tokens(&format!("{} {}", t.artist, t.title)),
            ),
        })
        .collect();
    let wanted_title = track.clone().unwrap_or(text.clone());
    found.sort_by(|a, b| {
        let ea = tokens(&a.title) == tokens(&wanted_title);
        let eb = tokens(&b.title) == tokens(&wanted_title);
        eb.cmp(&ea).then(b.pop.total_cmp(&a.pop))
    });
    let data: Vec<Value> = found.into_iter().take(10).map(deezer_track_json).collect();
    Json(json!({"data": data, "total": data.len()})).into_response()
}

async fn deezer_search_artist(State(c): Cat, Query(q): Q) -> Response {
    c.hit("deezer search/artist");
    let query = tokens(q.get("q").map(String::as_str).unwrap_or(""));
    let mut names: Vec<&String> = c
        .tracks
        .iter()
        .map(|t| &t.artist)
        .filter(|a| subset(&query, &tokens(a)))
        .collect();
    names.dedup();
    let data: Vec<Value> = names
        .into_iter()
        .map(|n| json!({"name": n, "picture_xl": null}))
        .collect();
    Json(json!({"data": data})).into_response()
}

async fn deezer_album(State(c): Cat, UrlPath(id): UrlPath<i64>) -> Response {
    c.hit("deezer album");
    let Some(t) = c.tracks.iter().find(|t| t.album_id == id) else {
        return not_found();
    };
    Json(json!({
        "id": id, "title": t.album, "release_date": format!("{}-01-01", t.year),
        "record_type": t.record_type,
        "artist": {"name": t.album_artist.clone().unwrap_or_else(|| t.artist.clone())},
        "genres": {"data": []},
    }))
    .into_response()
}

async fn itunes_search(State(c): Cat, Query(q): Q) -> Response {
    let podcast = q.get("media").is_some_and(|m| m == "podcast")
        || q.get("entity").is_some_and(|e| e == "podcast");
    if !podcast {
        c.hit("itunes search");
        return Json(json!({"resultCount": 0, "results": []})).into_response();
    }
    c.hit("itunes podcast search");
    let query = tokens(q.get("term").map(String::as_str).unwrap_or(""));
    let results: Vec<Value> = c
        .podcasts
        .iter()
        .enumerate()
        .filter(|(_, p)| {
            let mut names = vec![s_of(p, "title").unwrap_or_default()];
            names.extend(strs_of(p, "alt"));
            search_hit(&query, names.iter())
        })
        .map(|(i, p)| {
            json!({
                "wrapperType": "track", "kind": "podcast", "collectionId": 700_000 + i,
                "trackId": 700_000 + i, "collectionName": s_of(p, "title"),
                "trackName": s_of(p, "title"), "artistName": s_of(p, "author"),
                "feedUrl": null, "artworkUrl600": null, "primaryGenreName": "Podcasts",
            })
        })
        .collect();
    Json(json!({"resultCount": results.len(), "results": results})).into_response()
}

async fn musicbrainz_empty(State(c): Cat) -> Response {
    c.hit("musicbrainz");
    Json(json!({"count": 0, "recordings": [], "releases": []})).into_response()
}

async fn openlibrary_search(State(c): Cat, Query(q): Q) -> Response {
    c.hit("openlibrary search");
    let raw_q = q.get("q").cloned().unwrap_or_default();
    let found: Vec<&Book> = if let Some(isbn) = raw_q.strip_prefix("isbn:") {
        c.books
            .iter()
            .filter(|b| b.isbn.iter().any(|i| i == isbn))
            .collect()
    } else {
        let title = tokens(q.get("title").unwrap_or(&raw_q));
        let author = q.get("author").map(|a| tokens(a));
        c.books
            .iter()
            .filter(|b| search_hit(&title, std::iter::once(&b.title).chain(b.alt.iter())))
            .filter(|b| match &author {
                Some(a) => b
                    .authors
                    .iter()
                    .any(|n| tokens(n).iter().any(|t| a.contains(t))),
                None => true,
            })
            .collect()
    };
    let docs: Vec<Value> = found
        .into_iter()
        .take(10)
        .map(|b| {
            json!({
                "key": b.key, "title": b.title, "author_name": b.authors,
                "first_publish_year": b.year, "cover_i": null, "isbn": b.isbn,
            })
        })
        .collect();
    Json(json!({"numFound": docs.len(), "docs": docs})).into_response()
}

async fn audnexus_book(State(c): Cat, UrlPath(asin): UrlPath<String>) -> Response {
    c.hit("audnexus book");
    let Some(b) = c
        .audiobooks
        .iter()
        .find(|b| s_of(b, "asin").as_deref() == Some(asin.as_str()))
    else {
        return not_found();
    };
    let people = |k: &str| -> Vec<Value> {
        strs_of(b, k)
            .into_iter()
            .map(|n| json!({"name": n}))
            .collect()
    };
    Json(json!({
        "asin": asin, "title": s_of(b, "title"), "authors": people("authors"),
        "narrators": people("narrators"),
        "seriesPrimary": s_of(b, "series").map(|s| json!({"name": s, "position": b["series_index"].to_string()})),
        "releaseDate": b["year"].as_i64().map(|y| format!("{y}-01-01T00:00:00.000Z")),
        "runtimeLengthMin": b["runtime_min"], "image": null, "summary": "",
    }))
    .into_response()
}

/// Audible's catalog search: every title word in the book's title, and an author's words among
/// the book's authors when one is given, as the real search behaves.
async fn audible_search(State(c): Cat, Query(q): Q) -> Response {
    c.hit("audible search");
    let title = tokens(q.get("title").map(String::as_str).unwrap_or(""));
    let author = q.get("author").map(|a| tokens(a));
    let products: Vec<Value> = c
        .audiobooks
        .iter()
        .filter(|b| {
            let t = s_of(b, "title").unwrap_or_default();
            search_hit(&title, std::iter::once(&t))
        })
        .filter(|b| match &author {
            Some(a) => strs_of(b, "authors")
                .iter()
                .any(|n| tokens(n).iter().any(|t| a.contains(t))),
            None => true,
        })
        .take(10)
        .map(|b| {
            let people = |k: &str| -> Vec<Value> {
                strs_of(b, k)
                    .into_iter()
                    .map(|n| json!({"name": n}))
                    .collect()
            };
            json!({
                "asin": s_of(b, "asin"), "title": s_of(b, "title"),
                "authors": people("authors"), "narrators": people("narrators"),
                "runtime_length_min": b["runtime_min"],
                "release_date": b["year"].as_i64().map(|y| format!("{y}-01-01")),
            })
        })
        .collect();
    Json(json!({"products": products, "total_results": products.len()})).into_response()
}

async fn audnexus_chapters(State(c): Cat) -> Response {
    c.hit("audnexus chapters");
    not_found()
}

async fn lrclib_search(State(c): Cat) -> Response {
    c.hit("lrclib search");
    Json(json!([])).into_response()
}

async fn lrclib_get(State(c): Cat, Query(q): Q) -> Response {
    c.hit("lrclib get");
    let artist = tokens(q.get("artist_name").map(String::as_str).unwrap_or(""));
    let track = tokens(q.get("track_name").map(String::as_str).unwrap_or(""));
    match c.lyrics.iter().find(|l| {
        tokens(&s_of(l, "artist").unwrap_or_default()) == artist
            && tokens(&s_of(l, "title").unwrap_or_default()) == track
    }) {
        Some(l) => Json(json!({
            "id": 1, "trackName": s_of(l, "title"), "artistName": s_of(l, "artist"),
            "syncedLyrics": s_of(l, "synced"), "plainLyrics": null, "instrumental": false,
        }))
        .into_response(),
        None => not_found(),
    }
}

async fn unknown_route(State(c): Cat, uri: Uri) -> Response {
    c.hit(&format!("unmocked {}", uri.path()));
    not_found()
}

async fn start_mock(catalog: Arc<Catalog>) -> String {
    let app = Router::new()
        .route("/tmdb/search/movie", get(tmdb_search_movie))
        .route("/tmdb/search/tv", get(tmdb_search_tv))
        .route("/tmdb/movie/{id}", get(tmdb_movie))
        .route("/tmdb/tv/{id}", get(tmdb_tv))
        .route("/tmdb/tv/{id}/season/{season}", get(tmdb_season))
        .route(
            "/tmdb/tv/{id}/season/{season}/episode/{episode}",
            get(tmdb_episode),
        )
        .route("/tmdb/find/{ext}", get(tmdb_find))
        .route(
            "/tmdb/movie/{id}/alternative_titles",
            get(tmdb_movie_alternative_titles),
        )
        .route(
            "/tmdb/tv/{id}/alternative_titles",
            get(tmdb_tv_alternative_titles),
        )
        .route("/tvmaze/search/shows", get(tvmaze_search_shows))
        .route("/tvmaze/singlesearch/shows", get(tvmaze_singlesearch))
        .route("/tvmaze/shows/{id}", get(tvmaze_show))
        .route("/tvmaze/shows/{id}/images", get(tvmaze_images))
        .route(
            "/tvmaze/shows/{id}/episodebynumber",
            get(tvmaze_episode_by_number),
        )
        .route(
            "/tvmaze/shows/{id}/episodesbydate",
            get(tvmaze_episodes_by_date),
        )
        .route("/tvmaze/shows/{id}/episodes", get(tvmaze_episodes))
        .route("/tvmaze/shows/{id}/akas", get(tvmaze_akas))
        .route("/deezer/search", get(deezer_search))
        .route("/deezer/search/artist", get(deezer_search_artist))
        .route("/deezer/album/{id}", get(deezer_album))
        .route("/itunes/search", get(itunes_search))
        .route("/mb/recording", get(musicbrainz_empty))
        .route("/mb/release", get(musicbrainz_empty))
        .route("/ol/search.json", get(openlibrary_search))
        .route("/audnexus/books/{asin}", get(audnexus_book))
        .route("/audnexus/books/{asin}/chapters", get(audnexus_chapters))
        .route("/audible/1.0/catalog/products", get(audible_search))
        .route("/lrclib/api/search", get(lrclib_search))
        .route("/lrclib/api/get", get(lrclib_get))
        .fallback(unknown_route)
        .with_state(catalog);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    format!("http://{addr}")
}

// ---------------------------------------------------------------------------------------------
// Outcomes
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, sqlx::FromRow)]
struct ObjRow {
    id: Uuid,
    relative_path: String,
    processing_state: String,
    processing_error: Option<String>,
}

#[derive(Debug, Clone, sqlx::FromRow)]
struct FileRow {
    source_object_id: Uuid,
    item_id: Uuid,
    role: String,
}

#[derive(Debug, Clone, sqlx::FromRow)]
struct ItemRow {
    id: Uuid,
    parent_id: Option<Uuid>,
    item_kind: String,
    title: String,
    year: Option<i32>,
    ep_season: Option<i32>,
    ep_number: Option<i32>,
    artist_name: Option<String>,
    album_name: Option<String>,
    has_lrc: Option<bool>,
    ab_author: Option<String>,
    narrator: Option<String>,
    ab_series: Option<String>,
    show_name: Option<String>,
    eb_author: Option<String>,
}

struct World {
    objects: HashMap<String, ObjRow>,
    files: HashMap<Uuid, Vec<FileRow>>,
    items: HashMap<Uuid, ItemRow>,
    pending: HashMap<Uuid, PendingObjectDto>,
}

impl World {
    async fn load(h: &Harness) -> Self {
        let pool: &PgPool = h.worker.state.db.pool();
        let objs: Vec<ObjRow> = sqlx::query_as(
            "SELECT id, relative_path, processing_state, processing_error FROM source_objects WHERE source_id = $1",
        )
        .bind(h.source.id)
        .fetch_all(pool)
        .await
        .unwrap();
        let files: Vec<FileRow> = sqlx::query_as(
            "SELECT mf.source_object_id, mf.item_id, mf.role FROM media_files mf
             JOIN source_objects so ON so.id = mf.source_object_id WHERE so.source_id = $1",
        )
        .bind(h.source.id)
        .fetch_all(pool)
        .await
        .unwrap();
        let items: Vec<ItemRow> = sqlx::query_as(
            "SELECT mi.id, mi.parent_id, mi.item_kind, mi.title, mi.year,
                    ed.season_number AS ep_season, ed.episode_number AS ep_number,
                    mtd.artist_name, mtd.album_name,
                    (mtd.lyrics_lrc IS NOT NULL AND mtd.lyrics_lrc <> '') AS has_lrc,
                    ad.author AS ab_author, ad.narrator, ad.series_name AS ab_series,
                    ped.show_name, ebd.author AS eb_author
             FROM media_items mi
             LEFT JOIN episode_details ed ON ed.item_id = mi.id
             LEFT JOIN music_track_details mtd ON mtd.item_id = mi.id
             LEFT JOIN audiobook_details ad ON ad.item_id = mi.id
             LEFT JOIN podcast_episode_details ped ON ped.item_id = mi.id
             LEFT JOIN ebook_details ebd ON ebd.item_id = mi.id
             WHERE mi.library_id = $1",
        )
        .bind(h.library.id)
        .fetch_all(pool)
        .await
        .unwrap();
        let pending: Vec<PendingObjectDto> = h.get("/api/v1/pending").await;
        let mut by_obj: HashMap<Uuid, Vec<FileRow>> = HashMap::new();
        for f in files {
            by_obj.entry(f.source_object_id).or_default().push(f);
        }
        Self {
            objects: objs
                .into_iter()
                .map(|o| (o.relative_path.clone(), o))
                .collect(),
            files: by_obj,
            items: items.into_iter().map(|i| (i.id, i)).collect(),
            pending: pending
                .into_iter()
                .map(|p| (p.source_object_id, p))
                .collect(),
        }
    }

    fn parent(&self, item: &ItemRow) -> Option<&ItemRow> {
        item.parent_id.and_then(|p| self.items.get(&p))
    }

    /// The series an episode belongs to (episode → season → series).
    fn series_of(&self, ep: &ItemRow) -> Option<&ItemRow> {
        let mut cur = self.parent(ep);
        while let Some(i) = cur {
            if i.item_kind == "series" {
                return Some(i);
            }
            cur = self.parent(i);
        }
        None
    }

    fn album_of(&self, track: &ItemRow) -> Option<String> {
        self.parent(track)
            .filter(|p| p.item_kind == "album")
            .map(|p| p.title.clone())
            .or_else(|| track.album_name.clone())
    }

    fn show_of(&self, ep: &ItemRow) -> Option<String> {
        ep.show_name.clone().or_else(|| {
            self.parent(ep)
                .filter(|p| p.item_kind == "podcast_show")
                .map(|p| p.title.clone())
        })
    }

    /// Titles of the item and everything above it.
    fn lineage(&self, item: &ItemRow) -> Vec<String> {
        let mut out = vec![item.title.clone()];
        let mut cur = self.parent(item);
        while let Some(i) = cur {
            out.push(i.title.clone());
            cur = self.parent(i);
        }
        out
    }

    fn describe(&self, item: &ItemRow) -> String {
        match item.item_kind.as_str() {
            "movie" => format!(
                "movie \"{}\"{}",
                item.title,
                item.year.map(|y| format!(" ({y})")).unwrap_or_default()
            ),
            "episode" => {
                let series = self.series_of(item);
                format!(
                    "episode \"{}\"{} S{:02}E{:02} \"{}\"",
                    series.map_or("?", |s| s.title.as_str()),
                    series
                        .and_then(|s| s.year)
                        .map(|y| format!(" ({y})"))
                        .unwrap_or_default(),
                    item.ep_season.unwrap_or(-1),
                    item.ep_number.unwrap_or(-1),
                    item.title
                )
            }
            "track" => format!(
                "track \"{} - {}\" [{}]",
                item.artist_name.as_deref().unwrap_or("?"),
                item.title,
                self.album_of(item).unwrap_or_else(|| "?".into())
            ),
            "audiobook" => format!(
                "audiobook \"{}\" by {}",
                item.title,
                item.ab_author.as_deref().unwrap_or("?")
            ),
            "podcast_episode" => format!(
                "podcast \"{}\": \"{}\"",
                self.show_of(item).unwrap_or_else(|| "?".into()),
                item.title
            ),
            "ebook" => format!(
                "ebook \"{}\" by {}",
                item.title,
                item.eb_author.as_deref().unwrap_or("?")
            ),
            other => format!("{other} \"{}\"", item.title),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Bucket {
    Correct,
    Incomplete,
    Pending,
    Wrong,
    Missing,
}

impl Bucket {
    const ALL: [Bucket; 5] = [
        Bucket::Correct,
        Bucket::Incomplete,
        Bucket::Pending,
        Bucket::Wrong,
        Bucket::Missing,
    ];

    fn name(self) -> &'static str {
        match self {
            Bucket::Correct => "correct",
            Bucket::Incomplete => "incomplete",
            Bucket::Pending => "pending",
            Bucket::Wrong => "wrong",
            Bucket::Missing => "missing",
        }
    }
}

struct Graded {
    bucket: Bucket,
    note: String,
    item: Option<Uuid>,
}

const CATALOG_KINDS: &[&str] = &[
    "movie",
    "episode",
    "track",
    "audiobook",
    "podcast_episode",
    "ebook",
    "series",
    "season",
    "album",
    "artist",
    "podcast_show",
];

fn own_roles(role: &str) -> bool {
    matches!(role, "primary" | "version" | "audiobook_part")
}

/// Compares what was filed with what was expected: conflicts make it wrong, gaps incomplete.
#[derive(Default)]
struct Check {
    conflicts: Vec<String>,
    gaps: Vec<String>,
}

impl Check {
    fn text(
        &mut self,
        what: &str,
        expected: &str,
        actual: Option<&str>,
        same: fn(&str, &str) -> bool,
    ) {
        match real(actual) {
            None => self.gaps.push(format!("no {what}")),
            Some(a) if same(expected, a) => {}
            Some(a) => self
                .conflicts
                .push(format!("{what} \"{a}\" ≠ \"{expected}\"")),
        }
    }

    fn year(&mut self, what: &str, expected: i32, actual: Option<i32>) {
        match actual {
            None => self.gaps.push(format!("no {what}")),
            Some(a) if a == expected => {}
            Some(a) => self.conflicts.push(format!("{what} {a} ≠ {expected}")),
        }
    }
}

fn grade(fx: &Fixture, w: &World) -> Graded {
    let g = |bucket, note: String, item| Graded { bucket, note, item };
    let Some(obj) = w.objects.get(&fx.path) else {
        return match fx.expect {
            Expect::Ignore => g(Bucket::Correct, "not listed".into(), None),
            _ => g(
                Bucket::Missing,
                "the scan never listed the file".into(),
                None,
            ),
        };
    };
    let rows: &[FileRow] = w.files.get(&obj.id).map(Vec::as_slice).unwrap_or(&[]);
    let own: Vec<&ItemRow> = rows
        .iter()
        .filter(|f| own_roles(&f.role))
        .filter_map(|f| w.items.get(&f.item_id))
        .collect();
    let filed: Vec<&ItemRow> = own
        .iter()
        .copied()
        .filter(|i| CATALOG_KINDS.contains(&i.item_kind.as_str()))
        .collect();
    let pending = w.pending.get(&obj.id);
    let pending_note = || {
        pending
            .map(|p| {
                format!(
                    "in Pending as {} \"{}\"{}",
                    p.item_kind
                        .map_or("?".to_string(), |k| format!("{k:?}").to_lowercase()),
                    p.guess_title.as_deref().unwrap_or("?"),
                    p.top_suggestion
                        .as_ref()
                        .map(|s| format!(", suggests \"{}\"", s.title))
                        .unwrap_or_default()
                )
            })
            .unwrap_or_default()
    };
    let filed_note = || {
        filed
            .iter()
            .map(|i| w.describe(i))
            .collect::<Vec<_>>()
            .join(" + ")
    };
    let missing_note = || {
        format!(
            "state {}{}",
            obj.processing_state,
            obj.processing_error
                .as_ref()
                .map(|e| format!(": {e}"))
                .unwrap_or_default()
        )
    };

    match &fx.expect {
        Expect::Pending => {
            if pending.is_some() {
                g(Bucket::Correct, pending_note(), None)
            } else if !filed.is_empty() {
                g(Bucket::Wrong, format!("filed as {}", filed_note()), None)
            } else {
                g(Bucket::Missing, missing_note(), None)
            }
        }
        Expect::Ignore => {
            if pending.is_some() {
                g(Bucket::Pending, pending_note(), None)
            } else if !own.is_empty() {
                let what = own
                    .iter()
                    .map(|i| w.describe(i))
                    .collect::<Vec<_>>()
                    .join(" + ");
                g(Bucket::Wrong, format!("filed as {what}"), None)
            } else {
                g(Bucket::Correct, String::new(), None)
            }
        }
        Expect::Sub { parent } => {
            let attached: Vec<&ItemRow> = rows
                .iter()
                .filter(|f| f.role == "subtitle")
                .filter_map(|f| w.items.get(&f.item_id))
                .collect();
            if attached
                .iter()
                .any(|i| w.lineage(i).iter().any(|t| same_title(parent, t)))
            {
                g(
                    Bucket::Correct,
                    String::new(),
                    attached.first().map(|i| i.id),
                )
            } else if pending.is_some() {
                g(Bucket::Pending, pending_note(), None)
            } else if let Some(i) = attached.first() {
                g(
                    Bucket::Wrong,
                    format!("attached to {}", w.describe(i)),
                    None,
                )
            } else if !own.is_empty() {
                g(Bucket::Wrong, format!("filed as {}", filed_note()), None)
            } else {
                g(Bucket::Missing, missing_note(), None)
            }
        }
        Expect::Extra { parent } => {
            let extras: Vec<&ItemRow> = rows
                .iter()
                .filter_map(|f| w.items.get(&f.item_id).map(|i| (f, i)))
                .filter(|(f, i)| f.role == "extra" || i.item_kind == "extra")
                .map(|(_, i)| i)
                .collect();
            if extras
                .iter()
                .any(|i| w.lineage(i).iter().any(|t| same_title(parent, t)))
            {
                g(Bucket::Correct, String::new(), extras.first().map(|i| i.id))
            } else if pending.is_some() {
                g(Bucket::Pending, pending_note(), None)
            } else if !filed.is_empty() {
                g(Bucket::Wrong, format!("filed as {}", filed_note()), None)
            } else {
                g(Bucket::Missing, missing_note(), None)
            }
        }
        expect => {
            if pending.is_some() {
                return g(Bucket::Pending, pending_note(), None);
            }
            let want_kind = match expect {
                Expect::Movie { .. } => "movie",
                Expect::Episode { .. } => "episode",
                Expect::Track { .. } => "track",
                Expect::Audiobook { .. } => "audiobook",
                Expect::Podcast { .. } => "podcast_episode",
                _ => "ebook",
            };
            let matching: Vec<&ItemRow> = filed
                .iter()
                .copied()
                .filter(|i| i.item_kind == want_kind)
                .collect();
            let Some(first) = matching.first().copied() else {
                return if filed.is_empty() {
                    g(Bucket::Missing, missing_note(), None)
                } else {
                    g(Bucket::Wrong, format!("filed as {}", filed_note()), None)
                };
            };
            let mut c = Check::default();
            match expect {
                Expect::Movie { title, year } => {
                    c.text("title", title, Some(&first.title), same_title);
                    c.year("year", *year, first.year);
                }
                Expect::Episode {
                    series,
                    season,
                    episodes,
                } => {
                    let mut covered = BTreeSet::new();
                    for ep in &matching {
                        let s = w.series_of(ep);
                        c.text("series", series, s.map(|s| s.title.as_str()), same_title);
                        if let Some(y) = fx.opts.get("year").and_then(|y| y.parse().ok()) {
                            c.year("series year", y, s.and_then(|s| s.year));
                        }
                        match ep.ep_season {
                            Some(s) if s == *season => {}
                            Some(s) => c.conflicts.push(format!("season {s} ≠ {season}")),
                            None => c.gaps.push("no season".into()),
                        }
                        if let Some(n) = ep.ep_number {
                            if !episodes.contains(&n) {
                                c.conflicts.push(format!("episode {n} ∉ {episodes:?}"));
                            }
                            covered.insert(n);
                        }
                    }
                    let left: Vec<i32> = episodes
                        .iter()
                        .copied()
                        .filter(|e| !covered.contains(e))
                        .collect();
                    if !left.is_empty() {
                        c.gaps.push(format!("doesn't cover episode(s) {left:?}"));
                    }
                    c.conflicts.dedup();
                    c.gaps.dedup();
                }
                Expect::Track {
                    artist,
                    title,
                    album,
                } => {
                    c.text("artist", artist, first.artist_name.as_deref(), same_name);
                    c.text("title", title, Some(&first.title), same_title);
                    if let Some(a) = album {
                        c.text("album", a, w.album_of(first).as_deref(), same_title);
                    }
                    if fx.opts.get("lyrics").is_some_and(|l| l == "synced")
                        && first.has_lrc != Some(true)
                    {
                        c.gaps.push("no synced lyrics".into());
                    }
                }
                Expect::Audiobook { author, title } => {
                    c.text("title", title, Some(&first.title), same_title_loose);
                    c.text("author", author, first.ab_author.as_deref(), same_name);
                    if let Some(n) = fx.opts.get("narrator") {
                        c.text("narrator", n, first.narrator.as_deref(), same_name);
                    }
                    if let Some(s) = fx.opts.get("series") {
                        c.text("series", s, first.ab_series.as_deref(), same_title_loose);
                    }
                }
                Expect::Podcast { show, title } => {
                    c.text("show", show, w.show_of(first).as_deref(), same_name);
                    if let Some(t) = title {
                        c.text("title", t, Some(&first.title), same_title_loose);
                    }
                }
                Expect::Ebook { author, title } => {
                    c.text("title", title, Some(&first.title), same_title_loose);
                    if let Some(a) = author {
                        c.text("author", a, first.eb_author.as_deref(), same_name);
                    }
                }
                _ => unreachable!(),
            }
            let got = matching
                .iter()
                .map(|i| w.describe(i))
                .collect::<Vec<_>>()
                .join(" + ");
            if !c.conflicts.is_empty() {
                g(
                    Bucket::Wrong,
                    format!("{got}: {}", c.conflicts.join("; ")),
                    Some(first.id),
                )
            } else if !c.gaps.is_empty() {
                g(
                    Bucket::Incomplete,
                    format!("{got}: {}", c.gaps.join("; ")),
                    Some(first.id),
                )
            } else {
                g(Bucket::Correct, String::new(), Some(first.id))
            }
        }
    }
}

/// Parts and versions of one thing (`group=`) must share an item.
fn check_groups(fixtures: &[&Fixture], graded: &mut [Graded]) {
    let mut groups: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (i, fx) in fixtures.iter().enumerate() {
        if let Some(k) = fx.opts.get("group") {
            groups.entry(k).or_default().push(i);
        }
    }
    for idxs in groups.values() {
        let items: BTreeSet<Uuid> = idxs
            .iter()
            .filter(|i| matches!(graded[**i].bucket, Bucket::Correct | Bucket::Incomplete))
            .filter_map(|i| graded[*i].item)
            .collect();
        if items.len() > 1 {
            for i in idxs {
                if graded[*i].bucket == Bucket::Correct {
                    graded[*i].bucket = Bucket::Incomplete;
                }
                let note = &mut graded[*i].note;
                if !note.is_empty() {
                    note.push_str("; ");
                }
                let _ = write!(note, "its group is split over {} items", items.len());
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Running a mode
// ---------------------------------------------------------------------------------------------

type Counts = BTreeMap<String, BTreeMap<String, usize>>;

struct ModeResult {
    mode: String,
    counts: Counts,
    details: Vec<(Bucket, String, String, String, String)>,
    hits: BTreeMap<String, usize>,
    /// Jobs that failed or are waiting on a later retry when the scores were taken.
    leftover_jobs: Vec<String>,
    elapsed: Duration,
}

/// Waits until the scan has listed everything and no background job is running or due.
async fn settle(pool: &PgPool, source_id: Uuid) {
    let started = Instant::now();
    let mut quiet = 0;
    let mut last_objects = -1i64;
    loop {
        tokio::time::sleep(Duration::from_millis(750)).await;
        let (running, due, objects): (i64, i64, i64) = sqlx::query_as(
            "SELECT (SELECT count(*) FROM jobs WHERE state = 'running'),
                    (SELECT count(*) FROM jobs WHERE state = 'queued' AND run_after <= NOW() + interval '2 seconds'),
                    (SELECT count(*) FROM source_objects WHERE source_id = $1)",
        )
        .bind(source_id)
        .fetch_one(pool)
        .await
        .unwrap();
        if running == 0 && due == 0 && objects > 0 && objects == last_objects {
            quiet += 1;
        } else {
            quiet = 0;
        }
        last_objects = objects;
        if quiet >= 4 {
            return;
        }
        assert!(
            started.elapsed() < Duration::from_secs(30 * 60),
            "the worker never settled: {running} running, {due} due, {objects} files"
        );
    }
}

async fn run_mode(
    mode: &str,
    mock: &str,
    catalog: &Catalog,
    media: &Path,
    fixtures: &[&Fixture],
) -> ModeResult {
    let base = |p: &str| Some(format!("{mock}/{p}"));
    let h = Harness::start_with(
        media,
        WorkerRuntimeConfig {
            tmdb_api_base_url: base("tmdb"),
            tvmaze_api_base_url: base("tvmaze"),
            deezer_api_base_url: base("deezer"),
            itunes_api_base_url: base("itunes"),
            musicbrainz_api_base_url: base("mb"),
            coverart_api_base_url: base("caa"),
            openlibrary_api_base_url: base("ol"),
            audnexus_api_base_url: base("audnexus"),
            audible_api_base_url: base("audible"),
            lrclib_api_base_url: base("lrclib"),
            ..Default::default()
        },
    )
    .await;
    let key = if mode == "tmdb" { "bench-key" } else { "" };
    h.put(
        "/api/v1/admin/settings/providers",
        json!({"tmdb_configured": !key.is_empty(), "tmdb_api_key": key}),
    )
    .await;
    // Only identification is measured: no AcoustID (it would need the real service), no intro,
    // loudness or keyframe analysis.
    let mut features: Value = h.get("/api/v1/admin/settings/features").await;
    features["acoustid_enabled"] = json!(false);
    features["acoustid_api_key"] = Value::Null;
    features["keyframe_hashing_enabled"] = json!(false);
    features["intro_detection_enabled"] = json!(false);
    features["loudness_analysis_enabled"] = json!(false);
    features["online_metadata_enabled"] = json!(true);
    h.put("/api/v1/admin/settings/features", features).await;
    catalog.take_hits();

    let started = Instant::now();
    h.scan().await;
    settle(h.worker.state.db.pool(), h.source.id).await;
    let elapsed = started.elapsed();
    let leftover: Vec<(String, String, i64)> = sqlx::query_as(
        "SELECT job_type, state, count(*) FROM jobs WHERE state IN ('failed', 'queued')
         GROUP BY job_type, state ORDER BY job_type, state",
    )
    .fetch_all(h.worker.state.db.pool())
    .await
    .unwrap();
    let leftover_jobs = leftover
        .into_iter()
        .map(|(t, s, n)| format!("{t} {s}: {n}"))
        .collect();
    let world = World::load(&h).await;
    let mut graded: Vec<Graded> = fixtures.iter().map(|fx| grade(fx, &world)).collect();
    check_groups(fixtures, &mut graded);

    let mut counts: Counts = BTreeMap::new();
    let mut details = Vec::new();
    for (fx, gr) in fixtures.iter().zip(&graded) {
        *counts
            .entry(fx.kind_label().to_string())
            .or_default()
            .entry(gr.bucket.name().to_string())
            .or_default() += 1;
        if gr.bucket != Bucket::Correct {
            details.push((
                gr.bucket,
                fx.kind_label().to_string(),
                fx.path.clone(),
                fx.describe_expected(),
                gr.note.clone(),
            ));
        }
    }
    details.sort();
    let hits = catalog.take_hits();
    h.worker.shutdown().await;
    ModeResult {
        mode: mode.to_string(),
        counts,
        details,
        hits,
        leftover_jobs,
        elapsed,
    }
}

fn table(r: &ModeResult) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "| kind | files | correct | incomplete | pending | wrong | missing |\n|---|---:|---:|---:|---:|---:|---:|"
    );
    let mut total: BTreeMap<&str, usize> = BTreeMap::new();
    for (kind, by) in &r.counts {
        let files: usize = by.values().sum();
        let _ = write!(out, "| {kind} | {files} |");
        for b in Bucket::ALL {
            let n = by.get(b.name()).copied().unwrap_or(0);
            *total.entry(b.name()).or_default() += n;
            let _ = write!(out, " {n} |");
        }
        out.push('\n');
    }
    let files: usize = total.values().sum();
    let _ = write!(out, "| **all** | **{files}** |");
    for b in Bucket::ALL {
        let _ = write!(out, " **{}** |", total.get(b.name()).copied().unwrap_or(0));
    }
    out.push('\n');
    out
}

fn report(results: &[ModeResult]) -> String {
    let mut out = String::from("# Identification benchmark\n\n");
    for r in results {
        let _ = writeln!(
            out,
            "## Mode `{}` ({:.0} s)\n\n{}",
            r.mode,
            r.elapsed.as_secs_f64(),
            table(r)
        );
        let hits: Vec<String> = r.hits.iter().map(|(k, v)| format!("{k}: {v}")).collect();
        let _ = writeln!(out, "Provider requests: {}\n", hits.join(", "));
        if !r.leftover_jobs.is_empty() {
            let _ = writeln!(
                out,
                "Jobs failed or deferred when scored: {}\n",
                r.leftover_jobs.join(", ")
            );
        }
        let _ = writeln!(
            out,
            "| result | kind | file | expected | got |\n|---|---|---|---|---|"
        );
        for (b, kind, path, expected, note) in &r.details {
            let _ = writeln!(
                out,
                "| {} | {kind} | `{}` | {} | {} |",
                b.name(),
                path.replace('|', "\\|"),
                expected.replace('|', "\\|"),
                note.replace('|', "\\|")
            );
        }
        out.push('\n');
    }
    out
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "benchmark: run with --ignored --nocapture"]
async fn identification_benchmark() {
    let corpus = std::fs::read_to_string(fixtures_dir().join("corpus.txt")).unwrap();
    let all = parse_corpus(&corpus);
    let only = std::env::var("PRISM_BENCH_ONLY")
        .ok()
        .filter(|s| !s.is_empty());
    let fixtures: Vec<&Fixture> = all
        .iter()
        .filter(|f| only.as_deref().is_none_or(|o| f.path.contains(o)))
        .collect();
    assert!(!fixtures.is_empty(), "no fixtures selected");
    let catalog_json: Value = serde_json::from_str(
        &std::fs::read_to_string(fixtures_dir().join("catalog.json")).unwrap(),
    )
    .unwrap();
    let catalog = Arc::new(Catalog::load(&catalog_json));
    // Every provider is a local mock: their courtesy limits don't apply.
    prism_media::polite::set_gap_override(Some(Duration::from_millis(2)));

    let media = tempfile::tempdir().unwrap();
    let scratch = tempfile::tempdir().unwrap();
    let t = Instant::now();
    let owned: Vec<Fixture> = fixtures.iter().map(|f| (*f).clone()).collect();
    write_fixtures(&owned, media.path(), scratch.path());
    println!(
        "wrote {} fixture files in {:.1} s",
        owned.len(),
        t.elapsed().as_secs_f64()
    );
    let mock = start_mock(catalog.clone()).await;

    let modes: Vec<String> = std::env::var("PRISM_BENCH_MODES")
        .unwrap_or_else(|_| "tmdb,keyless".into())
        .split(',')
        .map(|m| m.trim().to_string())
        .filter(|m| !m.is_empty())
        .collect();
    let mut results = Vec::new();
    for mode in &modes {
        assert!(
            mode == "tmdb" || mode == "keyless",
            "unknown mode {mode:?} (tmdb or keyless)"
        );
        let r = run_mode(mode, &mock, &catalog, media.path(), &fixtures).await;
        println!(
            "\nmode {} ({:.0} s, {} files)\n{}",
            r.mode,
            r.elapsed.as_secs_f64(),
            fixtures.len(),
            table(&r)
        );
        for (b, kind, path, expected, note) in &r.details {
            println!(
                "  {:<10} {:<9} {path}\n             expected {expected}; got {note}",
                b.name(),
                kind
            );
        }
        if !r.leftover_jobs.is_empty() {
            println!(
                "  jobs failed or deferred when scored: {}",
                r.leftover_jobs.join(", ")
            );
        }
        results.push(r);
    }
    prism_media::polite::set_gap_override(None);

    if let Ok(path) = std::env::var("PRISM_BENCH_REPORT") {
        std::fs::write(&path, report(&results)).unwrap();
        println!("\nreport written to {path}");
    }
    if only.is_some() {
        println!("\n(filtered run: baseline not checked)");
        return;
    }
    let counts: BTreeMap<String, &Counts> = results
        .iter()
        .map(|r| (r.mode.clone(), &r.counts))
        .collect();
    let baseline_path = fixtures_dir().join("baseline.json");
    if std::env::var("PRISM_BENCH_WRITE_BASELINE").is_ok_and(|v| v == "1") {
        let mut text = serde_json::to_string_pretty(&counts).unwrap();
        text.push('\n');
        std::fs::write(&baseline_path, text).unwrap();
        println!("\nbaseline written to {}", baseline_path.display());
        return;
    }
    let Ok(raw) = std::fs::read_to_string(&baseline_path) else {
        println!("\nno baseline.json yet; run with PRISM_BENCH_WRITE_BASELINE=1 to store one");
        return;
    };
    let baseline: BTreeMap<String, Counts> = serde_json::from_str(&raw).unwrap();
    let mut worse = Vec::new();
    for (mode, by_kind) in &counts {
        for (kind, by) in by_kind.iter() {
            let previous = baseline.get(mode).and_then(|base| base.get(kind));
            for bucket in ["wrong", "missing"] {
                let now = by.get(bucket).copied().unwrap_or(0);
                let before = previous.and_then(|b| b.get(bucket)).copied().unwrap_or(0);
                if now > before {
                    worse.push(format!(
                        "{mode}/{kind}: {before} {bucket} before, {now} now"
                    ));
                }
            }
        }
    }
    assert!(
        worse.is_empty(),
        "more wrong or missing answers than the baseline:\n{}",
        worse.join("\n")
    );
}
