//! Reads one text track out of a video file as WebVTT.

use std::path::Path;

use prism_core::{PrismError, Result};
use tokio::fs;

use crate::{ffmpeg, supervisor, TranscodeInput};

const OUTPUT: &str = "track.vtt";
/// Far more than hours of dialogue. FFmpeg stops writing here.
const MAX_BYTES: u64 = 16 * 1024 * 1024;

/// Cue times count from the start of the file, like a conversion's. FFmpeg reads the whole input
/// for containers that interleave their captions, and stops when this future is dropped.
/// `directory` must be private to this call.
pub async fn extract_subtitle(
    mut input: TranscodeInput,
    stream_index: i32,
    directory: &Path,
) -> Result<String> {
    let mut command = ffmpeg::executable()?;
    command.args(["-y", "-nostdin", "-hide_banner", "-loglevel", "error"]);
    ffmpeg::add_input(&mut command, &input)?;
    command
        .arg("-map")
        .arg(format!("0:{stream_index}"))
        .args(["-c:s", "webvtt", "-f", "webvtt", "-fs"])
        .arg(MAX_BYTES.to_string())
        .arg(OUTPUT);
    let failed =
        |reason: &str| PrismError::Transcode(format!("Cannot read these captions: {reason}"));
    let mut child = supervisor::spawn(command, directory)
        .await
        .map_err(|error| failed(&format!("FFmpeg did not start ({:?})", error.kind())))?;
    // Closing this connection stops a supervised FFmpeg, and waiting would close it.
    let _connection = child.stdin.take();
    let diagnosis = tokio::spawn(ffmpeg::diagnostics(
        child.stderr.take().expect("piped FFmpeg stderr"),
    ));
    let status = tokio::select! {
        biased;
        error = ffmpeg::input_failure(&mut input) => return Err(error),
        status = child.wait() => status
            .map_err(|error| failed(&format!("FFmpeg was lost ({:?})", error.kind())))?,
    };
    if !status.success() {
        let hint = diagnosis
            .await
            .map_or("unknown error", ffmpeg::Diagnostic::hint);
        return Err(failed(hint));
    }
    let output = fs::read(directory.join(OUTPUT))
        .await
        .map_err(|error| failed(&format!("no output ({:?})", error.kind())))?;
    if output.len() as u64 >= MAX_BYTES {
        return Err(failed("the track is too large"));
    }
    Ok(String::from_utf8_lossy(&output).into_owned())
}
