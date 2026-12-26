//! Intro / credits detection.
//!
//! 1. **Chapter markers** (`Intro`, `Opening`, `Credits`, `Ending`, ...) are used when present.
//! 2. Otherwise episodes of a season are compared pairwise with a pure-Rust audio fingerprint:
//!    a Haitsma–Kalker style 32-bit sub-band energy-difference hash every 64 ms over 8 kHz mono
//!    PCM. Candidate alignments come from an inverted index of (near-)identical hashes; each is
//!    verified along its diagonal and the longest run of matching frames is the shared segment.
//!    The intro is the shared segment in the head window, credits the one in the tail window.
//!
//! PCM is decoded with the `ffmpeg` binary the worker already requires (read-only on the source).

use std::collections::HashMap;
use std::path::Path;

use prism_core::{PrismError, Result};
use tokio::process::Command;

pub const SAMPLE_RATE: u32 = 8_000;
pub const FRAME: usize = 2_048;
pub const HOP: usize = 512;
/// Milliseconds between consecutive fingerprint frames.
pub const HOP_MS: f64 = HOP as f64 * 1000.0 / SAMPLE_RATE as f64;
const FRAME_MS: f64 = FRAME as f64 * 1000.0 / SAMPLE_RATE as f64;
const BANDS: usize = 33;
const LOW_HZ: f64 = 300.0;
const HIGH_HZ: f64 = 3_000.0;
/// Frames quieter than this RMS (≈ -50 dBFS) never match (shared silence is not an intro).
const SILENCE_RMS: f64 = 0.003;

/// A fingerprint of one decoded window of a file.
#[derive(Debug, Clone, PartialEq)]
pub struct AudioPrint {
    pub hashes: Vec<u32>,
    pub voiced: Vec<bool>,
    /// Where the window starts in the file.
    pub window_start_ms: i64,
}

impl AudioPrint {
    /// File time of frame `i`'s first sample.
    pub fn frame_ms(&self, i: usize) -> i64 {
        self.window_start_ms + (i as f64 * HOP_MS).round() as i64
    }

    /// Serialized as `[window_start_ms: i64 LE][hash u32 LE | voiced in a separate bitmap]`.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(8 + self.hashes.len() * 5);
        out.extend_from_slice(&self.window_start_ms.to_le_bytes());
        out.extend_from_slice(&(self.hashes.len() as u32).to_le_bytes());
        for h in &self.hashes {
            out.extend_from_slice(&h.to_le_bytes());
        }
        out.extend(self.voiced.iter().map(|v| *v as u8));
        out
    }

    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        let start = i64::from_le_bytes(bytes.get(0..8)?.try_into().ok()?);
        let n = u32::from_le_bytes(bytes.get(8..12)?.try_into().ok()?) as usize;
        let hashes_end = 12 + n * 4;
        let hashes = bytes
            .get(12..hashes_end)?
            .chunks_exact(4)
            .map(|c| u32::from_le_bytes(c.try_into().unwrap()))
            .collect();
        let voiced = bytes
            .get(hashes_end..hashes_end + n)?
            .iter()
            .map(|b| *b != 0)
            .collect();
        Some(Self {
            hashes,
            voiced,
            window_start_ms: start,
        })
    }
}

// ---- Fingerprinting ----------------------------------------------------------------------------

fn fft_in_place(re: &mut [f64], im: &mut [f64]) {
    let n = re.len();
    let mut j = 0usize;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let ang = -2.0 * std::f64::consts::PI / len as f64;
        let (wr, wi) = (ang.cos(), ang.sin());
        for start in (0..n).step_by(len) {
            let (mut cr, mut ci) = (1.0f64, 0.0f64);
            for k in 0..len / 2 {
                let (a, b) = (start + k, start + k + len / 2);
                let tr = re[b] * cr - im[b] * ci;
                let ti = re[b] * ci + im[b] * cr;
                re[b] = re[a] - tr;
                im[b] = im[a] - ti;
                re[a] += tr;
                im[a] += ti;
                let ncr = cr * wr - ci * wi;
                ci = cr * wi + ci * wr;
                cr = ncr;
            }
        }
        len <<= 1;
    }
}

fn band_edges() -> [usize; BANDS + 1] {
    let mut edges = [0usize; BANDS + 1];
    let bin_hz = SAMPLE_RATE as f64 / FRAME as f64;
    for (b, e) in edges.iter_mut().enumerate() {
        let hz = LOW_HZ * (HIGH_HZ / LOW_HZ).powf(b as f64 / BANDS as f64);
        *e = (hz / bin_hz).round() as usize;
    }
    edges
}

/// Fingerprints 8 kHz mono PCM: one 32-bit hash (+ voiced flag) per 64 ms hop.
pub fn fingerprint(samples: &[i16], window_start_ms: i64) -> AudioPrint {
    let edges = band_edges();
    let window: Vec<f64> = (0..FRAME)
        .map(|i| 0.5 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / (FRAME - 1) as f64).cos())
        .collect();
    let mut hashes = Vec::new();
    let mut voiced = Vec::new();
    let mut prev: Option<[f64; BANDS]> = None;
    let (mut re, mut im) = (vec![0.0f64; FRAME], vec![0.0f64; FRAME]);
    let mut pos = 0usize;
    while pos + FRAME <= samples.len() {
        let mut energy = 0.0f64;
        for i in 0..FRAME {
            let s = samples[pos + i] as f64 / 32768.0;
            energy += s * s;
            re[i] = s * window[i];
            im[i] = 0.0;
        }
        fft_in_place(&mut re, &mut im);
        let mut bands = [0.0f64; BANDS];
        for (b, band) in bands.iter_mut().enumerate() {
            for k in edges[b]..edges[b + 1].max(edges[b] + 1) {
                *band += re[k] * re[k] + im[k] * im[k];
            }
        }
        if let Some(p) = prev {
            let mut h = 0u32;
            for m in 0..BANDS - 1 {
                let d = (bands[m] - bands[m + 1]) - (p[m] - p[m + 1]);
                if d > 0.0 {
                    h |= 1 << m;
                }
            }
            hashes.push(h);
            voiced.push((energy / FRAME as f64).sqrt() > SILENCE_RMS);
        }
        prev = Some(bands);
        pos += HOP;
    }
    // Frame i's hash covers frames i and i+1 of the raw grid; shift so index 0 starts at the window.
    AudioPrint {
        hashes,
        voiced,
        window_start_ms: window_start_ms + HOP_MS.round() as i64,
    }
}

// ---- Alignment ---------------------------------------------------------------------------------

/// A segment shared by two prints (frame indices, inclusive).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SharedSegment {
    pub a_start: usize,
    pub a_end: usize,
    pub b_start: usize,
    pub b_end: usize,
    pub matched_frames: usize,
}

impl SharedSegment {
    pub fn frames(&self) -> usize {
        self.a_end - self.a_start + 1
    }
}

#[derive(Debug, Clone, Copy)]
pub struct MatchParams {
    /// Max differing bits for two hashes to count as the same audio.
    pub max_bit_errors: u32,
    /// Max consecutive non-matching frames bridged inside a run.
    pub max_gap_frames: usize,
    pub min_frames: usize,
}

impl Default for MatchParams {
    fn default() -> Self {
        Self {
            max_bit_errors: 10,
            max_gap_frames: 6,
            min_frames: (10_000.0 / HOP_MS) as usize,
        }
    }
}

/// Longest run of matching audio shared by `a` and `b` (any relative offset).
pub fn best_shared_segment(
    a: &AudioPrint,
    b: &AudioPrint,
    params: MatchParams,
) -> Option<SharedSegment> {
    if a.hashes.is_empty() || b.hashes.is_empty() {
        return None;
    }
    // Inverted index of B's voiced hashes; vote offsets for exact and 1-bit-flipped matches.
    let mut index: HashMap<u32, Vec<usize>> = HashMap::new();
    for (j, h) in b.hashes.iter().enumerate() {
        if b.voiced[j] {
            index.entry(*h).or_default().push(j);
        }
    }
    let mut votes: HashMap<i64, u32> = HashMap::new();
    for (i, h) in a.hashes.iter().enumerate() {
        if !a.voiced[i] {
            continue;
        }
        for flip in std::iter::once(0u32).chain((0..32).map(|k| 1u32 << k)) {
            if let Some(js) = index.get(&(h ^ flip)) {
                for &j in js.iter().take(32) {
                    *votes.entry(j as i64 - i as i64).or_default() += 1;
                }
            }
        }
    }
    let mut candidates: Vec<(i64, u32)> = votes.into_iter().filter(|(_, v)| *v >= 3).collect();
    candidates.sort_by(|x, y| y.1.cmp(&x.1).then(x.0.cmp(&y.0)));
    let mut offsets: Vec<i64> = Vec::new();
    for (d, _) in candidates.into_iter().take(16) {
        for delta in -2..=2 {
            if !offsets.contains(&(d + delta)) {
                offsets.push(d + delta);
            }
        }
    }

    let mut best: Option<SharedSegment> = None;
    for d in offsets {
        let i0 = (-d).max(0) as usize;
        let i1 = (a.hashes.len() as i64)
            .min(b.hashes.len() as i64 - d)
            .max(0) as usize;
        let mut run: Option<(usize, usize, usize)> = None; // (start, last_match, matches)
        let consider = |run: Option<(usize, usize, usize)>, best: &mut Option<SharedSegment>| {
            if let Some((s, e, m)) = run {
                let len = e - s + 1;
                if len >= params.min_frames && m * 2 >= len {
                    let seg = SharedSegment {
                        a_start: s,
                        a_end: e,
                        b_start: (s as i64 + d) as usize,
                        b_end: (e as i64 + d) as usize,
                        matched_frames: m,
                    };
                    if best.is_none_or(|b| {
                        (seg.frames(), seg.matched_frames) > (b.frames(), b.matched_frames)
                    }) {
                        *best = Some(seg);
                    }
                }
            }
        };
        for i in i0..i1 {
            let j = (i as i64 + d) as usize;
            let ok = a.voiced[i]
                && b.voiced[j]
                && (a.hashes[i] ^ b.hashes[j]).count_ones() <= params.max_bit_errors;
            if !ok {
                if let Some((_, last, _)) = run {
                    if i - last > params.max_gap_frames {
                        consider(run.take(), &mut best);
                    }
                }
                continue;
            }
            run = match run {
                Some((s, _, m)) => Some((s, i, m + 1)),
                None => Some((i, i, 1)),
            };
        }
        consider(run, &mut best);
    }
    best
}

/// File-time range (ms) of a frame range of a print.
pub fn segment_ms(print: &AudioPrint, start: usize, end: usize) -> (i64, i64) {
    // A hash compares two adjacent analysis frames, so it reflects audio from roughly half a hop
    // before its frame start up to the end of its analysis frame.
    let s = print.frame_ms(start) - (HOP_MS / 2.0).round() as i64;
    let e = print.frame_ms(end) + (FRAME_MS - HOP_MS / 2.0).round() as i64;
    (s.max(0), e)
}

/// One episode's view of a segment it shares with another episode.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EpisodeRange {
    pub start_ms: i64,
    pub end_ms: i64,
}

/// Season consensus: for each episode, the shared range agreed by the most other episodes.
/// Returns `(range, confidence)` per episode (confidence = share of other episodes agreeing).
pub fn season_consensus(
    prints: &[AudioPrint],
    params: MatchParams,
) -> Vec<Option<(EpisodeRange, f32)>> {
    let n = prints.len();
    let mut per_episode: Vec<Vec<EpisodeRange>> = vec![Vec::new(); n];
    for x in 0..n {
        for y in x + 1..n {
            if let Some(seg) = best_shared_segment(&prints[x], &prints[y], params) {
                let (xs, xe) = segment_ms(&prints[x], seg.a_start, seg.a_end);
                let (ys, ye) = segment_ms(&prints[y], seg.b_start, seg.b_end);
                per_episode[x].push(EpisodeRange {
                    start_ms: xs,
                    end_ms: xe,
                });
                per_episode[y].push(EpisodeRange {
                    start_ms: ys,
                    end_ms: ye,
                });
            }
        }
    }
    per_episode
        .into_iter()
        .map(|ranges| {
            let longest = *ranges.iter().max_by_key(|r| r.end_ms - r.start_ms)?;
            let agreeing: Vec<&EpisodeRange> = ranges
                .iter()
                .filter(|r| {
                    let overlap = r.end_ms.min(longest.end_ms) - r.start_ms.max(longest.start_ms);
                    overlap * 2 >= (longest.end_ms - longest.start_ms)
                })
                .collect();
            let median = |mut v: Vec<i64>| {
                v.sort_unstable();
                v[v.len() / 2]
            };
            let range = EpisodeRange {
                start_ms: median(agreeing.iter().map(|r| r.start_ms).collect()),
                end_ms: median(agreeing.iter().map(|r| r.end_ms).collect()),
            };
            Some((range, agreeing.len() as f32 / (n.max(2) - 1) as f32))
        })
        .collect()
}

// ---- Chapters ----------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChapterMarker {
    Intro,
    Credits,
    Recap,
    Preview,
}

impl ChapterMarker {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Intro => "intro",
            Self::Credits => "credits",
            Self::Recap => "recap",
            Self::Preview => "preview",
        }
    }
}

/// Classifies a chapter title (`Intro`, `Opening Credits`, `End Credits`, `Previously on…`).
pub fn classify_chapter(title: &str) -> Option<ChapterMarker> {
    let t = title.trim().to_lowercase();
    let words: Vec<&str> = t
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    let has = |w: &str| words.contains(&w);
    if has("recap") || t.starts_with("previously") {
        Some(ChapterMarker::Recap)
    } else if has("preview") || t.starts_with("next time") || t.starts_with("next episode") {
        Some(ChapterMarker::Preview)
    } else if has("intro")
        || has("opening")
        || has("op")
        || t == "theme"
        || t.contains("title sequence")
    {
        Some(ChapterMarker::Intro)
    } else if has("credits")
        || has("credit")
        || has("ending")
        || has("outro")
        || has("ed")
        || has("endcredits")
    {
        Some(ChapterMarker::Credits)
    } else {
        None
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProbedChapter {
    pub title: String,
    pub start_ms: i64,
    pub end_ms: i64,
}

/// Container chapters via `ffprobe -show_chapters` (read-only).
pub async fn probe_chapters(path: &Path) -> Result<Vec<ProbedChapter>> {
    let out = Command::from(prism_core::media_tools::ffprobe()?)
        .args(["-v", "quiet", "-print_format", "json", "-show_chapters"])
        .arg(path)
        .kill_on_drop(true)
        .output()
        .await
        .map_err(|e| PrismError::Media(format!("failed to invoke ffprobe: {e}")))?;
    if !out.status.success() {
        return Err(PrismError::Media(format!(
            "ffprobe -show_chapters failed: {}",
            out.status
        )));
    }
    let v: serde_json::Value = serde_json::from_slice(&out.stdout)
        .map_err(|e| PrismError::Media(format!("invalid ffprobe JSON: {e}")))?;
    let secs = |c: &serde_json::Value, k: &str| {
        c.get(k)
            .and_then(|x| x.as_str())
            .and_then(|s| s.parse::<f64>().ok())
            .map(|s| (s * 1000.0).round() as i64)
    };
    Ok(v.get("chapters")
        .and_then(|c| c.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|c| {
                    Some(ProbedChapter {
                        title: c
                            .get("tags")
                            .and_then(|t| t.get("title"))
                            .and_then(|t| t.as_str())
                            .unwrap_or("")
                            .to_string(),
                        start_ms: secs(c, "start_time")?,
                        end_ms: secs(c, "end_time")?,
                    })
                })
                .collect()
        })
        .unwrap_or_default())
}

/// Decodes `[start_ms, start_ms + duration_ms)` of the first audio stream to 8 kHz mono s16.
pub async fn decode_mono_pcm(path: &Path, start_ms: i64, duration_ms: i64) -> Result<Vec<i16>> {
    let out = Command::from(prism_core::media_tools::ffmpeg()?)
        .args(["-v", "error", "-nostdin", "-ss"])
        .arg(format!("{:.3}", start_ms.max(0) as f64 / 1000.0))
        .arg("-t")
        .arg(format!("{:.3}", duration_ms.max(0) as f64 / 1000.0))
        .arg("-i")
        .arg(path)
        .args(["-map", "0:a:0", "-vn", "-ac", "1", "-ar"])
        .arg(SAMPLE_RATE.to_string())
        .args(["-f", "s16le", "-"])
        .kill_on_drop(true)
        .output()
        .await
        .map_err(|e| PrismError::Media(format!("failed to invoke ffmpeg: {e}")))?;
    if !out.status.success() {
        return Err(PrismError::Media(format!(
            "ffmpeg audio decode failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    Ok(out
        .stdout
        .chunks_exact(2)
        .map(|c| i16::from_le_bytes([c[0], c[1]]))
        .collect())
}

/// Head window searched for intros: the first 60% of the file, at most 10 minutes.
pub fn head_window_ms(duration_ms: i64) -> i64 {
    (duration_ms * 6 / 10).min(600_000)
}

/// Tail window searched for credits: the last 40% of the file, at most 5 minutes.
pub fn tail_window_ms(duration_ms: i64) -> (i64, i64) {
    let len = (duration_ms * 4 / 10).min(300_000);
    (duration_ms - len, len)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Deterministic xorshift noise.
    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> f64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 11) as f64 / (1u64 << 53) as f64 * 2.0 - 1.0
        }
    }

    fn noise(seconds: f64, seed: u64) -> Vec<i16> {
        let mut r = Rng(seed);
        (0..(seconds * SAMPLE_RATE as f64) as usize)
            .map(|_| (r.next() * 6000.0) as i16)
            .collect()
    }

    /// A "theme tune": a new pair of notes every 250 ms.
    fn jingle(seconds: f64, seed: u64) -> Vec<i16> {
        let mut r = Rng(seed);
        let n = (seconds * SAMPLE_RATE as f64) as usize;
        let note_len = SAMPLE_RATE as usize / 4;
        let mut freqs = (0.0, 0.0);
        (0..n)
            .map(|i| {
                if i % note_len == 0 {
                    freqs = (
                        400.0 + (r.next() + 1.0) * 1000.0,
                        350.0 + (r.next() + 1.0) * 1200.0,
                    );
                }
                let t = i as f64 / SAMPLE_RATE as f64;
                ((2.0 * std::f64::consts::PI * freqs.0 * t).sin() * 7000.0
                    + (2.0 * std::f64::consts::PI * freqs.1 * t).sin() * 5000.0)
                    as i16
            })
            .collect()
    }

    fn episode(intro_at: f64, seed: u64, intro: &[i16], credits: &[i16], total: f64) -> Vec<i16> {
        let mut v = noise(intro_at, seed);
        v.extend_from_slice(intro);
        let credits_secs = credits.len() as f64 / SAMPLE_RATE as f64;
        let body = total - intro_at - intro.len() as f64 / SAMPLE_RATE as f64 - credits_secs;
        v.extend(noise(body, seed * 31 + 7));
        v.extend_from_slice(credits);
        v
    }

    #[test]
    fn fft_matches_a_pure_tone_bin() {
        let mut re: Vec<f64> = (0..FRAME)
            .map(|i| (2.0 * std::f64::consts::PI * 64.0 * i as f64 / FRAME as f64).sin())
            .collect();
        let mut im = vec![0.0; FRAME];
        fft_in_place(&mut re, &mut im);
        let peak = (0..FRAME / 2)
            .max_by(|a, b| (re[*a].hypot(im[*a])).total_cmp(&re[*b].hypot(im[*b])))
            .unwrap();
        assert_eq!(peak, 64);
    }

    #[test]
    fn finds_shared_intro_and_credits_within_one_second() {
        let intro = jingle(20.0, 99);
        let credits = jingle(15.0, 4242);
        let starts = [5.0, 12.25, 0.75];
        let total = 80.0;
        let eps: Vec<Vec<i16>> = starts
            .iter()
            .enumerate()
            .map(|(k, s)| episode(*s, 1000 + k as u64, &intro, &credits, total))
            .collect();
        let heads: Vec<AudioPrint> = eps
            .iter()
            .map(|e| fingerprint(&e[..(48.0 * SAMPLE_RATE as f64) as usize], 0))
            .collect();
        let intros = season_consensus(&heads, MatchParams::default());
        for (k, r) in intros.iter().enumerate() {
            let (range, conf) = r.expect("intro found");
            let (s, e) = (range.start_ms as f64 / 1000.0, range.end_ms as f64 / 1000.0);
            assert!(
                (s - starts[k]).abs() <= 1.0 && (e - (starts[k] + 20.0)).abs() <= 1.0,
                "ep{k}: {s}..{e} vs {}",
                starts[k]
            );
            assert_eq!(conf, 1.0);
        }
        let tail_start = 48.0;
        let tails: Vec<AudioPrint> = eps
            .iter()
            .map(|e| {
                fingerprint(
                    &e[(tail_start * SAMPLE_RATE as f64) as usize..],
                    (tail_start * 1000.0) as i64,
                )
            })
            .collect();
        for r in season_consensus(&tails, MatchParams::default()) {
            let (range, _) = r.expect("credits found");
            let (s, e) = (range.start_ms as f64 / 1000.0, range.end_ms as f64 / 1000.0);
            assert!(
                (s - 65.0).abs() <= 1.0 && (e - 80.0).abs() <= 1.0,
                "credits {s}..{e}"
            );
        }
    }

    #[test]
    fn unrelated_audio_and_shared_silence_do_not_match() {
        let a = fingerprint(&noise(40.0, 1), 0);
        let b = fingerprint(&noise(40.0, 2), 0);
        assert!(best_shared_segment(&a, &b, MatchParams::default()).is_none());
        let silence = vec![0i16; 30 * SAMPLE_RATE as usize];
        let s = fingerprint(&silence, 0);
        assert!(best_shared_segment(&s, &s.clone(), MatchParams::default()).is_none());
    }

    #[test]
    fn prints_round_trip_bytes() {
        let p = fingerprint(&jingle(3.0, 5), 1234);
        assert_eq!(AudioPrint::from_bytes(&p.to_bytes()), Some(p));
    }

    #[test]
    fn chapter_titles() {
        for (t, want) in [
            ("Intro", Some(ChapterMarker::Intro)),
            ("Opening Credits", Some(ChapterMarker::Intro)),
            ("OP", Some(ChapterMarker::Intro)),
            ("End Credits", Some(ChapterMarker::Credits)),
            ("Ending", Some(ChapterMarker::Credits)),
            ("Previously on Prism", Some(ChapterMarker::Recap)),
            ("Next Episode Preview", Some(ChapterMarker::Preview)),
            ("Chapter 3", None),
            ("The Development", None),
        ] {
            assert_eq!(classify_chapter(t), want, "{t}");
        }
    }
}
