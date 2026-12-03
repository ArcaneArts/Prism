use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use prism_core::{PrismError, Result};
use tokio::process::Command;

#[derive(Debug, Clone)]
pub struct TrickplayOutput {
    pub sprite_path: PathBuf,
    pub vtt_path: PathBuf,
    pub sprite_size: u64,
    pub vtt_size: u64,
}

/// Generates a compact trickplay sprite JPEG + WebVTT timeline cue file for scrubbing.
pub async fn generate_trickplay_for_local_file(
    video_path: &Path,
    artifacts_dir: &Path,
    fingerprint: &str,
    duration_ms: i64,
    sprite_url_ref: &str,
) -> Result<TrickplayOutput> {
    let dir = artifacts_dir.join("trickplay");
    tokio::fs::create_dir_all(&dir)
        .await
        .map_err(|e| PrismError::Media(format!("create trickplay dir failed: {e}")))?;

    let sprite_path = dir.join(format!("{fingerprint}.jpg"));
    let vtt_path = dir.join(format!("{fingerprint}.vtt"));

    let duration_secs = (duration_ms.max(1000) as f64) / 1000.0;
    let interval_secs: f64 = if duration_secs <= 30.0 {
        1.0
    } else if duration_secs <= 600.0 {
        5.0
    } else {
        10.0
    };
    let tile_w = 160u32;
    let tile_h = 90u32;
    let cols = 5u32;
    let max_tiles = ((duration_secs / interval_secs).ceil() as u32).clamp(1, 25);
    let rows = max_tiles.div_ceil(cols);

    let vf = format!(
        "fps=1/{interval_secs},scale={tile_w}:{tile_h}:force_original_aspect_ratio=decrease,pad={tile_w}:{tile_h}:(ow-iw)/2:(oh-ih)/2,tile={cols}x{rows}"
    );

    let out = Command::new("ffmpeg")
        .arg("-y")
        .arg("-hide_banner")
        .arg("-loglevel")
        .arg("error")
        .arg("-i")
        .arg(video_path)
        .arg("-vf")
        .arg(&vf)
        .arg("-frames:v")
        .arg("1")
        .arg("-q:v")
        .arg("6")
        .arg(&sprite_path)
        .output()
        .await
        .map_err(|e| PrismError::Media(format!("failed to invoke ffmpeg for trickplay: {e}")))?;

    if !out.status.success() {
        return Err(PrismError::Media(format!(
            "ffmpeg trickplay failed: {}",
            String::from_utf8_lossy(&out.stderr)
        )));
    }

    let mut vtt = String::from("WEBVTT\n\n");
    for i in 0..max_tiles {
        let start = (i as f64) * interval_secs;
        let end = ((i + 1) as f64 * interval_secs).min(duration_secs);
        let col = i % cols;
        let row = i / cols;
        let x = col * tile_w;
        let y = row * tile_h;
        let _ = writeln!(
            vtt,
            "{} --> {}\n{}#xywh={},{},{},{}\n",
            format_vtt_ts(start),
            format_vtt_ts(end),
            sprite_url_ref,
            x,
            y,
            tile_w,
            tile_h
        );
    }

    tokio::fs::write(&vtt_path, vtt.as_bytes())
        .await
        .map_err(|e| PrismError::Media(format!("write trickplay vtt failed: {e}")))?;

    let sprite_size = tokio::fs::metadata(&sprite_path)
        .await
        .map(|m| m.len())
        .unwrap_or(0);
    let vtt_size = vtt.len() as u64;

    Ok(TrickplayOutput {
        sprite_path,
        vtt_path,
        sprite_size,
        vtt_size,
    })
}

fn format_vtt_ts(secs: f64) -> String {
    let total_ms = (secs * 1000.0).round() as u64;
    let h = total_ms / 3_600_000;
    let m = (total_ms % 3_600_000) / 60_000;
    let s = (total_ms % 60_000) / 1000;
    let ms = total_ms % 1000;
    format!("{h:02}:{m:02}:{s:02}.{ms:03}")
}
