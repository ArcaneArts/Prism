use prism_core::DriverKind;
use prism_protocol::ClientCapabilitiesDto;

#[derive(Debug, Clone)]
pub struct MediaStreamProfile {
    pub driver_kind: DriverKind,
    pub is_encrypted_s3: bool,
    pub container: Option<String>,
    pub video_codec: Option<String>,
    pub audio_codec: Option<String>,
    pub bitrate_bps: Option<i64>,
    pub filename: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TranscodeMode {
    Remux,
    AudioOnly,
    FullVideo,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlaybackDecision {
    DirectS3 { reason: String },
    WorkerDirectStream { reason: String },
    WorkerHls { mode: TranscodeMode, reason: String },
}

fn normalize_container(container: Option<&str>, filename: &str) -> String {
    let ext = filename
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase());
    if let Some(c) = container {
        let lower = c.to_ascii_lowercase();
        if lower.contains("mp4") || lower.contains("mov") || lower.contains("m4a") {
            return "mp4".into();
        }
        // ffprobe reports "matroska,webm" for both MKV and WebM; disambiguate using extension!
        if lower.contains("matroska") {
            return if ext.as_deref() == Some("webm") {
                "webm".into()
            } else {
                "mkv".into()
            };
        }
        if lower.contains("webm") {
            return "webm".into();
        }
        return lower;
    }
    ext.unwrap_or_else(|| "mp4".into())
}

fn normalize_codec(codec: Option<&str>) -> Option<String> {
    let c = codec?.trim().to_ascii_lowercase();
    if c.is_empty() {
        return None;
    }
    let mapped = match c.as_str() {
        "avc" | "avc1" | "h.264" => "h264",
        "hvc1" | "hev1" | "h.265" | "h265" => "hevc",
        "mp4a" => "aac",
        other => other,
    };
    Some(mapped.to_string())
}

fn list_contains(list: &[String], value: &str) -> bool {
    list.iter().any(|item| {
        normalize_codec(Some(item)).as_deref() == Some(value) || item.eq_ignore_ascii_case(value)
    })
}

/// Core playback decision engine prioritizing Direct S3 Encrypted Streaming over Worker streaming/transcode.
pub fn decide_playback(
    profile: &MediaStreamProfile,
    caps: &ClientCapabilitiesDto,
) -> PlaybackDecision {
    let container = normalize_container(profile.container.as_deref(), &profile.filename);
    let video_codec = normalize_codec(profile.video_codec.as_deref());
    let audio_codec = normalize_codec(profile.audio_codec.as_deref());

    // Ebooks (EPUB & PDF) are never FFmpeg-transcoded: always direct S3 encrypted or worker byte-range stream!
    if matches!(container.as_str(), "epub" | "pdf") {
        if matches!(profile.driver_kind, DriverKind::S3)
            && (!profile.is_encrypted_s3 || caps.supports_s3_direct_decrypt)
        {
            return PlaybackDecision::DirectS3 {
                reason: if profile.is_encrypted_s3 {
                    format!("direct S3 encrypted {container} with client-side PrismCrypt v1 range decryption")
                } else {
                    format!("direct S3 {container} stream")
                },
            };
        }
        return PlaybackDecision::WorkerDirectStream {
            reason: format!("direct {container} byte-range stream from worker"),
        };
    }

    let container_ok = caps.containers.is_empty() || list_contains(&caps.containers, &container);
    let video_ok = match video_codec.as_deref() {
        Some(vc) => caps.video_codecs.is_empty() || list_contains(&caps.video_codecs, vc),
        None => true,
    };
    let audio_ok = match audio_codec.as_deref() {
        Some(ac) => caps.audio_codecs.is_empty() || list_contains(&caps.audio_codecs, ac),
        None => true,
    };
    let bitrate_ok = match (profile.bitrate_bps, caps.max_bitrate_bps) {
        (Some(file_bps), Some(max_bps)) if max_bps > 0 => file_bps <= max_bps,
        _ => true,
    };

    if container_ok && video_ok && audio_ok && bitrate_ok {
        if matches!(profile.driver_kind, DriverKind::S3) {
            if !profile.is_encrypted_s3 || caps.supports_s3_direct_decrypt {
                return PlaybackDecision::DirectS3 {
                    reason: if profile.is_encrypted_s3 {
                        "direct S3 presigned stream with client-side PrismCrypt v1 decryption"
                            .into()
                    } else {
                        "direct S3 presigned stream".into()
                    },
                };
            }
            return PlaybackDecision::WorkerDirectStream {
                reason: "client does not support direct S3 decryption; decrypting on worker".into(),
            };
        }
        return PlaybackDecision::WorkerDirectStream {
            reason: "direct play from local source via worker byte-range stream".into(),
        };
    }

    // Audio-only streams needing codec or bandwidth reduction (e.g., FLAC -> AAC/Opus on mobile)
    if video_codec.is_none() {
        return PlaybackDecision::WorkerHls {
            mode: TranscodeMode::AudioOnly,
            reason: format!(
                "transcoding audio stream ({:?}) to bandwidth-friendly AAC HLS",
                audio_codec
            ),
        };
    }

    if video_ok && audio_ok && bitrate_ok && !container_ok {
        return PlaybackDecision::WorkerHls {
            mode: TranscodeMode::Remux,
            reason: format!("remuxing incompatible container '{container}' to fMP4 HLS"),
        };
    }

    if video_ok && bitrate_ok && !audio_ok {
        return PlaybackDecision::WorkerHls {
            mode: TranscodeMode::AudioOnly,
            reason: format!(
                "copying video stream and transcoding audio codec '{:?}' to AAC",
                audio_codec
            ),
        };
    }

    if !bitrate_ok {
        return PlaybackDecision::WorkerHls {
            mode: TranscodeMode::FullVideo,
            reason: format!(
                "transcoding to fit the {} kbps bitrate cap (source {} kbps)",
                caps.max_bitrate_bps.unwrap_or_default() / 1000,
                profile.bitrate_bps.unwrap_or_default() / 1000
            ),
        };
    }

    PlaybackDecision::WorkerHls {
        mode: TranscodeMode::FullVideo,
        reason: format!(
            "transcoding video ({:?}) and audio ({:?}) to adaptive fMP4 HLS",
            video_codec, audio_codec
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn web_caps() -> ClientCapabilitiesDto {
        ClientCapabilitiesDto {
            video_codecs: vec!["h264".into(), "vp9".into()],
            audio_codecs: vec!["aac".into(), "opus".into(), "mp3".into()],
            containers: vec!["mp4".into(), "webm".into()],
            supports_s3_direct_decrypt: true,
            max_bitrate_bps: None,
        }
    }

    #[test]
    fn prioritizes_direct_s3_and_falls_back_cleanly() {
        let s3_mp4 = MediaStreamProfile {
            driver_kind: DriverKind::S3,
            is_encrypted_s3: true,
            container: Some("mov,mp4,m4a".into()),
            video_codec: Some("h264".into()),
            audio_codec: Some("aac".into()),
            bitrate_bps: Some(5_000_000),
            filename: "movie.mp4".into(),
        };
        assert!(matches!(
            decide_playback(&s3_mp4, &web_caps()),
            PlaybackDecision::DirectS3 { .. }
        ));

        let mkv = MediaStreamProfile {
            driver_kind: DriverKind::LocalFs,
            is_encrypted_s3: false,
            container: Some("matroska,webm".into()),
            video_codec: Some("h264".into()),
            audio_codec: Some("aac".into()),
            bitrate_bps: Some(5_000_000),
            filename: "episode.mkv".into(),
        };
        assert!(matches!(
            decide_playback(&mkv, &web_caps()),
            PlaybackDecision::WorkerHls {
                mode: TranscodeMode::Remux,
                ..
            }
        ));

        let hevc = MediaStreamProfile {
            video_codec: Some("hevc".into()),
            ..mkv
        };
        assert!(matches!(
            decide_playback(&hevc, &web_caps()),
            PlaybackDecision::WorkerHls {
                mode: TranscodeMode::FullVideo,
                ..
            }
        ));
    }
}
