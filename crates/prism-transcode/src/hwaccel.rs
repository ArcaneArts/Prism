use serde::{Deserialize, Serialize};
use tokio::process::Command;

use crate::{TranscodeMode, TranscodeRequest, VideoCodec};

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
pub(super) enum Encoder {
    NoVideoEncode,
    VideoToolbox,
    X264,
    X264Fallback,
    Vp9,
}

impl Encoder {
    pub fn select(req: &TranscodeRequest) -> Self {
        let TranscodeMode::FullVideo { video, .. } = req.plan.mode() else {
            return Self::NoVideoEncode;
        };
        match video {
            VideoCodec::Vp9 => Self::Vp9,
            VideoCodec::H264
                if cfg!(target_os = "macos")
                    && req.settings.hw_accel_preference == prism_core::EncoderPreference::Auto
                    && req.plan.limit_bps().is_none() =>
            {
                Self::VideoToolbox
            }
            VideoCodec::H264 => Self::X264,
        }
    }

    pub fn describe(self) -> Option<&'static str> {
        match self {
            Self::NoVideoEncode => None,
            Self::VideoToolbox => Some("VideoToolbox (h264_videotoolbox)"),
            Self::X264 => Some("software (libx264)"),
            Self::X264Fallback => {
                Some("software fallback (libx264) after VideoToolbox failed to start")
            }
            Self::Vp9 => Some("software (libvpx-vp9)"),
        }
    }

    pub fn configure(self, cmd: &mut Command) {
        match self {
            Self::NoVideoEncode => return,
            Self::VideoToolbox => cmd
                .args(["-c:v", HwAccelBackend::VideoToolbox.h264_encoder_name()])
                .args(["-allow_sw", "0", "-g", "250", "-bf", "0"]),
            Self::X264 | Self::X264Fallback => cmd
                .args(["-c:v", HwAccelBackend::Software.h264_encoder_name()])
                .args(["-preset", "veryfast", "-flags:v", "+cgop"]),
            Self::Vp9 => cmd
                .args([
                    "-c:v",
                    "libvpx-vp9",
                    "-deadline",
                    "realtime",
                    "-cpu-used",
                    "5",
                ])
                .args(["-row-mt", "1", "-lag-in-frames", "0"]),
        };
    }
}

/// Probes `ffmpeg -encoders` to detect available hardware H.264 encoders.
pub async fn detect_hwaccel_backends() -> Vec<HwAccelBackend> {
    let mut found = Vec::new();
    let out = Command::new("ffmpeg")
        .arg("-hide_banner")
        .arg("-encoders")
        .output()
        .await;

    if let Ok(output) = out {
        let stdout = String::from_utf8_lossy(&output.stdout);
        #[cfg(target_os = "macos")]
        if stdout.contains("h264_videotoolbox") {
            found.push(HwAccelBackend::VideoToolbox);
        }
        if stdout.contains("h264_nvenc") {
            found.push(HwAccelBackend::Nvenc);
        }
        if stdout.contains("h264_qsv") {
            found.push(HwAccelBackend::Qsv);
        }
        #[cfg(target_os = "linux")]
        if stdout.contains("h264_vaapi") && std::path::Path::new("/dev/dri/renderD128").exists() {
            found.push(HwAccelBackend::Vaapi);
        }
        if stdout.contains("h264_amf") {
            found.push(HwAccelBackend::Amf);
        }
    }

    found.push(HwAccelBackend::Software);
    found
}
