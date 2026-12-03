use serde::{Deserialize, Serialize};
use tokio::process::Command;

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
