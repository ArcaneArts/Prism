//! Pure-Rust EBU R128 / ReplayGain 2.0 loudness measurement: `symphonia` decodes any supported
//! audio file to PCM and the `ebur128` crate (a Rust port of libebur128) measures integrated
//! loudness, loudness range and true peak. Read-only: the source file is never modified.

use std::fs::File;
use std::path::Path;

use ebur128::{EbuR128, Mode};
use prism_core::{PrismError, Result};
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{DecoderOptions, CODEC_TYPE_NULL};
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

/// ReplayGain 2.0 reference level.
pub const REPLAYGAIN_REFERENCE_LUFS: f64 = -18.0;

#[derive(Debug, Clone, PartialEq)]
pub struct LoudnessMeasurement {
    pub integrated_lufs: f64,
    pub loudness_range_lu: f64,
    pub true_peak_dbtp: f64,
    /// Gain to reach the ReplayGain 2.0 reference (-18 LUFS).
    pub track_gain_db: f64,
    pub duration_ms: u64,
}

fn err(what: &str, e: impl std::fmt::Display) -> PrismError {
    PrismError::Internal(format!("r128 {what}: {e}"))
}

/// Decodes `path` and measures its loudness.
pub fn measure_r128_file(path: &Path) -> Result<LoudnessMeasurement> {
    measure_r128_file_with_cancel(path, || false)
}

pub fn measure_r128_file_with_cancel(
    path: &Path,
    cancelled: impl FnMut() -> bool,
) -> Result<LoudnessMeasurement> {
    analyze_r128_file(path, cancelled)?
        .ok_or_else(|| err("integrated", "silent or too short to gate"))
}

/// A decoded track can have no blocks above the R128 gate. Return `None`
/// for that completed analysis so background jobs can leave gain unset.
/// Opening, decoding, cancellation and meter failures remain errors.
pub fn analyze_r128_file(
    path: &Path,
    mut cancelled: impl FnMut() -> bool,
) -> Result<Option<LoudnessMeasurement>> {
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

    let mut meter: Option<EbuR128> = None;
    let mut sample_buf: Option<SampleBuffer<f32>> = None;
    let mut frames: u64 = 0;
    let mut rate: u32 = 0;

    loop {
        if cancelled() {
            return Err(PrismError::Media("loudness measurement cancelled".into()));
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
            // Skip a corrupt packet rather than abort the whole measurement.
            Err(SymphoniaError::DecodeError(_)) => continue,
            Err(e) => return Err(err("decode", e)),
        };
        let spec = *decoded.spec();
        let channels = spec.channels.count() as u32;
        if meter.is_none() {
            rate = spec.rate;
            meter = Some(
                EbuR128::new(channels, spec.rate, Mode::I | Mode::LRA | Mode::TRUE_PEAK)
                    .map_err(|e| err("meter", e))?,
            );
        }
        let needed = decoded.capacity() as u64;
        if sample_buf
            .as_ref()
            .is_none_or(|b| (b.capacity() as u64) < needed * channels as u64)
        {
            sample_buf = Some(SampleBuffer::<f32>::new(needed, spec));
        }
        let buf = sample_buf.as_mut().expect("sample buffer");
        buf.copy_interleaved_ref(decoded);
        frames += (buf.samples().len() / channels.max(1) as usize) as u64;
        meter
            .as_mut()
            .expect("meter")
            .add_frames_f32(buf.samples())
            .map_err(|e| err("analyze", e))?;
    }

    let meter = meter.ok_or_else(|| err("decode", "no audio frames"))?;
    let integrated = meter.loudness_global().map_err(|e| err("integrated", e))?;
    if integrated == f64::NEG_INFINITY && frames > 0 {
        return Ok(None);
    }
    if !integrated.is_finite() {
        return Err(err("integrated", "invalid loudness"));
    }
    let lra = meter.loudness_range().unwrap_or(0.0);
    let channels = meter.channels();
    let mut peak = 0.0f64;
    for ch in 0..channels {
        peak = peak.max(meter.true_peak(ch).unwrap_or(0.0));
    }
    let true_peak_dbtp = if peak > 0.0 {
        20.0 * peak.log10()
    } else {
        f64::NEG_INFINITY
    };
    Ok(Some(LoudnessMeasurement {
        integrated_lufs: integrated,
        loudness_range_lu: if lra.is_finite() { lra } else { 0.0 },
        true_peak_dbtp,
        track_gain_db: REPLAYGAIN_REFERENCE_LUFS - integrated,
        duration_ms: if rate > 0 {
            frames * 1000 / rate as u64
        } else {
            0
        },
    }))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::Write;

    /// Writes a 16-bit PCM WAV of a sine at `peak_dbfs` (AES17: full-scale sine = 0 dBFS).
    pub fn write_sine_wav(
        path: &Path,
        freq_hz: f64,
        peak_dbfs: f64,
        seconds: f64,
        channels: u16,
        rate: u32,
    ) {
        let amp = 10f64.powf(peak_dbfs / 20.0);
        let frames = (seconds * rate as f64) as u32;
        let data_len = frames * channels as u32 * 2;
        let mut f = File::create(path).unwrap();
        let mut hdr = Vec::new();
        hdr.extend_from_slice(b"RIFF");
        hdr.extend_from_slice(&(36 + data_len).to_le_bytes());
        hdr.extend_from_slice(b"WAVEfmt ");
        hdr.extend_from_slice(&16u32.to_le_bytes());
        hdr.extend_from_slice(&1u16.to_le_bytes());
        hdr.extend_from_slice(&channels.to_le_bytes());
        hdr.extend_from_slice(&rate.to_le_bytes());
        hdr.extend_from_slice(&(rate * channels as u32 * 2).to_le_bytes());
        hdr.extend_from_slice(&(channels * 2).to_le_bytes());
        hdr.extend_from_slice(&16u16.to_le_bytes());
        hdr.extend_from_slice(b"data");
        hdr.extend_from_slice(&data_len.to_le_bytes());
        f.write_all(&hdr).unwrap();
        let mut data = Vec::with_capacity(data_len as usize);
        for i in 0..frames {
            let s = (amp
                * (2.0 * std::f64::consts::PI * freq_hz * i as f64 / rate as f64).sin()
                * 32767.0)
                .round() as i16;
            for _ in 0..channels {
                data.extend_from_slice(&s.to_le_bytes());
            }
        }
        f.write_all(&data).unwrap();
    }

    #[test]
    fn stereo_1k_sines_match_ebu_tech_3341_levels() {
        let dir = tempfile::tempdir().unwrap();
        // EBU Tech 3341 case 1/2: a stereo 1 kHz sine at X dBFS per channel reads X LUFS.
        for level in [-23.0, -18.0, -30.0] {
            let p = dir.path().join(format!("sine_{level}.wav"));
            write_sine_wav(&p, 1000.0, level, 20.0, 2, 48_000);
            let before = std::fs::metadata(&p).unwrap();
            let m = measure_r128_file(&p).unwrap();
            assert!(
                (m.integrated_lufs - level).abs() <= 0.5,
                "{level} dBFS sine -> {} LUFS",
                m.integrated_lufs
            );
            assert!((m.track_gain_db - (-18.0 - level)).abs() <= 0.5);
            assert!(
                (m.true_peak_dbtp - level).abs() <= 0.6,
                "true peak {} for {level}",
                m.true_peak_dbtp
            );
            assert!(
                m.loudness_range_lu < 1.0,
                "steady tone has ~0 LRA, got {}",
                m.loudness_range_lu
            );
            assert!((m.duration_ms as i64 - 20_000).abs() <= 50);
            let after = std::fs::metadata(&p).unwrap();
            assert_eq!(before.len(), after.len());
            assert_eq!(before.modified().unwrap(), after.modified().unwrap());
        }
    }

    #[test]
    fn mono_and_44k1_are_handled() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("mono.wav");
        // A mono channel is weighted like one stereo channel, i.e. 3 dB below the stereo reading.
        write_sine_wav(&p, 1000.0, -20.0, 10.0, 1, 44_100);
        let m = measure_r128_file(&p).unwrap();
        assert!(
            (m.integrated_lufs - (-23.0)).abs() <= 0.5,
            "mono -20 dBFS -> {}",
            m.integrated_lufs
        );
    }

    #[test]
    fn cancellation_never_returns_a_partial_measurement() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cancel.wav");
        write_sine_wav(&path, 1000.0, -20.0, 4.0, 1, 44_100);
        let mut packets = 0;
        let result = measure_r128_file_with_cancel(&path, || {
            packets += 1;
            packets == 32
        });
        assert!(matches!(result, Err(PrismError::Media(_))));
        assert_eq!(packets, 32);
        assert_eq!(measure_r128_file(&path).unwrap().duration_ms, 4000);
    }

    #[test]
    fn silence_is_an_error_not_a_bogus_gain() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("silence.wav");
        write_sine_wav(&p, 1000.0, -200.0, 3.0, 2, 48_000);
        assert!(measure_r128_file(&p).is_err());
        assert_eq!(analyze_r128_file(&p, || false).unwrap(), None);
    }

    #[test]
    fn short_audio_completes_without_gain_but_invalid_input_fails() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("short.wav");
        write_sine_wav(&path, 1000.0, -20.0, 0.1, 1, 48_000);
        assert_eq!(analyze_r128_file(&path, || false).unwrap(), None);
        std::fs::write(&path, b"broken").unwrap();
        assert!(analyze_r128_file(&path, || false).is_err());
    }
}
