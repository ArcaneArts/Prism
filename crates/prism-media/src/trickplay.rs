use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use prism_core::{PrismError, Result};
use tempfile::TempPath;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;

const TILE_WIDTH: u64 = 160;
const TILE_HEIGHT: u64 = 90;
const COLUMNS: u64 = 5;
const MAX_TILES: u64 = 25;
const MAX_LINEAR_MS: u64 = 125_000;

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
    if duration_ms <= 0 {
        return Err(PrismError::Media("video has no duration to preview".into()));
    }
    let duration_ms = duration_ms as u64;
    let interval_ms = duration_ms.div_ceil(MAX_TILES).max(1000);
    let count = duration_ms.div_ceil(interval_ms);
    let dir = artifacts_dir.join("trickplay");
    tokio::fs::create_dir_all(&dir)
        .await
        .map_err(|e| PrismError::Media(format!("create trickplay dir failed: {e}")))?;

    let sprite_path = dir.join(format!("{fingerprint}.jpg"));
    let vtt_path = dir.join(format!("{fingerprint}.vtt"));

    let mut vtt = String::from("WEBVTT\n\n");
    for index in 0..count {
        let start = index * interval_ms;
        let end = (start + interval_ms).min(duration_ms);
        let left = index % COLUMNS * TILE_WIDTH;
        let top = index / COLUMNS * TILE_HEIGHT;
        let _ = writeln!(
            vtt,
            "{} --> {}\n{sprite_url_ref}#xywh={left},{top},{TILE_WIDTH},{TILE_HEIGHT}\n",
            format_vtt_ts(start),
            format_vtt_ts(end),
        );
    }

    let sprite = tokio::time::timeout(
        Duration::from_secs(120),
        render_sprite(video_path, duration_ms, interval_ms, count),
    )
    .await
    .map_err(|_| PrismError::Media("trickplay generation timed out after 120 s".into()))??;
    let staged_sprite = stage(&dir, &sprite).await?;
    let staged_vtt = stage(&dir, vtt.as_bytes()).await?;
    staged_sprite
        .persist(&sprite_path)
        .map_err(|error| PrismError::Media(format!("publish trickplay JPEG: {error}")))?;
    staged_vtt
        .persist(&vtt_path)
        .map_err(|error| PrismError::Media(format!("publish trickplay timeline: {error}")))?;

    Ok(TrickplayOutput {
        sprite_path,
        vtt_path,
        sprite_size: sprite.len() as u64,
        vtt_size: vtt.len() as u64,
    })
}

async fn stage(dir: &Path, bytes: &[u8]) -> Result<TempPath> {
    let (file, path) = tempfile::NamedTempFile::new_in(dir)
        .map_err(|error| PrismError::Media(format!("create trickplay file: {error}")))?
        .into_parts();
    let mut file = tokio::fs::File::from_std(file);
    file.write_all(bytes)
        .await
        .map_err(|error| PrismError::Media(format!("write trickplay file: {error}")))?;
    file.flush()
        .await
        .map_err(|error| PrismError::Media(format!("flush trickplay file: {error}")))?;
    Ok(path)
}

fn ffmpeg() -> Result<Command> {
    let mut command = Command::from(prism_core::media_tools::ffmpeg()?);
    command
        .args([
            "-nostdin",
            "-v",
            "error",
            "-threads",
            "1",
            "-filter_threads",
            "1",
        ])
        .kill_on_drop(true);
    Ok(command)
}

async fn render_sprite(
    video: &Path,
    duration_ms: u64,
    interval_ms: u64,
    count: u64,
) -> Result<Vec<u8>> {
    let scale = format!("scale={TILE_WIDTH}:{TILE_HEIGHT}:force_original_aspect_ratio=decrease,pad={TILE_WIDTH}:{TILE_HEIGHT}:(ow-iw)/2:(oh-ih)/2");
    let tile = format!(
        "tile={COLUMNS}x{}:nb_frames={count}",
        count.div_ceil(COLUMNS)
    );
    let mut encoder = ffmpeg()?;
    let frames = if duration_ms <= MAX_LINEAR_MS {
        encoder.arg("-i").arg(video).args(["-map", "0:V:0", "-vf"]).arg(format!(
            "fps=1000/{interval_ms}:start_time=0:round=up:eof_action=pass,{scale},tpad=stop_mode=clone:stop={count},{tile}"
        ));
        Vec::new()
    } else {
        let frame_size = (TILE_WIDTH * TILE_HEIGHT * 3 / 2) as usize;
        let mut frames = Vec::with_capacity(frame_size * count as usize);
        for index in 0..count {
            let at_ms = index * interval_ms;
            let mut decoder = ffmpeg()?;
            decoder
                .arg("-ss")
                .arg(format!("{at_ms}ms"))
                .arg("-i")
                .arg(video)
                .args([
                    "-map",
                    "0:V:0",
                    "-vf",
                    &scale,
                    "-frames:v",
                    "1",
                    "-pix_fmt",
                    "yuv420p",
                    "-f",
                    "rawvideo",
                    "pipe:1",
                ]);
            let sample = run(&mut decoder, &[], &format!("sample at {at_ms} ms")).await?;
            if sample.len() != frame_size {
                return Err(PrismError::Media(format!(
                    "incomplete trickplay frame at {at_ms} ms"
                )));
            }
            frames.extend_from_slice(&sample);
        }
        encoder
            .args(["-f", "rawvideo", "-pix_fmt", "yuv420p", "-s"])
            .arg(format!("{TILE_WIDTH}x{TILE_HEIGHT}"))
            .args(["-i", "pipe:0", "-vf", &tile]);
        frames
    };
    encoder.args([
        "-frames:v",
        "1",
        "-q:v",
        "6",
        "-pix_fmt",
        "yuvj420p",
        "-c:v",
        "mjpeg",
        "-f",
        "image2pipe",
        "pipe:1",
    ]);
    run(&mut encoder, &frames, "encode JPEG").await
}

async fn run(command: &mut Command, frames: &[u8], operation: &str) -> Result<Vec<u8>> {
    if !frames.is_empty() {
        command.stdin(Stdio::piped());
    }
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| PrismError::Media(format!("start ffmpeg to {operation}: {error}")))?;
    let input = child.stdin.take();
    let write_frames = async move {
        if let Some(mut input) = input {
            input.write_all(frames).await?;
        }
        Ok(())
    };
    let mut stderr = child.stderr.take().expect("piped ffmpeg diagnostics");
    let diagnostics = async move {
        let mut message = Vec::new();
        (&mut stderr).take(4096).read_to_end(&mut message).await?;
        tokio::io::copy(&mut stderr, &mut tokio::io::sink()).await?;
        Ok(message)
    };
    let (_, output, message) =
        tokio::try_join!(write_frames, child.wait_with_output(), diagnostics)
            .map_err(|error| PrismError::Media(format!("trickplay {operation}: {error}")))?;
    if !output.status.success() || output.stdout.is_empty() {
        let text = String::from_utf8_lossy(&message);
        let reason = [
            "Permission denied",
            "No such file or directory",
            "Invalid data found",
            "Unknown encoder",
            "No such filter",
            "matches no streams",
        ]
        .into_iter()
        .find(|reason| text.contains(reason))
        .unwrap_or("no usable output");
        return Err(PrismError::Media(format!(
            "ffmpeg could not {operation}: {reason} ({})",
            output.status
        )));
    }
    Ok(output.stdout)
}

fn format_vtt_ts(total_ms: u64) -> String {
    let hours = total_ms / 3_600_000;
    let minutes = (total_ms % 3_600_000) / 60_000;
    let seconds = (total_ms % 60_000) / 1000;
    let ms = total_ms % 1000;
    format!("{hours:02}:{minutes:02}:{seconds:02}.{ms:03}")
}
