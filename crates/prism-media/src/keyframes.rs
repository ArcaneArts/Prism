//! Opt-in video keyframe perceptual hashing for stubborn video files.
//!
//! Frames are sampled at fixed fractions of the runtime with the existing FFmpeg tooling
//! (`-ss` seek, one frame each, scaled to a 32×32 grayscale thumbnail), so a re-encode, a
//! resolution change or a different codec of the same video samples the same moments. Each frame
//! gets a 64-bit dHash (gradient) and a 64-bit pHash (DCT); near-uniform frames (black, fades)
//! are skipped because they carry no identity. Read-only: FFmpeg only reads the source.

use std::path::Path;

use prism_core::{PrismError, Result};
use tokio::process::Command;

pub const KEYFRAME_SIDE: usize = 32;
pub const KEYFRAME_SAMPLES: usize = 16;
/// Bump when sampling or hashing changes (stored as `algorithm_version`).
pub const KEYFRAME_ALGORITHM_VERSION: i32 = 1;
/// Per-frame Hamming bound for "same picture" on each of dHash and pHash.
pub const FRAME_MATCH_BITS: u32 = 12;
/// Frames are compared against reference frames within this runtime distance (‰).
pub const POSITION_TOLERANCE_PERMILLE: u16 = 30;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyframeHash {
    /// Position in the runtime, in thousandths.
    pub position_permille: u16,
    pub dhash: u64,
    pub phash: u64,
}

/// Sample positions (‰): evenly spread over 5%..95% to stay clear of cold opens and fades.
pub fn sample_positions(count: usize) -> Vec<u16> {
    let count = count.max(1);
    (0..count)
        .map(|i| (50.0 + 900.0 * (i as f64 + 0.5) / count as f64).round() as u16)
        .collect()
}

/// Grabs one 32×32 grayscale frame at `at_ms`.
pub async fn grab_gray_frame(path: &Path, at_ms: i64) -> Result<Vec<u8>> {
    let out = Command::from(prism_core::media_tools::ffmpeg()?)
        .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-ss"])
        .arg(format!("{:.3}", at_ms.max(0) as f64 / 1000.0))
        .arg("-i")
        .arg(path)
        .args([
            "-map",
            "0:v:0",
            "-frames:v",
            "1",
            "-an",
            "-sn",
            "-dn",
            "-vf",
        ])
        .arg(format!(
            "scale={KEYFRAME_SIDE}:{KEYFRAME_SIDE}:flags=area,format=gray"
        ))
        .args(["-f", "rawvideo", "pipe:1"])
        .kill_on_drop(true)
        .output()
        .await
        .map_err(|e| PrismError::Media(format!("ffmpeg keyframe spawn failed: {e}")))?;
    if !out.status.success() {
        return Err(PrismError::Media(format!(
            "ffmpeg keyframe extraction failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    if out.stdout.len() != KEYFRAME_SIDE * KEYFRAME_SIDE {
        return Err(PrismError::Media(format!(
            "ffmpeg returned {} bytes for a keyframe",
            out.stdout.len()
        )));
    }
    Ok(out.stdout)
}

/// Samples and hashes `count` frames of a video of `duration_ms`.
pub async fn hash_video_keyframes(
    path: &Path,
    duration_ms: i64,
    count: usize,
) -> Result<Vec<KeyframeHash>> {
    if duration_ms <= 0 {
        return Err(PrismError::Media("video has no duration to sample".into()));
    }
    let mut out = Vec::new();
    let mut last_err = None;
    for pos in sample_positions(count) {
        let at = duration_ms * pos as i64 / 1000;
        match grab_gray_frame(path, at).await {
            Ok(frame) if is_informative(&frame) => out.push(KeyframeHash {
                position_permille: pos,
                dhash: dhash(&frame),
                phash: phash(&frame),
            }),
            Ok(_) => {}
            Err(e) => last_err = Some(e),
        }
    }
    if out.is_empty() {
        return Err(
            last_err.unwrap_or_else(|| PrismError::Media("no informative frames to hash".into()))
        );
    }
    Ok(out)
}

/// Frames with almost no luminance variation (black, white, flat fades) are skipped.
pub fn is_informative(gray: &[u8]) -> bool {
    let n = gray.len().max(1) as f64;
    let mean = gray.iter().map(|&v| v as f64).sum::<f64>() / n;
    let var = gray.iter().map(|&v| (v as f64 - mean).powi(2)).sum::<f64>() / n;
    var.sqrt() >= 4.0
}

/// Box-averages a `KEYFRAME_SIDE`² frame down to `w`×`h`.
fn downscale(gray: &[u8], w: usize, h: usize) -> Vec<f64> {
    let s = KEYFRAME_SIDE;
    let mut out = Vec::with_capacity(w * h);
    for y in 0..h {
        let (y0, y1) = (y * s / h, ((y + 1) * s).div_ceil(h).max(y * s / h + 1));
        for x in 0..w {
            let (x0, x1) = (x * s / w, ((x + 1) * s).div_ceil(w).max(x * s / w + 1));
            let mut sum = 0.0;
            for yy in y0..y1.min(s) {
                for xx in x0..x1.min(s) {
                    sum += gray[yy * s + xx] as f64;
                }
            }
            out.push(sum / ((y1.min(s) - y0) * (x1.min(s) - x0)) as f64);
        }
    }
    out
}

/// Difference hash: 9×8 thumbnail, one bit per horizontal neighbour comparison.
pub fn dhash(gray: &[u8]) -> u64 {
    let px = downscale(gray, 9, 8);
    let mut hash = 0u64;
    for y in 0..8 {
        for x in 0..8 {
            if px[y * 9 + x] < px[y * 9 + x + 1] {
                hash |= 1 << (y * 8 + x);
            }
        }
    }
    hash
}

/// Perceptual hash: 2-D DCT-II of the 32×32 frame, the low-frequency 8×8 block compared
/// against its median (DC excluded).
pub fn phash(gray: &[u8]) -> u64 {
    let n = KEYFRAME_SIDE;
    let cos: Vec<f64> = (0..8 * n)
        .map(|i| {
            let (u, x) = (i / n, i % n);
            ((2 * x + 1) as f64 * u as f64 * std::f64::consts::PI / (2 * n) as f64).cos()
        })
        .collect();
    // Rows first (only the 8 lowest frequencies are needed), then columns.
    let mut rows = vec![0.0f64; n * 8];
    for y in 0..n {
        for u in 0..8 {
            rows[y * 8 + u] = (0..n)
                .map(|x| gray[y * n + x] as f64 * cos[u * n + x])
                .sum();
        }
    }
    let mut coeffs = [0.0f64; 64];
    for v in 0..8 {
        for u in 0..8 {
            coeffs[v * 8 + u] = (0..n).map(|y| rows[y * 8 + u] * cos[v * n + y]).sum();
        }
    }
    let mut ac: Vec<f64> = coeffs[1..].to_vec();
    ac.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let median = ac[ac.len() / 2];
    let mut hash = 0u64;
    for (i, c) in coeffs.iter().enumerate().skip(1) {
        if *c > median {
            hash |= 1 << i;
        }
    }
    hash
}

pub fn hamming(a: u64, b: u64) -> u32 {
    (a ^ b).count_ones()
}

/// Serializes `(position, hash)` pairs (10 bytes each, little-endian) for one hash kind.
pub fn encode_hashes(frames: &[KeyframeHash], use_phash: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(frames.len() * 10);
    for f in frames {
        out.extend_from_slice(&f.position_permille.to_le_bytes());
        out.extend_from_slice(&(if use_phash { f.phash } else { f.dhash }).to_le_bytes());
    }
    out
}

/// Joins the stored dHash and pHash blobs back into frames (matched by position).
pub fn decode_hashes(dhash_blob: &[u8], phash_blob: &[u8]) -> Vec<KeyframeHash> {
    let parse = |blob: &[u8]| -> Vec<(u16, u64)> {
        blob.chunks_exact(10)
            .map(|c| {
                (
                    u16::from_le_bytes([c[0], c[1]]),
                    u64::from_le_bytes(c[2..10].try_into().unwrap()),
                )
            })
            .collect()
    };
    let d = parse(dhash_blob);
    let p = parse(phash_blob);
    d.iter()
        .filter_map(|&(pos, dh)| {
            p.iter()
                .find(|(pp, _)| *pp == pos)
                .map(|&(_, ph)| KeyframeHash {
                    position_permille: pos,
                    dhash: dh,
                    phash: ph,
                })
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct KeyframeComparison {
    /// Frames of `candidate` that had a reference frame nearby in the runtime.
    pub compared: usize,
    /// Of those, frames whose best reference match is within [`FRAME_MATCH_BITS`] on both hashes.
    pub matched: usize,
    pub mean_dhash_distance: f32,
    pub mean_phash_distance: f32,
}

impl KeyframeComparison {
    /// Fraction of compared frames that matched (0 when nothing was comparable).
    pub fn confidence(&self) -> f32 {
        if self.compared == 0 {
            0.0
        } else {
            self.matched as f32 / self.compared as f32
        }
    }
}

/// Compares a candidate's frames against a reference's: each candidate frame takes its closest
/// reference frame (by combined Hamming distance) within [`POSITION_TOLERANCE_PERMILLE`].
pub fn compare_keyframes(
    candidate: &[KeyframeHash],
    reference: &[KeyframeHash],
) -> KeyframeComparison {
    let mut compared = 0usize;
    let mut matched = 0usize;
    let (mut dsum, mut psum) = (0u64, 0u64);
    for c in candidate {
        let best = reference
            .iter()
            .filter(|r| {
                r.position_permille.abs_diff(c.position_permille) <= POSITION_TOLERANCE_PERMILLE
            })
            .map(|r| (hamming(c.dhash, r.dhash), hamming(c.phash, r.phash)))
            .min_by_key(|(d, p)| d + p);
        if let Some((d, p)) = best {
            compared += 1;
            dsum += d as u64;
            psum += p as u64;
            if d <= FRAME_MATCH_BITS && p <= FRAME_MATCH_BITS {
                matched += 1;
            }
        }
    }
    let div = compared.max(1) as f32;
    KeyframeComparison {
        compared,
        matched,
        mean_dhash_distance: dsum as f32 / div,
        mean_phash_distance: psum as f32 / div,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gradient(seed: u32) -> Vec<u8> {
        (0..KEYFRAME_SIDE * KEYFRAME_SIDE)
            .map(|i| {
                let (x, y) = ((i % KEYFRAME_SIDE) as u32, (i / KEYFRAME_SIDE) as u32);
                ((x * 7 + y * 3 + seed * 37 + (x * y * seed) % 23) % 256) as u8
            })
            .collect()
    }

    #[test]
    fn hashes_are_stable_under_small_noise_and_differ_across_images() {
        let a = gradient(1);
        let noisy: Vec<u8> = a
            .iter()
            .enumerate()
            .map(|(i, &v)| v.saturating_add((i % 3) as u8))
            .collect();
        let b = gradient(9);
        assert!(hamming(phash(&a), phash(&noisy)) <= 4);
        assert!(hamming(dhash(&a), dhash(&noisy)) <= 6);
        assert!(hamming(phash(&a), phash(&b)) > 16);
    }

    #[test]
    fn flat_frames_are_not_informative() {
        assert!(!is_informative(&[0u8; KEYFRAME_SIDE * KEYFRAME_SIDE]));
        assert!(!is_informative(&[200u8; KEYFRAME_SIDE * KEYFRAME_SIDE]));
        assert!(is_informative(&gradient(3)));
    }

    #[test]
    fn hash_blobs_round_trip_and_compare() {
        let frames: Vec<KeyframeHash> = sample_positions(4)
            .into_iter()
            .enumerate()
            .map(|(i, p)| KeyframeHash {
                position_permille: p,
                dhash: 0xABCD << i,
                phash: 0x1357_9BDF << i,
            })
            .collect();
        let back = decode_hashes(
            &encode_hashes(&frames, false),
            &encode_hashes(&frames, true),
        );
        assert_eq!(back, frames);
        let cmp = compare_keyframes(&frames, &frames);
        assert_eq!((cmp.compared, cmp.matched), (4, 4));
        assert_eq!(cmp.confidence(), 1.0);
        let inverted: Vec<KeyframeHash> = frames
            .iter()
            .map(|f| KeyframeHash {
                dhash: !f.dhash,
                phash: !f.phash,
                ..*f
            })
            .collect();
        assert_eq!(compare_keyframes(&inverted, &frames).matched, 0);
    }

    #[test]
    fn sample_positions_stay_inside_the_runtime() {
        let p = sample_positions(KEYFRAME_SAMPLES);
        assert_eq!(p.len(), KEYFRAME_SAMPLES);
        assert!(p.iter().all(|&x| (50..=950).contains(&x)));
        assert!(p.windows(2).all(|w| w[0] < w[1]));
    }
}
