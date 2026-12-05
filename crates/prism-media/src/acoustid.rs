//! Opt-in AcoustID identification for stubborn audio files.
//!
//! Audio is decoded in pure Rust (`symphonia`) and fingerprinted with `rusty-chromaprint`, a
//! pure-Rust port of Chromaprint (`TEST2` algorithm, the one `fpcalc` and AcoustID use). The
//! fingerprint is compressed and base64url-encoded exactly like `chromaprint_encode_fingerprint`,
//! so the AcoustID web service accepts it. Lookups go to a configurable base URL (a self-hosted
//! mirror, or a mock in tests). Read-only: the source file is only opened for reading.

use std::fs::File;
use std::path::Path;

use base64::Engine;
use prism_core::{PrismError, Result};
use rusty_chromaprint::{Configuration, FingerprintCompressor, Fingerprinter};
use serde::Deserialize;
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{DecoderOptions, CODEC_TYPE_NULL};
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

pub const DEFAULT_ACOUSTID_BASE: &str = "https://api.acoustid.org";

/// Like `fpcalc`, only the first two minutes are fingerprinted.
pub const FINGERPRINT_MAX_SECONDS: u32 = 120;

/// Bump when the fingerprint computation changes (stored as `algorithm_version`).
pub const CHROMAPRINT_ALGORITHM_VERSION: i32 = 1;

fn err(what: &str, e: impl std::fmt::Display) -> PrismError {
    PrismError::Media(format!("chromaprint {what}: {e}"))
}

/// The Chromaprint configuration AcoustID expects (`CHROMAPRINT_ALGORITHM_TEST2`).
pub fn chromaprint_config() -> Configuration {
    Configuration::preset_test2()
}

#[derive(Debug, Clone, PartialEq)]
pub struct Chromaprint {
    /// Raw 32-bit sub-fingerprints.
    pub raw: Vec<u32>,
    /// Compressed + base64url fingerprint, as sent to AcoustID.
    pub encoded: String,
    /// Full track duration (not just the fingerprinted part).
    pub duration_secs: u32,
}

/// Decodes up to `max_seconds` of the first audio track as interleaved-to-mono `i16` PCM.
/// Returns `(samples, sample_rate, full_duration_secs)`.
pub fn decode_mono_i16(path: &Path, max_seconds: u32) -> Result<(Vec<i16>, u32, u32)> {
    let file = File::open(path).map_err(|e| err("open", e))?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    let probed = symphonia::default::get_probe()
        .format(
            &hint,
            mss,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(|e| err("probe", e))?;
    let mut format = probed.format;
    let track = format
        .tracks()
        .iter()
        .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
        .ok_or_else(|| err("decode", "no audio track"))?
        .clone();
    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(|e| err("decoder", e))?;

    let mut out: Vec<i16> = Vec::new();
    let mut rate = track.codec_params.sample_rate.unwrap_or(0);
    let mut sample_buf: Option<SampleBuffer<i16>> = None;
    let mut decoded_frames: u64 = 0;
    let mut limit_frames: Option<u64> = (rate > 0).then(|| rate as u64 * max_seconds as u64);

    loop {
        if limit_frames.is_some_and(|l| decoded_frames >= l) {
            break;
        }
        let packet = match format.next_packet() {
            Ok(p) => p,
            Err(SymphoniaError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
                break
            }
            Err(SymphoniaError::ResetRequired) => break,
            Err(e) => return Err(err("read packet", e)),
        };
        if packet.track_id() != track.id {
            continue;
        }
        let decoded = match decoder.decode(&packet) {
            Ok(d) => d,
            Err(SymphoniaError::DecodeError(_)) => continue,
            Err(e) => return Err(err("decode", e)),
        };
        let spec = *decoded.spec();
        if rate == 0 {
            rate = spec.rate;
            limit_frames = Some(rate as u64 * max_seconds as u64);
        }
        let channels = spec.channels.count().max(1);
        let needed = decoded.capacity() as u64;
        if sample_buf
            .as_ref()
            .is_none_or(|b| (b.capacity() as u64) < needed * channels as u64)
        {
            sample_buf = Some(SampleBuffer::<i16>::new(needed, spec));
        }
        let buf = sample_buf.as_mut().expect("sample buffer");
        buf.copy_interleaved_ref(decoded);
        for frame in buf.samples().chunks_exact(channels) {
            let sum: i32 = frame.iter().map(|&s| s as i32).sum();
            out.push((sum / channels as i32) as i16);
        }
        decoded_frames = out.len() as u64;
    }
    if out.is_empty() || rate == 0 {
        return Err(err("decode", "no audio frames"));
    }
    let full_frames = track
        .codec_params
        .n_frames
        .unwrap_or(decoded_frames)
        .max(decoded_frames);
    let duration_secs = (full_frames as f64 / rate as f64).round() as u32;
    if let Some(l) = limit_frames {
        out.truncate(l as usize);
    }
    Ok((out, rate, duration_secs))
}

/// Fingerprints mono PCM at `sample_rate` (resampled internally to 11025 Hz).
pub fn fingerprint_pcm(samples: &[i16], sample_rate: u32) -> Result<Vec<u32>> {
    let config = chromaprint_config();
    let mut printer = Fingerprinter::new(&config);
    printer
        .start(sample_rate, 1)
        .map_err(|e| err("start", format!("{e:?}")))?;
    printer.consume(samples);
    printer.finish();
    let fp = printer.fingerprint().to_vec();
    if fp.is_empty() {
        return Err(err("fingerprint", "audio too short to fingerprint"));
    }
    Ok(fp)
}

/// Decodes and fingerprints an audio file.
pub fn chromaprint_file(path: &Path) -> Result<Chromaprint> {
    let (samples, rate, duration_secs) = decode_mono_i16(path, FINGERPRINT_MAX_SECONDS)?;
    let raw = fingerprint_pcm(&samples, rate)?;
    let encoded = encode_fingerprint(&raw);
    Ok(Chromaprint {
        raw,
        encoded,
        duration_secs,
    })
}

/// `chromaprint_encode_fingerprint(..., base64 = 1)`: compressed, URL-safe base64, no padding.
pub fn encode_fingerprint(raw: &[u32]) -> String {
    let config = chromaprint_config();
    let compressed = FingerprintCompressor::from(&config).compress(raw);
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(compressed)
}

/// Reads value `index` of a little-endian packed array of `bits`-wide integers.
fn unpacked(data: &[u8], index: usize, bits: usize) -> Option<u8> {
    let bit = index * bits;
    let byte = bit / 8;
    let shift = bit % 8;
    let lo = *data.get(byte)? as u16;
    let hi = if shift + bits > 8 {
        *data.get(byte + 1)? as u16
    } else {
        0
    };
    Some((((lo | (hi << 8)) >> shift) & ((1 << bits) - 1)) as u8)
}

/// Inverse of [`encode_fingerprint`] (`chromaprint_decode_fingerprint`): returns the algorithm
/// id and the raw sub-fingerprints.
pub fn decode_fingerprint(encoded: &str) -> Result<(u8, Vec<u32>)> {
    let data = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(encoded.trim().trim_end_matches('='))
        .map_err(|e| err("base64", e))?;
    if data.len() < 4 {
        return Err(err("decode", "fingerprint header truncated"));
    }
    let algorithm = data[0];
    let count = ((data[1] as usize) << 16) | ((data[2] as usize) << 8) | data[3] as usize;
    let body = &data[4..];

    // Normal (3-bit) values; each sub-fingerprint ends with a 0.
    let mut normal = Vec::new();
    let mut zeros = 0usize;
    while zeros < count {
        let v = unpacked(body, normal.len(), 3)
            .ok_or_else(|| err("decode", "normal bits truncated"))?;
        if v == 0 {
            zeros += 1;
        }
        normal.push(v);
    }
    // Exceptional (5-bit) values follow, one per normal value equal to 7.
    let exceptional = &body[(normal.len() * 3).div_ceil(8)..];
    let mut ex_index = 0usize;
    let mut values = Vec::with_capacity(normal.len());
    for v in normal {
        if v == 7 {
            let extra = unpacked(exceptional, ex_index, 5)
                .ok_or_else(|| err("decode", "exceptional bits truncated"))?;
            ex_index += 1;
            values.push(7 + extra as u32);
        } else {
            values.push(v as u32);
        }
    }

    let mut raw = Vec::with_capacity(count);
    let mut current = 0u32;
    let mut last_bit = 0u32;
    for v in values {
        if v == 0 {
            raw.push(current);
            current = 0;
            last_bit = 0;
        } else {
            last_bit += v;
            if last_bit == 0 || last_bit > 32 {
                return Err(err("decode", "bit index out of range"));
            }
            current |= 1 << (last_bit - 1);
        }
    }
    for i in 1..raw.len() {
        raw[i] ^= raw[i - 1];
    }
    Ok((algorithm, raw))
}

/// Similarity of two fingerprints in `0.0..=1.0`: the best fraction of agreeing bits over any
/// alignment within `max_offset` sub-fingerprints (~0.124 s each). Unrelated audio scores
/// around 0.5; the same recording, even after lossy re-encoding, scores well above 0.8.
pub fn fingerprint_similarity(a: &[u32], b: &[u32], max_offset: usize) -> f32 {
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let min_overlap = (a.len().min(b.len()) / 2).max(1);
    let mut best = 0.0f32;
    for shift in -(max_offset as isize)..=(max_offset as isize) {
        let (sa, sb) = if shift >= 0 {
            (shift as usize, 0)
        } else {
            (0, (-shift) as usize)
        };
        if sa >= a.len() || sb >= b.len() {
            continue;
        }
        let n = (a.len() - sa).min(b.len() - sb);
        if n < min_overlap {
            continue;
        }
        let differing: u32 = (0..n).map(|i| (a[sa + i] ^ b[sb + i]).count_ones()).sum();
        let score = 1.0 - differing as f32 / (n as f32 * 32.0);
        best = best.max(score);
    }
    best
}

// ---- AcoustID web service -------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct AcoustIdMatch {
    /// The AcoustID track id.
    pub acoustid: String,
    pub score: f32,
    /// MusicBrainz recording id.
    pub recording_id: String,
    pub title: String,
    pub artists: Vec<String>,
    pub album: Option<String>,
    pub year: Option<i32>,
    pub duration_secs: Option<f64>,
}

#[derive(Clone)]
pub struct AcoustIdClient {
    http: reqwest::Client,
    base: String,
    api_key: String,
}

#[derive(Deserialize)]
struct LookupResponse {
    status: String,
    #[serde(default)]
    results: Vec<LookupResult>,
    error: Option<LookupError>,
}

#[derive(Deserialize)]
struct LookupError {
    code: Option<i64>,
    message: Option<String>,
}

#[derive(Deserialize)]
struct LookupResult {
    id: String,
    score: f32,
    #[serde(default)]
    recordings: Vec<LookupRecording>,
}

#[derive(Deserialize)]
struct LookupRecording {
    id: String,
    title: Option<String>,
    duration: Option<f64>,
    #[serde(default)]
    artists: Vec<Named>,
    #[serde(default)]
    releasegroups: Vec<LookupReleaseGroup>,
    #[serde(default)]
    releases: Vec<LookupRelease>,
}

#[derive(Deserialize)]
struct Named {
    name: String,
}

#[derive(Deserialize)]
struct LookupReleaseGroup {
    title: Option<String>,
    #[serde(default)]
    releases: Vec<LookupRelease>,
}

#[derive(Deserialize)]
struct LookupRelease {
    title: Option<String>,
    date: Option<LookupDate>,
}

#[derive(Deserialize)]
struct LookupDate {
    year: Option<i32>,
}

impl AcoustIdClient {
    pub fn new(base_override: Option<String>, api_key: impl Into<String>) -> Self {
        let http = reqwest::Client::builder()
            .user_agent("PrismMediaServer/0.3 (https://github.com/ArcaneArts/Prism)")
            .timeout(std::time::Duration::from_secs(20))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            http,
            base: base_override
                .filter(|b| !b.trim().is_empty())
                .unwrap_or_else(|| DEFAULT_ACOUSTID_BASE.to_string())
                .trim_end_matches('/')
                .to_string(),
            api_key: api_key.into().trim().to_string(),
        }
    }

    pub fn base_url(&self) -> &str {
        &self.base
    }

    /// `POST /v2/lookup` with recordings + release metadata; results sorted by score.
    pub async fn lookup(
        &self,
        fingerprint: &str,
        duration_secs: u32,
    ) -> Result<Vec<AcoustIdMatch>> {
        let duration = duration_secs.to_string();
        let resp = self
            .http
            .post(format!("{}/v2/lookup", self.base))
            .form(&[
                ("client", self.api_key.as_str()),
                ("duration", duration.as_str()),
                ("fingerprint", fingerprint),
                ("meta", "recordings releasegroups releases"),
                ("format", "json"),
            ])
            .send()
            .await
            .map_err(|e| PrismError::Internal(format!("AcoustID request failed: {e}")))?;
        let status = resp.status();
        let text = resp
            .text()
            .await
            .map_err(|e| PrismError::Internal(format!("AcoustID read failed: {e}")))?;
        let parsed: LookupResponse = serde_json::from_str(&text).map_err(|e| {
            PrismError::Internal(format!("AcoustID HTTP {status}: invalid JSON ({e})"))
        })?;
        if parsed.status != "ok" {
            let (code, message) = parsed
                .error
                .map(|e| (e.code.unwrap_or(0), e.message.unwrap_or_default()))
                .unwrap_or((0, String::new()));
            if code == 4 {
                return Err(PrismError::Provider(
                    "AcoustID rejected the API key (error 4). Lookups need an application key \
                     from https://acoustid.org/new-application; the user key on your AcoustID \
                     profile only submits fingerprints"
                        .into(),
                ));
            }
            return Err(PrismError::Internal(format!(
                "AcoustID error {code}: {message}"
            )));
        }
        let mut out = Vec::new();
        for result in parsed.results {
            for rec in result.recordings {
                let Some(title) = rec.title.filter(|t| !t.trim().is_empty()) else {
                    continue;
                };
                let rg_release_dates = rec.releasegroups.iter().flat_map(|g| g.releases.iter());
                let year = rec
                    .releases
                    .iter()
                    .chain(rg_release_dates)
                    .filter_map(|r| r.date.as_ref().and_then(|d| d.year))
                    .min();
                let album = rec
                    .releasegroups
                    .iter()
                    .find_map(|g| g.title.clone())
                    .or_else(|| rec.releases.iter().find_map(|r| r.title.clone()));
                out.push(AcoustIdMatch {
                    acoustid: result.id.clone(),
                    score: result.score,
                    recording_id: rec.id,
                    title,
                    artists: rec.artists.into_iter().map(|a| a.name).collect(),
                    album,
                    year,
                    duration_secs: rec.duration,
                });
            }
        }
        out.sort_by(|a, b| {
            b.score
                .partial_cmp(&a.score)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_decode_round_trip() {
        // Includes large bit gaps (exceptional values) and repeated sub-fingerprints.
        let raw: Vec<u32> = vec![
            0,
            1,
            0x8000_0001,
            0xFFFF_FFFF,
            0x1234_5678,
            0x1234_5678,
            0x0001_0000,
            0xDEAD_BEEF,
        ];
        let encoded = encode_fingerprint(&raw);
        let (algorithm, decoded) = decode_fingerprint(&encoded).unwrap();
        assert_eq!(algorithm, 1, "TEST2 is algorithm id 1");
        assert_eq!(decoded, raw);
        assert!(!encoded.contains('=') && !encoded.contains('+') && !encoded.contains('/'));
    }

    #[test]
    fn decode_rejects_garbage() {
        assert!(decode_fingerprint("AQ").is_err());
        assert!(decode_fingerprint("!!!").is_err());
    }

    #[test]
    fn similarity_bounds() {
        let a: Vec<u32> = (0..200u32).map(|i| i.wrapping_mul(2_654_435_761)).collect();
        assert!((fingerprint_similarity(&a, &a, 10) - 1.0).abs() < 1e-6);
        let shifted: Vec<u32> = a[5..].to_vec();
        assert!((fingerprint_similarity(&a, &shifted, 10) - 1.0).abs() < 1e-6);
        let other: Vec<u32> = (0..200u32)
            .map(|i| (i + 7).wrapping_mul(0x9E37_79B1).rotate_left(13))
            .collect();
        assert!(fingerprint_similarity(&a, &other, 10) < 0.65);
    }
}
