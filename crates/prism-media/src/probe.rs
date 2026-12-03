use std::path::Path;

use prism_core::{PrismError, Result};
use serde::{Deserialize, Serialize};
use tokio::process::Command;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SubtitleStreamInfo {
    pub index: i32,
    pub codec: String,
    pub language: Option<String>,
    pub title: Option<String>,
    pub is_forced: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MediaProbeResult {
    pub container: Option<String>,
    pub duration_ms: Option<i64>,
    pub bitrate_bps: Option<i64>,
    pub video_codec: Option<String>,
    pub width: Option<i32>,
    pub height: Option<i32>,
    pub hdr_format: Option<String>,
    pub audio_codec: Option<String>,
    pub channels: Option<i32>,
    pub sample_rate: Option<i32>,
    pub subtitles: Vec<SubtitleStreamInfo>,
    pub raw_json: serde_json::Value,
}

pub async fn probe_local_file(path: &Path) -> Result<MediaProbeResult> {
    let output = Command::new("ffprobe")
        .arg("-v")
        .arg("quiet")
        .arg("-print_format")
        .arg("json")
        .arg("-show_format")
        .arg("-show_streams")
        .arg(path)
        .output()
        .await
        .map_err(|e| PrismError::Media(format!("failed to invoke ffprobe: {e}")))?;

    if !output.status.success() {
        return Err(PrismError::Media(format!(
            "ffprobe failed with {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        )));
    }

    let raw: serde_json::Value = serde_json::from_slice(&output.stdout)
        .map_err(|e| PrismError::Media(format!("invalid ffprobe JSON: {e}")))?;

    let format = raw.get("format");
    let container = format
        .and_then(|f| f.get("format_name"))
        .and_then(|v| v.as_str())
        .map(|s| s.split(',').next().unwrap_or(s).to_string());
    let duration_ms = format
        .and_then(|f| f.get("duration"))
        .and_then(|v| v.as_str())
        .and_then(|s| s.parse::<f64>().ok())
        .map(|secs| (secs * 1000.0).round() as i64);
    let bitrate_bps = format
        .and_then(|f| f.get("bit_rate"))
        .and_then(|v| v.as_str())
        .and_then(|s| s.parse::<i64>().ok());

    let mut result = MediaProbeResult {
        container,
        duration_ms,
        bitrate_bps,
        raw_json: raw.clone(),
        ..Default::default()
    };

    if let Some(streams) = raw.get("streams").and_then(|s| s.as_array()) {
        for s in streams {
            let codec_type = s.get("codec_type").and_then(|v| v.as_str()).unwrap_or("");
            let codec_name = s
                .get("codec_name")
                .and_then(|v| v.as_str())
                .map(ToString::to_string);
            match codec_type {
                "video" if result.video_codec.is_none() => {
                    result.video_codec = codec_name;
                    result.width = s.get("width").and_then(|v| v.as_i64()).map(|n| n as i32);
                    result.height = s.get("height").and_then(|v| v.as_i64()).map(|n| n as i32);
                    let transfer = s.get("color_transfer").and_then(|v| v.as_str());
                    result.hdr_format = match transfer {
                        Some("smpte2084") => Some("HDR10".to_string()),
                        Some("arib-std-b67") => Some("HLG".to_string()),
                        _ => None,
                    };
                }
                "audio" if result.audio_codec.is_none() => {
                    result.audio_codec = codec_name;
                    result.channels = s.get("channels").and_then(|v| v.as_i64()).map(|n| n as i32);
                    result.sample_rate = s
                        .get("sample_rate")
                        .and_then(|v| v.as_str())
                        .and_then(|x| x.parse::<i32>().ok());
                }
                "subtitle" => {
                    if let (Some(idx), Some(codec)) = (
                        s.get("index").and_then(|v| v.as_i64()).map(|n| n as i32),
                        codec_name,
                    ) {
                        let tags = s.get("tags");
                        let language = tags
                            .and_then(|t| t.get("language"))
                            .and_then(|v| v.as_str())
                            .map(ToString::to_string);
                        let title = tags
                            .and_then(|t| t.get("title"))
                            .and_then(|v| v.as_str())
                            .map(ToString::to_string);
                        let is_forced = s
                            .get("disposition")
                            .and_then(|d| d.get("forced"))
                            .and_then(|v| v.as_i64())
                            .unwrap_or(0)
                            == 1;
                        result.subtitles.push(SubtitleStreamInfo {
                            index: idx,
                            codec,
                            language,
                            title,
                            is_forced,
                        });
                    }
                }
                _ => {}
            }
        }
    }

    Ok(result)
}
