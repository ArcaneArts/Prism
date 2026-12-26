use std::path::Path;

use prism_core::{HdrFormat, HdrSource, PrismError, Result, VideoColorSpace};
use prism_protocol::AudioStreamDto;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::process::Command;

fn audio_index(stream: &Value) -> Option<i32> {
    if stream["codec_type"] != "audio" {
        return None;
    }
    i32::try_from(stream["index"].as_u64()?).ok()
}

fn default_audio(streams: &[Value]) -> Option<i32> {
    streams
        .iter()
        .filter(|stream| stream["disposition"]["default"] == 1)
        .find_map(audio_index)
        .or_else(|| streams.iter().find_map(audio_index))
}

pub fn format_duration_ms(probe: &Value) -> Option<i64> {
    let seconds = probe["format"]["duration"].as_str()?.parse::<f64>().ok()?;
    Some((seconds * 1000.0).round() as i64)
}

pub fn hdr_source(probe: &Value) -> Option<HdrSource> {
    let video = probe["streams"].as_array()?.iter().find(|stream| {
        stream["codec_type"] == "video" && stream["disposition"]["attached_pic"] != 1
    })?;
    let format = match video["color_transfer"].as_str()? {
        "smpte2084" => HdrFormat::Hdr10,
        "arib-std-b67" => HdrFormat::Hlg,
        _ => return None,
    };
    let color_space = |tag: &str| match video[tag].as_str() {
        Some("bt709") => VideoColorSpace::Bt709,
        _ => VideoColorSpace::Bt2020,
    };
    Some(HdrSource {
        format,
        primaries: color_space("color_primaries"),
        matrix: color_space("color_space"),
    })
}

fn audio_channels(stream: &Value) -> Option<i32> {
    if let Some(count) = stream["channels"]
        .as_u64()
        .and_then(|count| i32::try_from(count).ok())
        .filter(|count| *count > 0)
    {
        return Some(count);
    }
    match stream["channel_layout"].as_str()? {
        "mono" => Some(1),
        "stereo" | "binaural" | "downmix" => Some(2),
        "2.1" | "3.0" | "3.0(back)" => Some(3),
        "4.0" | "quad" | "quad(side)" | "3.1" => Some(4),
        "5.0" | "5.0(side)" | "4.1" => Some(5),
        "5.1" | "5.1(side)" | "6.0" | "6.0(front)" | "3.1.2" | "hexagonal" => Some(6),
        "6.1" | "6.1(back)" | "6.1(front)" | "7.0" | "7.0(front)" => Some(7),
        "7.1" | "7.1(wide)" | "7.1(wide-side)" | "5.1.2" | "5.1.2(back)" | "octagonal" | "cube" => {
            Some(8)
        }
        "5.1.4" | "7.1.2" => Some(10),
        "7.1.4" | "7.2.3" => Some(12),
        "9.1.4" => Some(14),
        "9.1.6" | "hexadecagonal" => Some(16),
        "22.2" => Some(24),
        _ => None,
    }
}

fn tag(stream: &Value, key: &str) -> Option<String> {
    let value = stream["tags"][key].as_str()?.trim();
    (!value.is_empty()).then(|| value.chars().take(160).collect())
}

pub fn subtitle_streams(probe: &Value) -> Vec<SubtitleStreamInfo> {
    probe["streams"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|stream| stream["codec_type"] == "subtitle")
        .filter_map(|stream| {
            let flag = |name: &str| stream["disposition"][name] == 1;
            Some(SubtitleStreamInfo {
                index: i32::try_from(stream["index"].as_u64()?).ok()?,
                codec: stream["codec_name"].as_str()?.to_owned(),
                language: tag(stream, "language"),
                title: tag(stream, "title"),
                is_forced: flag("forced"),
                is_sdh: flag("hearing_impaired"),
                is_default: flag("default"),
            })
        })
        .collect()
}

pub fn audio_streams(probe: &Value) -> Vec<AudioStreamDto> {
    let Some(streams) = probe["streams"].as_array() else {
        return Vec::new();
    };
    let default = default_audio(streams);
    streams
        .iter()
        .filter_map(|stream| {
            let index = audio_index(stream)?;
            Some(AudioStreamDto {
                index,
                codec: stream["codec_name"].as_str().map(str::to_owned),
                channels: audio_channels(stream),
                language: tag(stream, "language"),
                title: tag(stream, "title"),
                is_default: Some(index) == default,
            })
        })
        .collect()
}

const RELEASE_YEAR_TAGS: &[&str] = &[
    "year",
    "release_year",
    "releaseyear",
    "release_date",
    "releasedate",
    "original_release_year",
    "originalreleaseyear",
    "original_release_date",
    "originalreleasedate",
];

fn parse_year(value: &Value) -> Option<i32> {
    let text = if let Some(text) = value.as_str() {
        text.trim().to_string()
    } else if let Some(year) = value.as_i64() {
        year.to_string()
    } else {
        return None;
    };
    text.split(|character: char| !character.is_ascii_digit())
        .find_map(|part| {
            (part.len() == 4)
                .then(|| part.parse::<i32>().ok())
                .flatten()
                .filter(|year| (1800..=2100).contains(year))
        })
}

fn year_from_tags(tags: &Value) -> Option<i32> {
    tags.as_object()?.iter().find_map(|(key, value)| {
        let normalized = key.to_ascii_lowercase().replace('-', "_");
        RELEASE_YEAR_TAGS
            .contains(&normalized.as_str())
            .then(|| parse_year(value))
            .flatten()
    })
}

pub fn embedded_release_year(probe: &Value) -> Option<i32> {
    if let Some(year) = probe
        .get("format")
        .and_then(|format| format.get("tags"))
        .and_then(year_from_tags)
    {
        return Some(year);
    }

    probe.get("streams")?.as_array()?.iter().find_map(|stream| {
        (stream.get("codec_type").and_then(Value::as_str) == Some("video")
            && stream
                .get("disposition")
                .and_then(|disposition| disposition.get("attached_pic"))
                .and_then(Value::as_i64)
                != Some(1))
        .then(|| stream.get("tags").and_then(year_from_tags))
        .flatten()
    })
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SubtitleStreamInfo {
    pub index: i32,
    pub codec: String,
    pub language: Option<String>,
    pub title: Option<String>,
    pub is_forced: bool,
    pub is_sdh: bool,
    pub is_default: bool,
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
    let output = Command::from(prism_core::media_tools::ffprobe()?)
        .arg("-v")
        .arg("quiet")
        .arg("-print_format")
        .arg("json")
        .arg("-show_format")
        .arg("-show_streams")
        .arg(path)
        .kill_on_drop(true)
        .output()
        .await
        .map_err(|e| {
            // Identification can still file the title by name. Surface one actionable
            // warning per process without logging a path for every movie in the scan.
            static WARN: std::sync::Once = std::sync::Once::new();
            WARN.call_once(|| tracing::warn!(
                reason = ?e.kind(),
                "Cannot start ffprobe. Check PRISM_MEDIA_TOOLS_DIR, prism-tools or PATH and rescan"
            ));
            PrismError::Media(format!("failed to invoke ffprobe: {e}"))
        })?;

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
    let duration_ms = format_duration_ms(&raw);
    let bitrate_bps = format
        .and_then(|f| f.get("bit_rate"))
        .and_then(|v| v.as_str())
        .and_then(|s| s.parse::<i64>().ok());

    let mut result = MediaProbeResult {
        container,
        duration_ms,
        bitrate_bps,
        hdr_format: hdr_source(&raw).map(|source| source.format.as_str().to_owned()),
        subtitles: subtitle_streams(&raw),
        raw_json: raw.clone(),
        ..Default::default()
    };

    if let Some(streams) = raw.get("streams").and_then(|s| s.as_array()) {
        let selected_audio = default_audio(streams);
        for s in streams {
            let codec_type = s.get("codec_type").and_then(|v| v.as_str()).unwrap_or("");
            let codec_name = s
                .get("codec_name")
                .and_then(|v| v.as_str())
                .map(ToString::to_string);
            match codec_type {
                "video"
                    if result.video_codec.is_none() && s["disposition"]["attached_pic"] != 1 =>
                {
                    result.video_codec = codec_name;
                    result.width = s.get("width").and_then(|v| v.as_i64()).map(|n| n as i32);
                    result.height = s.get("height").and_then(|v| v.as_i64()).map(|n| n as i32);
                }
                "audio" if audio_index(s) == selected_audio => {
                    result.audio_codec = codec_name;
                    result.channels = audio_channels(s);
                    result.sample_rate = s
                        .get("sample_rate")
                        .and_then(|v| v.as_str())
                        .and_then(|x| x.parse::<i32>().ok());
                }
                _ => {}
            }
        }
    }

    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::{
        audio_streams, embedded_release_year, hdr_source, subtitle_streams, HdrFormat, HdrSource,
        VideoColorSpace,
    };
    use serde_json::json;

    #[test]
    fn hdr_follows_the_first_picture_stream_not_the_cover_or_bit_depth() {
        let mut probe = json!({"streams": [
            {"codec_type":"video", "disposition":{"attached_pic":1}, "color_transfer":"smpte2084"},
            {"codec_type":"video", "pix_fmt":"yuv420p10le", "color_primaries":"bt709"},
            {"codec_type":"video", "color_transfer":"arib-std-b67"}
        ]});
        assert_eq!(hdr_source(&probe), None);
        probe["streams"][1]["color_transfer"] = json!("bt709");
        assert_eq!(hdr_source(&probe), None);
        probe["streams"][1]["color_transfer"] = json!("arib-std-b67");
        assert_eq!(
            hdr_source(&probe),
            Some(HdrSource {
                format: HdrFormat::Hlg,
                primaries: VideoColorSpace::Bt709,
                matrix: VideoColorSpace::Bt2020,
            })
        );
    }

    #[test]
    fn audio_indices_are_absolute_and_only_one_stream_is_the_default() {
        let mut probe = json!({"streams": [
            {"codec_type":"video", "index":0, "disposition":{"default":1}},
            {"codec_type":"audio", "index":-1},
            {"codec_type":"audio", "index":1},
            {"codec_type":"subtitle", "index":2},
            {"codec_type":"audio", "index":3},
            {"codec_type":"audio", "index":4, "tags":{"title":"   "}}
        ]});
        let tracks = audio_streams(&probe);
        assert_eq!(
            tracks.iter().map(|track| track.index).collect::<Vec<_>>(),
            [1, 3, 4]
        );
        assert!(tracks[0].is_default);
        assert!(tracks[2].title.is_none());
        probe["streams"][4]["disposition"] = json!({"default":1});
        probe["streams"][5]["disposition"] = json!({"default":1});
        let tracks = audio_streams(&probe);
        assert_eq!(
            tracks
                .iter()
                .map(|track| track.is_default)
                .collect::<Vec<_>>(),
            [false, true, false]
        );
        assert!(audio_streams(&json!({})).is_empty());
    }

    #[test]
    fn subtitle_streams_keep_their_file_index_tags_and_flags() {
        let tracks = subtitle_streams(&json!({"streams": [
            {"codec_type":"audio", "index":1},
            {"codec_type":"subtitle", "index":2, "codec_name":"subrip",
             "tags":{"language":"eng", "title":" Full "},
             "disposition":{"default":1, "forced":0, "hearing_impaired":1}},
            {"codec_type":"subtitle", "index":3},
            {"codec_type":"subtitle", "index":5, "codec_name":"mov_text", "tags":{"title":" "},
             "disposition":{"forced":1}}
        ]}));
        assert_eq!(tracks.len(), 2);
        assert_eq!((tracks[0].index, tracks[1].index), (2, 5));
        assert_eq!(tracks[0].title.as_deref(), Some("Full"));
        assert!(tracks[0].is_default && tracks[0].is_sdh && !tracks[0].is_forced);
        assert!(tracks[1].is_forced && !tracks[1].is_default && !tracks[1].is_sdh);
        assert_eq!((&tracks[1].language, &tracks[1].title), (&None, &None));
        assert!(subtitle_streams(&json!({})).is_empty());
    }

    #[test]
    fn channel_counts_prefer_positive_values_then_known_layouts_on_the_same_track() {
        let tracks = audio_streams(&json!({"streams": [
            {"codec_type":"audio", "index":1, "channels":2, "channel_layout":"5.1"},
            {"codec_type":"audio", "index":2, "channels":0, "channel_layout":"5.1(side)"},
            {"codec_type":"audio", "index":3, "channel_layout":"7.1.4"},
            {"codec_type":"audio", "index":4, "channels":-1, "channel_layout":"mono"},
            {"codec_type":"audio", "index":5, "channels":0},
            {"codec_type":"audio", "index":6, "channel_layout":"unknown", "tags":{"title":"5.1"}},
            {"codec_type":"audio", "index":7, "channel_layout":"5.1(?)"}
        ]}));
        assert_eq!(
            tracks
                .iter()
                .map(|track| track.channels)
                .collect::<Vec<_>>(),
            [Some(2), Some(6), Some(12), Some(1), None, None, None]
        );
    }

    #[test]
    fn embedded_release_year_uses_explicit_release_tags_only() {
        assert_eq!(
            embedded_release_year(&json!({
                "format": {"tags": {"RELEASE_DATE": "2009-10-23"}}
            })),
            Some(2009)
        );
        assert_eq!(
            embedded_release_year(&json!({
                "format": {"tags": {"creation_time": "2009-10-23T00:00:00Z"}},
                "streams": [{
                    "codec_type": "video",
                    "tags": {"YEAR": "2004"}
                }]
            })),
            Some(2004)
        );
        assert_eq!(
            embedded_release_year(&json!({
                "format": {"tags": {"creation_time": "2009-10-23T00:00:00Z"}}
            })),
            None
        );
    }
}
