use prism_core::{DetectedKind, DriverKind, Result};
use prism_protocol::ClientCapabilitiesDto;

use crate::{BitrateLimit, TranscodePlan};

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

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlaybackDecision {
    DirectS3 { reason: String },
    WorkerDirectStream { reason: String },
    WorkerHls { plan: TranscodePlan, reason: String },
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

pub fn is_reader_file(container: Option<&str>, filename: &str) -> bool {
    container
        .or_else(|| filename.rsplit_once('.').map(|(_, extension)| extension))
        .is_some_and(|format| DetectedKind::from_extension(format) == DetectedKind::Ebook)
}

/// Core playback decision engine prioritizing Direct S3 Encrypted Streaming over Worker streaming/transcode.
pub fn decide_playback(
    profile: &MediaStreamProfile,
    caps: &ClientCapabilitiesDto,
) -> Result<PlaybackDecision> {
    let limit = caps.max_bitrate_bps.map(BitrateLimit::new).transpose()?;
    Ok(choose_delivery(profile, caps, limit))
}

fn choose_delivery(
    profile: &MediaStreamProfile,
    caps: &ClientCapabilitiesDto,
    limit: Option<BitrateLimit>,
) -> PlaybackDecision {
    let container = normalize_container(profile.container.as_deref(), &profile.filename);
    let video_codec = normalize_codec(profile.video_codec.as_deref());
    let audio_codec = normalize_codec(profile.audio_codec.as_deref());

    if is_reader_file(profile.container.as_deref(), &profile.filename) {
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
    let bitrate_ok = limit.is_none_or(|cap| cap.allows(profile.bitrate_bps));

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
    if video_codec.is_none()
        && (audio_codec.is_some()
            || matches!(
                container.as_str(),
                "mp3" | "flac" | "wav" | "ogg" | "aac" | "opus"
            ))
    {
        return PlaybackDecision::WorkerHls {
            plan: TranscodePlan::audio(limit),
            reason: if !bitrate_ok {
                bitrate_reason(profile, caps)
            } else {
                "transcoding audio to AAC HLS".into()
            },
        };
    }

    if video_ok && audio_ok && bitrate_ok && !container_ok {
        return PlaybackDecision::WorkerHls {
            plan: TranscodePlan::remux(limit),
            reason: format!("remuxing incompatible container '{container}' to fMP4 HLS"),
        };
    }

    if video_ok && bitrate_ok && !audio_ok {
        if let Some(plan) = TranscodePlan::copy_video(limit, profile.bitrate_bps) {
            return PlaybackDecision::WorkerHls {
                plan,
                reason: format!(
                    "copying video stream and transcoding audio codec '{:?}' to AAC",
                    audio_codec
                ),
            };
        }
    }

    if !bitrate_ok || (video_ok && !audio_ok) {
        return PlaybackDecision::WorkerHls {
            plan: TranscodePlan::video(limit),
            reason: bitrate_reason(profile, caps),
        };
    }

    PlaybackDecision::WorkerHls {
        plan: TranscodePlan::video(limit),
        reason: format!(
            "transcoding video ({:?}) and audio ({:?}) to fMP4 HLS",
            video_codec, audio_codec
        ),
    }
}

fn bitrate_reason(profile: &MediaStreamProfile, caps: &ClientCapabilitiesDto) -> String {
    let source = profile
        .bitrate_bps
        .filter(|rate| *rate > 0)
        .map_or_else(|| "unknown".into(), |rate| format!("{} kbps", rate / 1000));
    format!(
        "transcoding to fit the {} kbps bitrate cap (source {source})",
        caps.max_bitrate_bps.unwrap_or_default() / 1000
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::TranscodeMode;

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
            decide_playback(&s3_mp4, &web_caps()).unwrap(),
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
            decide_playback(&mkv, &web_caps()).unwrap(),
            PlaybackDecision::WorkerHls { plan, .. } if plan == TranscodePlan::remux(None)
        ));

        let hevc = MediaStreamProfile {
            video_codec: Some("hevc".into()),
            ..mkv
        };
        assert!(matches!(
            decide_playback(&hevc, &web_caps()).unwrap(),
            PlaybackDecision::WorkerHls { plan, .. } if plan == TranscodePlan::video(None)
        ));
    }

    #[test]
    fn constrained_stream_copy_needs_room_for_the_new_audio() {
        let mut caps = web_caps();
        caps.max_bitrate_bps = Some(300_000);
        let mut source = MediaStreamProfile {
            driver_kind: DriverKind::S3,
            is_encrypted_s3: true,
            container: Some("mp4".into()),
            video_codec: Some("h264".into()),
            audio_codec: Some("dts".into()),
            bitrate_bps: Some(200_000),
            filename: "clip.mp4".into(),
        };
        assert!(matches!(decide_playback(&source, &caps).unwrap(),
            PlaybackDecision::WorkerHls { plan, .. } if matches!(plan.mode(), TranscodeMode::AudioOnly { copy_video: true, audio_bps: 85_000 })));
        for rate in [Some(295_000), Some(310_000), None, Some(0)] {
            source.bitrate_bps = rate;
            assert!(matches!(decide_playback(&source, &caps).unwrap(),
                PlaybackDecision::WorkerHls { plan, .. } if matches!(plan.mode(), TranscodeMode::FullVideo { .. })));
        }
        source.audio_codec = Some("aac".into());
        assert!(matches!(
            decide_playback(&source, &caps).unwrap(),
            PlaybackDecision::WorkerHls { .. }
        ));
        source.container = Some("cbz".into());
        assert!(matches!(
            decide_playback(&source, &caps).unwrap(),
            PlaybackDecision::DirectS3 { .. }
        ));
    }
}
