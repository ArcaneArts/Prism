use std::future::Future;
use std::path::Path;
use std::process::ExitStatus;
use std::time::Duration;

use prism_core::{PrismError, Result};
use tokio::fs;
use tokio::io::AsyncReadExt;
use tokio::process::{Child, ChildStderr, Command};
use tokio::sync::oneshot;
use tokio::time::{sleep, Instant};
use tracing::info;

use crate::fmp4::STORAGE_HINT;
use crate::hls::INDEX;
use crate::{
    AudioCodec, HwAccelBackend, TranscodeInput, TranscodeMode, TranscodePlan, TranscodeRequest,
    VideoCodec,
};

const START_TIMEOUT: Duration = Duration::from_secs(15);
const STALL_TIMEOUT: Duration = Duration::from_secs(120);
pub(super) const FIRST_PACKET: &str = "first-video.framecrc";
const REMOTE_FORMATS: &str = concat!(
    "mov,mp4,m4a,3gp,3g2,mj2,matroska,webm,avi,mpeg,mpegts,asf,flv,ogg,mp3,flac,wav,",
    "aac,ac3,eac3,dts,truehd,aiff,ape,wv,musepack,musepack8,dsf,caf,amr,h264,hevc,av1,obu,ivf"
);

pub(super) fn seeks_to_keyframe(req: &TranscodeRequest) -> bool {
    req.start_position_ms.is_some_and(|start| start > 0)
        && matches!(
            req.plan.mode(),
            TranscodeMode::Remux
                | TranscodeMode::AudioOnly {
                    copy_video: true,
                    ..
                }
        )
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

fn command(req: &TranscodeRequest) -> Result<Command> {
    let mut cmd = Command::new("ffmpeg");
    cmd.args([
        "-y",
        "-nostdin",
        "-hide_banner",
        "-loglevel",
        "error",
        "-xerror",
    ]);
    if let Some(start_ms) = req.start_position_ms.filter(|&ms| ms > 0) {
        cmd.arg("-ss")
            .arg(format!("{:.3}", start_ms as f64 / 1000.0));
        if seeks_to_keyframe(req) {
            cmd.arg("-noaccurate_seek");
        }
    }
    match &req.input {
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
    }
    let segment_secs = req.settings.hls_segment_duration_secs;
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
            audio,
            video_bps,
            peak_bps,
            low_video_bps,
            audio_bps,
        } => {
            match video {
                VideoCodec::H264 => {
                    cmd.args(["-c:v", HwAccelBackend::Software.h264_encoder_name()])
                        .args(["-preset", "veryfast", "-flags:v", "+cgop"]);
                }
                VideoCodec::Vp9 => {
                    cmd.args([
                        "-c:v",
                        "libvpx-vp9",
                        "-deadline",
                        "realtime",
                        "-cpu-used",
                        "5",
                    ])
                    .args(["-row-mt", "1", "-lag-in-frames", "0"]);
                }
            }
            cmd.args(["-pix_fmt", "yuv420p", "-force_key_frames:v"])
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
                video,
                0,
                video_bps,
                capped.then_some(peak_bps),
                edge,
            );
            if let Some(low) = low_video_bps {
                video_rate(&mut cmd, video, 1, low, Some(low + low / 10), 480);
            }
            encode_audio(&mut cmd, audio, audio_bps);
        }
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
    codec: VideoCodec,
    stream: u8,
    target: i64,
    peak: Option<i64>,
    edge: i32,
) {
    cmd.arg(format!("-b:v:{stream}")).arg(target.to_string());
    if let Some(mut peak) = peak {
        if codec == VideoCodec::Vp9 {
            cmd.arg(format!("-minrate:v:{stream}"))
                .arg(target.to_string());
            peak = target;
        }
        cmd.arg(format!("-maxrate:v:{stream}"))
            .arg(peak.to_string())
            .arg(format!("-bufsize:v:{stream}"))
            .arg((peak / 2).to_string());
    }
    if edge > 0 {
        cmd.arg(format!("-filter:v:{stream}")).arg(format!("scale='min(iw,{edge})':'min(ih,{edge})':force_original_aspect_ratio=decrease:force_divisible_by=2"));
    }
}

fn encode_audio(cmd: &mut Command, audio: AudioCodec, audio_bps: i64) {
    match audio {
        AudioCodec::Aac => cmd.args(["-c:a", "aac"]),
        AudioCodec::Opus => cmd.args(["-c:a", "libopus", "-ar", "48000", "-vbr", "off"]),
    };
    cmd.arg("-b:a")
        .arg(audio_bps.to_string())
        .args(["-ac", if audio_bps < 48_000 { "1" } else { "2" }]);
}

async fn diagnostics(mut stderr: ChildStderr) -> &'static str {
    let mut buffer = [0; 8192];
    let mut reason = "check the input format and encoder settings";
    while let Ok(count) = stderr.read(&mut buffer).await {
        if count == 0 {
            break;
        }
        let text = String::from_utf8_lossy(&buffer[..count]);
        for (message, hint) in [
            (
                "Cannot start FFmpeg",
                "check that FFmpeg is installed and executable",
            ),
            ("No space left on device", STORAGE_HINT),
            ("File too large", STORAGE_HINT),
            ("Disk quota exceeded", STORAGE_HINT),
            (
                "Permission denied",
                "check input and scratch directory permissions",
            ),
            (
                "No such file or directory",
                "input or scratch directory unavailable",
            ),
            ("corrupt input packet", "incomplete or damaged media input"),
            ("partial file", "incomplete or damaged media input"),
            ("Invalid data found", "incomplete or damaged media input"),
            ("Unknown encoder", "requested encoder unavailable"),
        ] {
            if text.contains(message) {
                reason = hint;
                break;
            }
        }
    }
    reason
}

type Ready = Option<oneshot::Sender<Result<()>>>;

fn publish(ready: &mut Ready) -> Result<()> {
    if let Some(sender) = ready.take() {
        sender
            .send(Ok(()))
            .map_err(|_| PrismError::Transcode("playback request cancelled".into()))?;
    }
    Ok(())
}

async fn monitor(
    child: &mut Child,
    output: &Path,
    plan: TranscodePlan,
    ready: &mut Ready,
) -> Result<ExitStatus> {
    let started = Instant::now();
    let mut progress = vec![(0, started); plan.playlists().len()];
    loop {
        let interval = if ready.is_some() {
            Duration::from_millis(60)
        } else {
            Duration::from_secs(2)
        };
        tokio::select! {
            biased;
            result = child.wait() => return result.map_err(|error| PrismError::Transcode(format!("wait for FFmpeg failed: {error}"))),
            _ = sleep(interval) => {}
        }
        if ready.is_some() {
            if plan.playable_bytes(output, false).await?.is_some() {
                publish(ready)?;
            } else if started.elapsed() >= START_TIMEOUT {
                return Err(PrismError::Transcode(
                    "timed out waiting for the first HLS segment".into(),
                ));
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
                return Err(PrismError::Transcode(
                    "FFmpeg stopped producing HLS segments".into(),
                ));
            }
        }
    }
}

async fn input_failure(input: TranscodeInput) -> PrismError {
    match input {
        TranscodeInput::Local(_) => std::future::pending().await,
        TranscodeInput::Loopback { serve, .. } => serve
            .await
            .err()
            .unwrap_or_else(|| PrismError::Transcode("remote input closed unexpectedly".into())),
    }
}

pub(super) async fn run(
    req: TranscodeRequest,
    output: &Path,
    ready: &mut Ready,
    stop: impl Future<Output = ()>,
    finished: impl FnOnce(u64),
) -> Result<()> {
    info!(session_id = %req.session_id, plan = ?req.plan, "starting FFmpeg fMP4 HLS session");
    let mut child = crate::supervisor::spawn(command(&req)?, output)
        .await
        .map_err(|error| PrismError::Transcode(format!("failed to start HLS process: {error}")))?;
    let worker_connection = child.stdin.take();
    let drain = tokio::spawn(diagnostics(
        child.stderr.take().expect("piped FFmpeg stderr"),
    ));
    tokio::pin!(stop);
    let result = tokio::select! {
        biased;
        _ = &mut stop => None,
        error = input_failure(req.input) => Some(Err(error)),
        result = monitor(&mut child, output, req.plan, ready) => Some(result),
    };
    let supervised = worker_connection.is_some();
    drop(worker_connection);
    if !matches!(result, Some(Ok(_))) {
        if !supervised {
            let _ = child.start_kill();
        }
        let _ = child.wait().await;
    }
    let hint = drain.await.unwrap_or("unable to read FFmpeg diagnostics");
    let Some(status) = result.transpose()? else {
        return Ok(());
    };
    if !status.success() {
        return Err(PrismError::Transcode(format!(
            "FFmpeg exited with {status}: {hint}"
        )));
    }
    let Some(bytes) = req.plan.playable_bytes(output, true).await? else {
        return Err(PrismError::Transcode(format!(
            "FFmpeg produced no complete playable HLS stream; {STORAGE_HINT}"
        )));
    };
    finished(bytes);
    publish(ready)?;
    stop.await;
    Ok(())
}
