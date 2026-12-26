use prism_core::{EncoderPreference, PrismError, Result};
use serde::{Deserialize, Serialize};
use tokio::process::Command;

use crate::{TranscodeMode, TranscodePlan, VideoCodec};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HwAccelBackend {
    VideoToolbox,
    Nvenc,
    Qsv,
    Vaapi,
    Amf,
    Software,
}

impl HwAccelBackend {
    fn preferred(preference: EncoderPreference) -> Self {
        match preference {
            EncoderPreference::Auto if cfg!(target_os = "macos") => Self::VideoToolbox,
            EncoderPreference::Auto | EncoderPreference::Software => Self::Software,
            EncoderPreference::PreferVideoToolbox => Self::VideoToolbox,
            EncoderPreference::PreferNvenc => Self::Nvenc,
            EncoderPreference::PreferQsv => Self::Qsv,
            EncoderPreference::PreferVaapi => Self::Vaapi,
            EncoderPreference::PreferAmf => Self::Amf,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::VideoToolbox => "VideoToolbox",
            Self::Nvenc => "NVENC",
            Self::Qsv => "Quick Sync",
            Self::Vaapi => "VAAPI",
            Self::Amf => "AMF",
            Self::Software => "software",
        }
    }

    pub fn h264_encoder_name(&self) -> &'static str {
        match self {
            Self::VideoToolbox => "h264_videotoolbox",
            Self::Nvenc => "h264_nvenc",
            Self::Qsv => "h264_qsv",
            Self::Vaapi => "h264_vaapi",
            Self::Amf => "h264_amf",
            Self::Software => "libx264",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum FallbackReason {
    Startup,
    Bitrate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Encoder {
    NoVideoEncode,
    H264(HwAccelBackend),
    X264Fallback(HwAccelBackend, FallbackReason),
    Vp9,
}

impl Encoder {
    pub fn select(plan: TranscodePlan, preference: EncoderPreference) -> Self {
        let TranscodeMode::FullVideo { video, .. } = plan.mode() else {
            return Self::NoVideoEncode;
        };
        if video == VideoCodec::Vp9 {
            return Self::Vp9;
        }
        let backend = HwAccelBackend::preferred(preference);
        // Only the adaptive VideoToolbox path has a tested lower rendition
        // to switch to if a later hardware fragment overshoots the cap.
        if plan.limit_bps().is_some()
            && !(plan.adaptive() && backend == HwAccelBackend::VideoToolbox)
        {
            return Self::H264(HwAccelBackend::Software);
        }
        Self::H264(backend)
    }

    pub fn fallback(self, reason: FallbackReason) -> Option<Self> {
        match self {
            Self::H264(backend) if backend != HwAccelBackend::Software => {
                Some(Self::X264Fallback(backend, reason))
            }
            _ => None,
        }
    }

    pub fn describe(self) -> Option<String> {
        match self {
            Self::NoVideoEncode => None,
            Self::H264(backend) => Some(format!(
                "{} ({})",
                backend.label(),
                backend.h264_encoder_name()
            )),
            Self::X264Fallback(backend, reason) => Some(format!(
                "software fallback (libx264) after {} {}",
                backend.label(),
                match reason {
                    FallbackReason::Startup => "failed to start",
                    FallbackReason::Bitrate => "exceeded the bitrate limit",
                }
            )),
            Self::Vp9 => Some("software (libvpx-vp9)".into()),
        }
    }

    pub fn configure_device(self, cmd: &mut Command) {
        if self.needs_upload() {
            cmd.args([
                "-init_hw_device",
                "vaapi=prism",
                "-filter_hw_device",
                "prism",
            ]);
        } else if self == Self::H264(HwAccelBackend::Qsv) {
            cmd.args(["-init_hw_device", "qsv=prism:hw_any"]);
        }
    }

    pub fn needs_upload(self) -> bool {
        self == Self::H264(HwAccelBackend::Vaapi)
    }

    pub fn configure(self, cmd: &mut Command) {
        let backend = match self {
            Self::NoVideoEncode => return,
            Self::Vp9 => {
                cmd.args([
                    "-c:v",
                    "libvpx-vp9",
                    "-deadline",
                    "realtime",
                    "-cpu-used",
                    "5",
                ])
                .args([
                    "-row-mt",
                    "1",
                    "-lag-in-frames",
                    "0",
                    "-pix_fmt",
                    "yuv420p",
                ]);
                return;
            }
            Self::H264(backend) => backend,
            Self::X264Fallback(..) => HwAccelBackend::Software,
        };
        cmd.args(["-c:v", backend.h264_encoder_name()]);
        if backend != HwAccelBackend::Software {
            cmd.args(["-g", "250", "-bf", "0"]);
        }
        let options: &[&str] = match backend {
            HwAccelBackend::Software => &[
                "-preset", "veryfast", "-flags:v", "+cgop", "-pix_fmt", "yuv420p",
            ],
            HwAccelBackend::VideoToolbox => &["-allow_sw", "0", "-pix_fmt", "yuv420p"],
            HwAccelBackend::Nvenc => &["-forced-idr", "1", "-pix_fmt", "nv12"],
            HwAccelBackend::Qsv | HwAccelBackend::Amf => &["-forced_idr", "1", "-pix_fmt", "nv12"],
            HwAccelBackend::Vaapi => &[],
        };
        cmd.args(options);
    }
}

/// Probes `ffmpeg -encoders` to detect available hardware H.264 encoders.
pub async fn detect_hwaccel_backends() -> Result<Vec<HwAccelBackend>> {
    let mut found = Vec::new();
    let output = crate::ffmpeg::executable()?
        .arg("-hide_banner")
        .arg("-encoders")
        .kill_on_drop(true)
        .output()
        .await
        .map_err(|_| PrismError::Transcode(crate::ffmpeg::INSTALL_HINT.into()))?;
    if !output.status.success() {
        return Err(PrismError::Transcode(
            "FFmpeg could not list its encoders".into(),
        ));
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    for backend in [
        HwAccelBackend::VideoToolbox,
        HwAccelBackend::Nvenc,
        HwAccelBackend::Qsv,
        HwAccelBackend::Vaapi,
        HwAccelBackend::Amf,
    ] {
        if stdout
            .split_whitespace()
            .any(|word| word == backend.h264_encoder_name())
        {
            found.push(backend);
        }
    }
    found.push(HwAccelBackend::Software);
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AudioCodec, BitrateLimit};

    #[test]
    fn capped_hardware_requires_adaptive_h264_and_videotoolbox() {
        let capped = Some(BitrateLimit::new(2_000_000).unwrap());
        for preference in [
            EncoderPreference::PreferVideoToolbox,
            EncoderPreference::PreferNvenc,
            EncoderPreference::PreferQsv,
            EncoderPreference::PreferVaapi,
            EncoderPreference::PreferAmf,
        ] {
            let select = |plan| Encoder::select(plan, preference);
            for plan in [
                TranscodePlan::remux(None),
                TranscodePlan::audio(None, AudioCodec::Opus),
                TranscodePlan::copy_video(None, None, AudioCodec::Aac).unwrap(),
            ] {
                assert_eq!(select(plan), Encoder::NoVideoEncode);
            }
            for adaptive in [true, false] {
                let video = |limit, codec| {
                    select(TranscodePlan::video(
                        limit,
                        codec,
                        AudioCodec::Aac,
                        adaptive,
                        None,
                    ))
                };
                assert_eq!(video(None, VideoCodec::Vp9), Encoder::Vp9);
                let limited = video(capped, VideoCodec::H264);
                if adaptive && preference == EncoderPreference::PreferVideoToolbox {
                    assert_eq!(limited, Encoder::H264(HwAccelBackend::VideoToolbox));
                    let retry = limited.fallback(FallbackReason::Bitrate).unwrap();
                    assert!(retry
                        .describe()
                        .unwrap()
                        .contains("exceeded the bitrate limit"));
                    assert_eq!(retry.fallback(FallbackReason::Bitrate), None);
                } else {
                    assert_eq!(limited, Encoder::H264(HwAccelBackend::Software));
                    assert_eq!(limited.fallback(FallbackReason::Startup), None);
                }
                let fallback = video(None, VideoCodec::H264)
                    .fallback(FallbackReason::Startup)
                    .unwrap();
                assert_eq!(fallback.fallback(FallbackReason::Startup), None);
                assert!(!fallback.needs_upload());
            }
        }
    }
}
