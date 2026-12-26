use std::future::Future;
use std::path::Path;
use std::process::ExitStatus;
use std::time::Duration;

use prism_core::{HdrSource, PrismError, Result};
use tokio::fs;
use tokio::io::AsyncReadExt;
use tokio::process::{Child, ChildStderr, Command};
use tokio::sync::oneshot;
use tokio::time::{sleep, Instant};
use tracing::info;

use crate::fmp4::STORAGE_HINT;
use crate::hls::{OutputMeter, INDEX};
use crate::hwaccel::{Encoder, FallbackReason};
use crate::{
    AudioCodec, TranscodeInput, TranscodeMode, TranscodePlan, TranscodeRequest, VideoCodec,
};

const START_TIMEOUT: Duration = Duration::from_secs(15);
const STALL_TIMEOUT: Duration = Duration::from_secs(120);
pub(super) const FIRST_PACKET: &str = "first-video.framecrc";
const REMOTE_FORMATS: &str = concat!(
    "mov,mp4,m4a,3gp,3g2,mj2,matroska,webm,avi,mpeg,mpegts,asf,flv,ogg,mp3,flac,wav,",
    "aac,ac3,eac3,dts,truehd,aiff,ape,wv,musepack,musepack8,dsf,caf,amr,h264,hevc,av1,obu,ivf"
);

pub(super) fn seeks_to_keyframe(req: &TranscodeRequest) -> bool {
    req.start_position_ms.is_some_and(|start| start > 0) && req.plan.copies_video()
}

fn first_pts_ms(report: &str) -> Option<i64> {
    let mut lines = report.lines();
    let (num, den) = lines
        .find_map(|line| line.strip_prefix("#tb 0: "))?
        .split_once('/')?;
    let numerator: i128 = num.parse().ok()?;
    let denominator: i128 = den.parse().ok()?;
    if numerator <= 0 || denominator <= 0 {
        return None;
    }
    let packet = lines.find(|line| line.starts_with("0,"))?;
    let pts: i64 = packet.split(',').nth(2)?.trim().parse().ok()?;
    let millis = (i128::from(pts) * 1000).checked_mul(numerator)? / denominator;
    millis.try_into().ok()
}

pub(super) async fn keyframe_start_ms(output: &Path, requested_ms: i64) -> i64 {
    let report = fs::read_to_string(output.join(FIRST_PACKET))
        .await
        .unwrap_or_default();
    match first_pts_ms(&report) {
        Some(offset) => requested_ms.saturating_add(offset).clamp(0, requested_ms),
        None => {
            tracing::warn!("FFmpeg did not report the first copied video timestamp");
            requested_ms
        }
    }
}

pub(super) const INSTALL_HINT: &str = "check that FFmpeg is installed and executable in PRISM_MEDIA_TOOLS_DIR, the app's prism-tools directory or PATH";

pub(super) fn executable() -> Result<Command> {
    prism_core::media_tools::ffmpeg()
        .map(Command::from)
        .map_err(|err| PrismError::Transcode(err.to_string()))
}

pub(super) fn add_input(cmd: &mut Command, input: &TranscodeInput) -> Result<()> {
    match input {
        TranscodeInput::Local(path) => {
            let input = std::path::absolute(path).map_err(|error| {
                PrismError::Transcode(format!("cannot resolve the local input: {error}"))
            })?;
            cmd.args(["-protocol_whitelist", "file", "-i"]).arg(input);
        }
        TranscodeInput::Loopback { url, .. } => {
            cmd.args(["-protocol_whitelist", "http,tcp"]).args([
                "-format_whitelist",
                REMOTE_FORMATS,
                "-i",
                url,
            ]);
        }
    }
    Ok(())
}

fn command(req: &TranscodeRequest, encoder: Encoder) -> Result<Command> {
    let mut cmd = executable()?;
    cmd.args([
        "-y",
        "-nostdin",
        "-hide_banner",
        "-loglevel",
        "error",
        "-xerror",
    ]);
    encoder.configure_device(&mut cmd);
    if let Some(start_ms) = req.start_position_ms.filter(|&ms| ms > 0) {
        cmd.arg("-ss")
            .arg(format!("{:.3}", start_ms as f64 / 1000.0));
        if seeks_to_keyframe(req) {
            cmd.arg("-noaccurate_seek");
        }
    }
    add_input(&mut cmd, &req.input)?;
    // Without this FFmpeg adds a caption track to a copied stream, where nothing reads it and a
    // damaged one ends the conversion.
    cmd.arg("-sn");
    if req.plan.adaptive() {
        let track = req
            .plan
            .audio_stream_index
            .map_or_else(|| "0:a:0".into(), |index| format!("0:{index}"));
        for _ in req.plan.playlists() {
            cmd.args(["-map", "0:V:0", "-map", &track]);
        }
    } else if let Some(index) = req.plan.audio_stream_index {
        cmd.args(["-map", "0:V:0?", "-map"])
            .arg(format!("0:{index}"));
    } else if matches!(req.plan.mode(), TranscodeMode::FullVideo { .. }) {
        cmd.args(["-map", "0:V:0", "-map", "0:a:0?"]);
    }
    let segment_secs = req.settings.hls_segment_duration_secs;
    encoder.configure(&mut cmd);
    match req.plan.mode() {
        TranscodeMode::Remux => {
            cmd.args(["-c:v", "copy", "-c:a", "copy"]);
        }
        TranscodeMode::AudioOnly {
            audio,
            audio_bps,
            copy_video,
        } => {
            if copy_video {
                cmd.args(["-c:v", "copy"]);
            } else {
                cmd.arg("-vn");
            }
            encode_audio(&mut cmd, audio, audio_bps);
        }
        TranscodeMode::FullVideo {
            video,
            hdr,
            audio,
            video_bps,
            peak_bps,
            low_video_bps,
            audio_bps,
        } => {
            if hdr.is_some() {
                cmd.args([
                    "-color_primaries:v",
                    "bt709",
                    "-color_trc:v",
                    "bt709",
                    "-colorspace:v",
                    "bt709",
                    "-color_range:v",
                    "tv",
                ]);
            }
            cmd.arg("-force_key_frames:v")
                .arg(format!("expr:gte(t,n_forced*{segment_secs})"));
            let capped = req.plan.limit_bps().is_some();
            if video == VideoCodec::Vp9 && (capped || low_video_bps.is_some()) {
                cmd.args(["-max-intra-rate", "300", "-undershoot-pct", "100"]);
            }
            let edge = match video_bps {
                ..50_000 => 256,
                50_000..120_000 => 384,
                120_000..300_000 => 640,
                300_000..750_000 => 854,
                750_000..2_000_000 => 1280,
                _ => 0,
            };
            video_rate(
                &mut cmd,
                encoder,
                0,
                video_bps,
                capped.then_some(peak_bps),
                edge,
                hdr,
            );
            if let Some(low) = low_video_bps {
                video_rate(&mut cmd, encoder, 1, low, Some(low + low / 10), 480, hdr);
            }
            encode_audio(&mut cmd, audio, audio_bps);
        }
    }
    if let Some(channels) = req.plan.encoded_audio_channels() {
        cmd.arg("-ac").arg(channels.to_string());
    }
    let flags = if matches!(req.plan.mode(), TranscodeMode::FullVideo { .. }) {
        "temp_file+independent_segments"
    } else {
        "temp_file"
    };
    cmd.args(["-f", "hls", "-hls_time"])
        .arg(segment_secs.to_string())
        .args(["-hls_list_size", "0"])
        .args(["-hls_playlist_type", "event", "-hls_segment_type", "fmp4"])
        .args(["-hls_flags", flags]);
    let (init, segments, playlist) = if req.plan.adaptive() {
        cmd.args([
            "-var_stream_map",
            "v:0,a:0,name:main v:1,a:1,name:low",
            "-master_pl_name",
            INDEX,
        ]);
        ("init_%v.mp4", "seg_%v_%05d.m4s", "%v.m3u8")
    } else {
        ("init.mp4", "seg_%05d.m4s", INDEX)
    };
    cmd.args([
        "-hls_fmp4_init_filename",
        init,
        "-hls_segment_filename",
        segments,
        playlist,
    ]);
    if seeks_to_keyframe(req) {
        cmd.args(["-map", "0:V:0?", "-c", "copy", "-frames", "1"])
            .args([
                "-avoid_negative_ts",
                "disabled",
                "-flush_packets",
                "1",
                "-f",
                "framecrc",
            ])
            .arg(FIRST_PACKET);
    }
    Ok(cmd)
}

fn video_rate(
    cmd: &mut Command,
    encoder: Encoder,
    stream: u8,
    target: i64,
    peak: Option<i64>,
    edge: i32,
    hdr: Option<HdrSource>,
) {
    cmd.arg(format!("-b:v:{stream}")).arg(target.to_string());
    if let Some(mut peak) = peak {
        if encoder == Encoder::Vp9 {
            cmd.arg(format!("-minrate:v:{stream}"))
                .arg(target.to_string());
            peak = target;
        }
        cmd.arg(format!("-maxrate:v:{stream}"))
            .arg(peak.to_string())
            .arg(format!("-bufsize:v:{stream}"))
            .arg((peak / 2).to_string());
    }
    let mut filters = Vec::new();
    let resize = if edge > 0 {
        format!("'min(iw,{edge})':'min(ih,{edge})':force_original_aspect_ratio=decrease:force_divisible_by=2")
    } else {
        String::new()
    };
    if let Some(source) = hdr {
        filters.push(crate::hdr::filters(source, &resize));
    } else if !resize.is_empty() {
        filters.push(format!("scale={resize}"));
    }
    if encoder.needs_upload() {
        filters.push("format=nv12,hwupload".into());
    }
    if !filters.is_empty() {
        cmd.arg(format!("-filter:v:{stream}"))
            .arg(filters.join(","));
    }
}

fn encode_audio(cmd: &mut Command, audio: AudioCodec, audio_bps: i64) {
    match audio {
        AudioCodec::Aac => cmd.args(["-c:a", "aac"]),
        AudioCodec::Opus => cmd.args(["-c:a", "libopus", "-ar", "48000", "-vbr", "off"]),
    };
    cmd.arg("-b:a").arg(audio_bps.to_string());
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Diagnostic {
    Encoder,
    Path(&'static str),
    Other(&'static str),
    Unknown,
}

impl Diagnostic {
    pub(super) fn hint(self) -> &'static str {
        match self {
            Self::Encoder => "requested encoder unavailable",
            Self::Path(message) | Self::Other(message) => message,
            Self::Unknown => "check the input format and encoder settings",
        }
    }

    fn observe(&mut self, text: &str) {
        if matches!(self, Self::Other(_)) {
            return;
        }
        for (message, hint) in [
            ("Cannot start FFmpeg", INSTALL_HINT),
            ("No space left on device", STORAGE_HINT),
            ("File too large", STORAGE_HINT),
            ("Disk quota exceeded", STORAGE_HINT),
            (
                "No such filter: 'lut3d'",
                "HDR conversion requires FFmpeg with the lut3d filter",
            ),
            ("corrupt input packet", "incomplete or damaged media input"),
            ("partial file", "incomplete or damaged media input"),
            ("Invalid data found", "incomplete or damaged media input"),
        ] {
            if text.contains(message) {
                *self = Self::Other(hint);
                return;
            }
        }
        if *self == Self::Encoder
            || text.contains("Device creation failed:")
            || text.contains("for option 'init_hw_device'")
        {
            *self = Self::Encoder;
        } else if text.contains("Permission denied") {
            *self = Self::Path("check input and scratch directory permissions");
        } else if text.contains("No such file or directory") {
            *self = Self::Path("input or scratch directory unavailable");
        } else if *self == Self::Unknown && text.contains("Unknown encoder") {
            *self = Self::Encoder;
        }
    }
}

pub(super) async fn diagnostics(mut stderr: ChildStderr) -> Diagnostic {
    let mut buffer = [0; 8192];
    let mut retained = 0;
    let mut reason = Diagnostic::Unknown;
    while let Ok(count) = stderr.read(&mut buffer[retained..]).await {
        if count == 0 {
            break;
        }
        let end = retained + count;
        reason.observe(&String::from_utf8_lossy(&buffer[..end]));
        retained = end.min(64);
        buffer.copy_within(end - retained..end, 0);
    }
    reason
}

type Ready = Option<oneshot::Sender<Result<Encoder>>>;

fn publish(ready: &mut Ready, encoder: Encoder) -> Result<()> {
    if let Some(sender) = ready.take() {
        sender
            .send(Ok(encoder))
            .map_err(|_| PrismError::Transcode("playback request cancelled".into()))?;
    }
    Ok(())
}

enum End {
    Stopped,
    OutputLimit,
    StartupTimeout,
    OpeningOverLimit,
    Stalled,
    InputFailed(PrismError),
    Exited(ExitStatus),
}

async fn monitor(
    child: &mut Child,
    output: &Path,
    plan: TranscodePlan,
    max_output_mib: u64,
    encoder: Encoder,
    ready: &mut Ready,
) -> Result<End> {
    let started = Instant::now();
    let mut progress = vec![(0, started); plan.playlists().len()];
    let mut meter = (max_output_mib > 0).then(|| OutputMeter::new(output, plan));
    loop {
        let interval = if ready.is_some() {
            Duration::from_millis(60)
        } else if meter.is_some() {
            Duration::from_millis(250)
        } else {
            Duration::from_secs(2)
        };
        tokio::select! {
            biased;
            result = child.wait() => return result.map(End::Exited).map_err(|error| PrismError::Transcode(format!("wait for FFmpeg failed: {error}"))),
            _ = sleep(interval) => {}
        }
        if let Some(current) = meter.take() {
            let (updated, bytes) = current.sample().await.map_err(|_| {
                PrismError::Transcode(format!("cannot measure HLS output; {STORAGE_HINT}"))
            })?;
            if exceeds_output_limit(bytes, max_output_mib) {
                return Ok(End::OutputLimit);
            }
            meter = Some(updated);
        }
        if ready.is_some() {
            if let Some(checked) = plan.playable_output(output, false).await? {
                if exceeds_output_limit(checked.bytes, max_output_mib) {
                    return Ok(End::OutputLimit);
                }
                if checked.opening_over_limit && encoder.fallback(FallbackReason::Bitrate).is_some()
                {
                    return Ok(End::OpeningOverLimit);
                }
                publish(ready, encoder)?;
            } else if started.elapsed() >= START_TIMEOUT {
                return Ok(End::StartupTimeout);
            }
            continue;
        }
        for (playlist, (bytes, advanced)) in plan.playlists().iter().zip(&mut progress) {
            let size = fs::metadata(output.join(playlist.name))
                .await
                .map_or(0, |meta| meta.len());
            if size > *bytes {
                *bytes = size;
                *advanced = Instant::now();
            } else if advanced.elapsed() >= STALL_TIMEOUT {
                return Ok(End::Stalled);
            }
        }
    }
}

pub(super) async fn input_failure(input: &mut TranscodeInput) -> PrismError {
    match input {
        TranscodeInput::Local(_) => std::future::pending().await,
        TranscodeInput::Loopback { serve, .. } => serve
            .await
            .err()
            .unwrap_or_else(|| PrismError::Transcode("remote input closed unexpectedly".into())),
    }
}

async fn attempt(
    req: &mut TranscodeRequest,
    encoder: Encoder,
    output: &Path,
    ready: &mut Ready,
    stop: impl Future<Output = ()>,
) -> Result<(End, Diagnostic)> {
    info!(session_id = %req.session_id, plan = ?req.plan, ?encoder, "starting FFmpeg fMP4 HLS session");
    let mut child = crate::supervisor::spawn(command(req, encoder)?, output)
        .await
        .map_err(|error| PrismError::Transcode(format!("failed to start HLS process: {error}")))?;
    let worker_connection = child.stdin.take();
    let drain = tokio::spawn(diagnostics(
        child.stderr.take().expect("piped FFmpeg stderr"),
    ));
    let result = tokio::select! {
        biased;
        _ = stop => Ok(End::Stopped),
        error = input_failure(&mut req.input) => Ok(End::InputFailed(error)),
        result = monitor(&mut child, output, req.plan, req.settings.max_output_mib, encoder, ready) => result,
    };
    let supervised = worker_connection.is_some();
    drop(worker_connection);
    if !matches!(result, Ok(End::Exited(_))) {
        if !supervised {
            let _ = child.start_kill();
        }
        let _ = child.wait().await;
    }
    let diagnosis = drain
        .await
        .unwrap_or(Diagnostic::Other("unable to read FFmpeg diagnostics"));
    Ok((result?, diagnosis))
}

pub(super) struct RunFailure {
    pub error: PrismError,
    pub hint: String,
}

fn exceeds_output_limit(bytes: u64, limit_mib: u64) -> bool {
    limit_mib > 0 && bytes > limit_mib.saturating_mul(1024 * 1024)
}

fn output_limit_failure(limit_mib: u64) -> RunFailure {
    let hint = format!("output exceeded the {limit_mib} MiB limit per conversion. Try another version or ask an admin to raise the limit");
    RunFailure {
        error: PrismError::Transcode(hint.clone()),
        hint,
    }
}

impl From<PrismError> for RunFailure {
    fn from(error: PrismError) -> Self {
        Self {
            error,
            hint: "check the worker log for the conversion error".into(),
        }
    }
}

async fn check_local_input(path: std::path::PathBuf) -> std::result::Result<(), RunFailure> {
    tokio::task::spawn_blocking(move || crate::Mp4Input::check_local(&path))
        .await
        .map_err(|_| PrismError::Transcode("media input check interrupted".into()))?
        .map_err(|error| RunFailure {
            error,
            hint: "finish copying or restore the damaged MP4 file".into(),
        })
}

async fn completed_output(
    plan: TranscodePlan,
    max_output_mib: u64,
    output: &Path,
) -> std::result::Result<crate::hls::PlayableOutput, RunFailure> {
    let checked = match plan.playable_output(output, true).await {
        Ok(Some(checked)) => checked,
        result => {
            return Err(RunFailure {
                error: result.err().unwrap_or_else(|| {
                    PrismError::Transcode(format!(
                        "FFmpeg produced no complete playable HLS stream; {STORAGE_HINT}"
                    ))
                }),
                hint: STORAGE_HINT.into(),
            });
        }
    };
    if exceeds_output_limit(checked.bytes, max_output_mib) {
        return Err(output_limit_failure(max_output_mib));
    }
    Ok(checked)
}

pub(super) async fn run(
    mut req: TranscodeRequest,
    output: &Path,
    ready: &mut Ready,
    stop: impl Future<Output = ()>,
    finished: impl FnOnce(u64),
) -> std::result::Result<(), RunFailure> {
    tokio::pin!(stop);
    let hdr = match req.plan.mode() {
        TranscodeMode::FullVideo { hdr, .. } => hdr,
        _ => None,
    };
    if let Some(source) = hdr {
        crate::hdr::prepare(source, output).await.map_err(|_| {
            PrismError::Transcode(format!("cannot write HDR color table; {STORAGE_HINT}"))
        })?;
    }
    let mut encoder = Encoder::select(req.plan, req.settings.hw_accel_preference);
    let bytes = loop {
        let (end, diagnosis) = attempt(&mut req, encoder, output, ready, &mut stop).await?;
        // A short conversion can exit before the first monitor tick. Check
        // the same opening fragments before publishing either kind of job.
        let end = match end {
            End::Exited(status) if status.success() => {
                if let TranscodeInput::Local(path) = &req.input {
                    tokio::select! {
                        _ = &mut stop => return Ok(()),
                        result = check_local_input(path.clone()) => result?,
                    }
                }
                let checked =
                    completed_output(req.plan, req.settings.max_output_mib, output).await?;
                if ready.is_none()
                    || !checked.opening_over_limit
                    || encoder.fallback(FallbackReason::Bitrate).is_none()
                {
                    break checked.bytes;
                }
                End::OpeningOverLimit
            }
            other => other,
        };
        let (failure, reason) = match end {
            End::Stopped => return Ok(()),
            End::OutputLimit => return Err(output_limit_failure(req.settings.max_output_mib)),
            End::Stalled => {
                return Err(RunFailure {
                    error: PrismError::Transcode("FFmpeg stopped producing HLS segments".into()),
                    hint: "FFmpeg produced no new segments for two minutes".into(),
                });
            }
            End::InputFailed(error) => {
                return Err(RunFailure {
                    error,
                    hint: "the worker could not read the remote media".into(),
                });
            }
            End::Exited(status) => (
                format!("FFmpeg exited with {status}: {}", diagnosis.hint()),
                FallbackReason::Startup,
            ),
            End::StartupTimeout => (
                "timed out waiting for the first HLS segment".into(),
                FallbackReason::Startup,
            ),
            End::OpeningOverLimit => (
                "opening HLS segment exceeded the bitrate limit".into(),
                FallbackReason::Bitrate,
            ),
        };
        let Some(fallback) = encoder.fallback(reason).filter(|_| {
            ready.is_some() && matches!(diagnosis, Diagnostic::Encoder | Diagnostic::Unknown)
        }) else {
            return Err(RunFailure {
                error: PrismError::Transcode(failure),
                hint: diagnosis.hint().into(),
            });
        };
        tracing::warn!(session_id = %req.session_id, ?encoder, %failure, "retrying hardware startup with libx264");
        tokio::select! {
            biased;
            _ = &mut stop => return Ok(()),
            result = crate::scratch::clear_attempt(output) => result.map_err(|_| {
                PrismError::Transcode(format!("cannot clear partial HLS output; {STORAGE_HINT}"))
            })?,
        }
        encoder = fallback;
    };
    if hdr.is_some() {
        if let Err(error) = fs::remove_file(output.join(crate::hdr::TABLE)).await {
            tracing::warn!(%error, "could not remove HDR color table before session cleanup");
        }
    }
    drop(req.input);
    finished(bytes);
    publish(ready, encoder)?;
    stop.await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_tone_mapping_filter_is_not_a_hardware_failure() {
        let mut reason = Diagnostic::Unknown;
        reason.observe("[AVFilterGraph] No such filter: 'lut3d'");
        reason.observe("Unknown encoder");
        assert!(matches!(reason, Diagnostic::Other(_)));
        assert!(reason.hint().contains("lut3d"));
    }

    #[test]
    fn device_startup_errors_take_precedence_over_generic_path_messages() {
        for message in ["Permission denied", "No such file or directory"] {
            let mut reason = Diagnostic::Unknown;
            reason.observe(message);
            assert!(matches!(reason, Diagnostic::Path(_)));
            reason.observe("Device creation failed: -13.");
            reason.observe(message);
            assert_eq!(reason, Diagnostic::Encoder);
            reason.observe("No space left on device");
            reason.observe("Device creation failed: -13.");
            assert_eq!(reason.hint(), STORAGE_HINT);
        }
    }
}
