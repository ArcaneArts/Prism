use prism_core::{DetectedKind, DriverKind, HdrSource, PrismError, Result};
use prism_protocol::{AudioStreamDto, ClientCapabilitiesDto};

use crate::{AudioCodec, BitrateLimit, TranscodePlan, VideoCodec};

#[derive(Debug, Clone)]
pub enum PlaybackAudio {
    Unindexed(Option<String>, Option<i32>),
    Track(AudioStreamDto),
}

impl PlaybackAudio {
    pub fn select(
        tracks: Vec<AudioStreamDto>,
        requested: Option<i32>,
        fallback_codec: Option<String>,
        fallback_channels: Option<i32>,
    ) -> Result<Self> {
        match requested {
            Some(index) => tracks
                .into_iter()
                .find(|track| track.index == index)
                .map(Self::Track)
                .ok_or_else(|| PrismError::BadRequest("Audio track not found on this file".into())),
            None => Ok(tracks.into_iter().find(|track| track.is_default).map_or(
                Self::Unindexed(fallback_codec, fallback_channels),
                Self::Track,
            )),
        }
    }
}

#[derive(Debug, Clone)]
pub struct MediaStreamProfile {
    pub driver_kind: DriverKind,
    pub is_encrypted_s3: bool,
    pub container: Option<String>,
    pub video_codec: Option<String>,
    pub hdr: Option<HdrSource>,
    pub video_long_edge: Option<i32>,
    pub audio: PlaybackAudio,
    pub bitrate_bps: Option<i64>,
    pub filename: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlaybackDecision {
    DirectS3 { reason: String },
    WorkerDirectStream { reason: String },
    WorkerHls { plan: TranscodePlan, reason: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoRetry {
    CappedCopy,
    Decode,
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
    decide_playback_with_retry(profile, caps, None)
}

pub fn decide_playback_with_retry(
    profile: &MediaStreamProfile,
    caps: &ClientCapabilitiesDto,
    retry: Option<VideoRetry>,
) -> Result<PlaybackDecision> {
    let limit = caps.max_bitrate_bps.map(BitrateLimit::new).transpose()?;
    if caps.max_audio_channels == Some(0) {
        return Err(PrismError::BadRequest(
            "Maximum audio channels must be positive or null".into(),
        ));
    }
    let channels = match &profile.audio {
        PlaybackAudio::Track(track) => track.channels,
        PlaybackAudio::Unindexed(_, count) => *count,
    };
    let channels_ok = channels
        .zip(caps.max_audio_channels)
        .is_none_or(|(count, maximum)| count <= i32::from(maximum));
    let mut delivery = choose_delivery(profile, caps, limit, channels_ok, retry);
    if let PlaybackDecision::WorkerHls { plan, reason } = &mut delivery {
        if let PlaybackAudio::Track(track) = &profile.audio {
            plan.audio_stream_index = Some(track.index);
        }
        plan.mono_audio = caps.max_audio_channels == Some(1) || channels == Some(1);
        if let Some((source, output)) = channels
            .zip(plan.encoded_audio_channels())
            .filter(|(source, output)| *source > i32::from(*output))
        {
            let mix = if output == 1 { "mono" } else { "stereo" };
            reason.push_str(&format!("; mixing {source} channels to {mix}"));
        }
    }
    Ok(delivery)
}

fn choose_delivery(
    profile: &MediaStreamProfile,
    caps: &ClientCapabilitiesDto,
    limit: Option<BitrateLimit>,
    channels_ok: bool,
    retry: Option<VideoRetry>,
) -> PlaybackDecision {
    let container = normalize_container(profile.container.as_deref(), &profile.filename);
    let video_codec = normalize_codec(profile.video_codec.as_deref());
    let (codec, alternate) = match &profile.audio {
        PlaybackAudio::Unindexed(codec, _) => (codec, false),
        PlaybackAudio::Track(track) => (&track.codec, !track.is_default),
    };
    let audio_codec = normalize_codec(codec.as_deref());

    if is_reader_file(profile.container.as_deref(), &profile.filename) {
        if matches!(profile.driver_kind, DriverKind::S3)
            && (!profile.is_encrypted_s3 || caps.supports_s3_direct_decrypt)
        {
            return PlaybackDecision::DirectS3 {
                reason: if profile.is_encrypted_s3 {
                    format!(
                        "direct S3 encrypted {container} with client-side PrismCrypt v1 range decryption"
                    )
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
    let needs_sdr = caps.requires_sdr && profile.hdr.is_some();
    let video_ok = !needs_sdr
        && match video_codec.as_deref() {
            Some(_) if retry == Some(VideoRetry::Decode) => false,
            Some(vc) => caps.video_codecs.is_empty() || list_contains(&caps.video_codecs, vc),
            None => true,
        };
    let audio_ok = channels_ok
        && match audio_codec.as_deref() {
            Some(ac) => caps.audio_codecs.is_empty() || list_contains(&caps.audio_codecs, ac),
            None => true,
        };
    let retry_limit = caps
        .max_bitrate_bps
        .filter(|_| retry == Some(VideoRetry::CappedCopy) && video_codec.is_some());
    let bitrate_ok =
        retry_limit.is_none() && limit.is_none_or(|cap| cap.allows(profile.bitrate_bps));

    let select_on_worker = alternate && !caps.supports_audio_track_selection;
    if !select_on_worker && container_ok && video_ok && audio_ok && bitrate_ok {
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

    let (audio, audio_label) =
        if !list_contains(&caps.audio_codecs, "aac") && list_contains(&caps.audio_codecs, "opus") {
            (AudioCodec::Opus, "Opus")
        } else {
            (AudioCodec::Aac, "AAC")
        };
    if video_codec.is_none()
        && profile.hdr.is_none()
        && (audio_codec.is_some()
            || matches!(
                container.as_str(),
                "mp3" | "flac" | "wav" | "ogg" | "aac" | "opus"
            ))
    {
        return PlaybackDecision::WorkerHls {
            plan: TranscodePlan::audio(limit, audio),
            reason: if !bitrate_ok {
                format!("{} ({audio_label})", bitrate_reason(profile, caps))
            } else {
                format!("transcoding audio to {audio_label} HLS")
            },
        };
    }

    let copy_video = video_ok && video_codec.as_deref() != Some("vp8");
    let copy_audio = audio_ok && audio_codec.as_deref() != Some("truehd");
    if copy_video && copy_audio && bitrate_ok {
        return PlaybackDecision::WorkerHls {
            plan: TranscodePlan::remux(limit),
            reason: if select_on_worker {
                "remuxing the selected audio track and video to fMP4 HLS".into()
            } else {
                format!("remuxing incompatible container '{container}' to fMP4 HLS")
            },
        };
    }

    if copy_video && bitrate_ok && !copy_audio {
        if let Some(plan) = TranscodePlan::copy_video(limit, profile.bitrate_bps, audio) {
            return PlaybackDecision::WorkerHls {
                plan,
                reason: if !channels_ok {
                    format!("copying video stream and encoding {audio_label} audio")
                } else {
                    format!(
                        "copying video stream and transcoding audio codec '{}' to {audio_label}",
                        audio_codec.as_deref().unwrap_or("unknown")
                    )
                },
            };
        }
    }

    let (video, video_label) =
        if !list_contains(&caps.video_codecs, "h264") && list_contains(&caps.video_codecs, "vp9") {
            (VideoCodec::Vp9, "VP9")
        } else {
            (VideoCodec::H264, "H.264")
        };
    let mut reason = if retry == Some(VideoRetry::Decode) {
        "encoding video after a direct playback decode error".into()
    } else if let Some(bps) = retry_limit {
        format!(
            "encoding video to fit the {} kbps cap after a copy failed",
            bps / 1000
        )
    } else if !bitrate_ok || (copy_video && !copy_audio) {
        bitrate_reason(profile, caps)
    } else {
        format!(
            "transcoding {} video to fMP4 HLS",
            video_codec.as_deref().unwrap_or("incompatible")
        )
    };
    let adaptive = profile.video_long_edge.is_some_and(|edge| edge >= 854)
        && video_codec.is_some()
        && audio_codec.is_some()
        && caps.max_bitrate_bps.is_none_or(|bps| bps >= 1_000_000);
    let quality = if adaptive { "adaptive " } else { "" };
    if let Some(hdr) = profile.hdr {
        reason.push_str(&format!("; tone mapping {} to SDR", hdr.format.as_str()));
        if needs_sdr {
            reason.push_str(" at the device's request");
        }
    }
    PlaybackDecision::WorkerHls {
        plan: TranscodePlan::video(limit, video, audio, adaptive, profile.hdr),
        reason: format!("{reason} ({quality}{video_label}, {audio_label})"),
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
            requires_sdr: false,
            supports_audio_track_selection: false,
            video_codecs: vec!["h264".into(), "vp9".into()],
            audio_codecs: vec!["aac".into(), "opus".into(), "mp3".into()],
            containers: vec!["mp4".into(), "webm".into()],
            supports_s3_direct_decrypt: true,
            max_audio_channels: None,
            max_bitrate_bps: None,
        }
    }

    #[test]
    fn requesting_sdr_only_replaces_hdr_video_and_keeps_other_limits() {
        use prism_core::{HdrFormat, VideoColorSpace};

        let mut caps = web_caps();
        let mut source = MediaStreamProfile {
            driver_kind: DriverKind::S3,
            is_encrypted_s3: true,
            container: Some("webm".into()),
            video_codec: Some("vp9".into()),
            hdr: Some(HdrSource {
                format: HdrFormat::Hlg,
                primaries: VideoColorSpace::Bt2020,
                matrix: VideoColorSpace::Bt2020,
            }),
            video_long_edge: Some(960),
            audio: PlaybackAudio::Unindexed(Some("opus".into()), Some(2)),
            bitrate_bps: Some(300_000),
            filename: "clip.webm".into(),
        };
        assert!(matches!(
            decide_playback(&source, &caps).unwrap(),
            PlaybackDecision::DirectS3 { .. }
        ));
        caps.requires_sdr = true;
        caps.max_bitrate_bps = Some(900_000);
        caps.max_audio_channels = Some(1);
        for codec in [Some("vp9"), None] {
            source.video_codec = codec.map(str::to_owned);
            let PlaybackDecision::WorkerHls { plan, reason } =
                decide_playback(&source, &caps).unwrap()
            else {
                panic!("the device requested SDR");
            };
            assert!(matches!(
                plan.mode(),
                TranscodeMode::FullVideo {
                    hdr: Some(_),
                    low_video_bps: None,
                    ..
                }
            ));
            assert_eq!(plan.encoded_audio_channels(), Some(1));
            assert_eq!(plan.limit_bps(), Some(900_000));
            assert!(reason.contains("HLG to SDR at the device's request"));
        }
        source.hdr = None;
        caps.max_audio_channels = Some(2);
        for codec in [Some("vp9"), None] {
            source.video_codec = codec.map(str::to_owned);
            assert!(matches!(
                decide_playback(&source, &caps).unwrap(),
                PlaybackDecision::DirectS3 { .. }
            ));
        }
    }

    #[test]
    fn retry_only_forces_an_encode_for_capped_video() {
        let mut caps = web_caps();
        let mut source = MediaStreamProfile {
            driver_kind: DriverKind::LocalFs,
            is_encrypted_s3: false,
            container: Some("mp4".into()),
            video_codec: Some("h264".into()),
            hdr: None,
            video_long_edge: Some(640),
            audio: PlaybackAudio::Unindexed(Some("aac".into()), None),
            bitrate_bps: Some(300_000),
            filename: "clip.mp4".into(),
        };
        assert!(matches!(
            decide_playback_with_retry(&source, &caps, Some(VideoRetry::CappedCopy)).unwrap(),
            PlaybackDecision::WorkerDirectStream { .. }
        ));
        caps.max_bitrate_bps = Some(500_000);
        assert!(matches!(
            decide_playback(&source, &caps).unwrap(),
            PlaybackDecision::WorkerDirectStream { .. }
        ));
        assert!(matches!(
            decide_playback_with_retry(&source, &caps, Some(VideoRetry::CappedCopy)).unwrap(),
            PlaybackDecision::WorkerHls { plan, .. }
                if !plan.copies_video() && plan.limit_bps() == Some(500_000)
        ));
        source.video_codec = None;
        assert!(matches!(
            decide_playback_with_retry(&source, &caps, Some(VideoRetry::CappedCopy)).unwrap(),
            PlaybackDecision::WorkerDirectStream { .. }
        ));
    }

    #[test]
    fn decode_retry_reencodes_even_when_the_output_codec_matches_the_source() {
        let mut caps = web_caps();
        let mut source = MediaStreamProfile {
            driver_kind: DriverKind::S3,
            is_encrypted_s3: true,
            container: Some("mp4".into()),
            video_codec: Some("vp9".into()),
            hdr: None,
            video_long_edge: Some(640),
            audio: PlaybackAudio::Unindexed(Some("opus".into()), Some(2)),
            bitrate_bps: Some(300_000),
            filename: "clip.mp4".into(),
        };
        caps.video_codecs = vec!["vp9".into()];
        caps.audio_codecs = vec!["opus".into()];
        for limit in [None, Some(500_000)] {
            caps.max_bitrate_bps = limit;
            assert!(matches!(
                decide_playback(&source, &caps).unwrap(),
                PlaybackDecision::DirectS3 { .. }
            ));
            let decision =
                decide_playback_with_retry(&source, &caps, Some(VideoRetry::Decode)).unwrap();
            let PlaybackDecision::WorkerHls { plan, reason } = decision else {
                panic!("a rejected profile cannot be copied");
            };
            assert!(reason.contains("decode"));
            assert_eq!(plan.limit_bps(), limit);
            assert!(matches!(
                plan.mode(),
                TranscodeMode::FullVideo {
                    video: VideoCodec::Vp9,
                    audio: AudioCodec::Opus,
                    ..
                }
            ));
        }
        source.video_codec = None;
        assert!(matches!(
            decide_playback_with_retry(&source, &caps, Some(VideoRetry::Decode)).unwrap(),
            PlaybackDecision::DirectS3 { .. }
        ));
    }

    #[test]
    fn music_uses_known_file_channels_without_guessing_for_older_scans() {
        let mut caps = web_caps();
        caps.containers.push("flac".into());
        caps.audio_codecs.push("flac".into());
        let mut song = MediaStreamProfile {
            driver_kind: DriverKind::LocalFs,
            is_encrypted_s3: false,
            container: Some("flac".into()),
            video_codec: None,
            hdr: None,
            video_long_edge: None,
            audio: PlaybackAudio::select(vec![], None, Some("flac".into()), Some(6)).unwrap(),
            bitrate_bps: Some(900_000),
            filename: "concert.flac".into(),
        };
        for maximum in [None, Some(6), Some(8)] {
            caps.max_audio_channels = maximum;
            assert!(matches!(
                decide_playback(&song, &caps).unwrap(),
                PlaybackDecision::WorkerDirectStream { .. }
            ));
        }
        for maximum in [1, 2] {
            caps.max_audio_channels = Some(maximum);
            let PlaybackDecision::WorkerHls { plan, .. } = decide_playback(&song, &caps).unwrap()
            else {
                panic!("surround must be mixed for {maximum} channels");
            };
            assert_eq!(plan.encoded_audio_channels(), Some(maximum));
            assert!(matches!(
                plan.mode(),
                TranscodeMode::AudioOnly {
                    copy_video: false,
                    ..
                }
            ));
        }
        song.audio = PlaybackAudio::Unindexed(Some("flac".into()), None);
        assert!(matches!(
            decide_playback(&song, &caps).unwrap(),
            PlaybackDecision::WorkerDirectStream { .. }
        ));
        song.audio = PlaybackAudio::Unindexed(Some("flac".into()), Some(1));
        caps.max_bitrate_bps = Some(128_000);
        assert!(matches!(decide_playback(&song, &caps).unwrap(),
            PlaybackDecision::WorkerHls { plan, .. } if plan.encoded_audio_channels() == Some(1)));
    }

    #[test]
    fn prioritizes_direct_s3_and_falls_back_cleanly() {
        let s3_mp4 = MediaStreamProfile {
            driver_kind: DriverKind::S3,
            is_encrypted_s3: true,
            container: Some("mov,mp4,m4a".into()),
            video_codec: Some("h264".into()),
            hdr: None,
            video_long_edge: Some(1920),
            audio: PlaybackAudio::Unindexed(Some("aac".into()), None),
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
            hdr: None,
            video_long_edge: Some(1920),
            audio: PlaybackAudio::Unindexed(Some("aac".into()), None),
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
            PlaybackDecision::WorkerHls { plan, .. } if plan == TranscodePlan::video(None, VideoCodec::H264, AudioCodec::Aac, true, None)
        ));
    }

    #[test]
    fn only_full_encodes_with_room_for_two_qualities_are_adaptive() {
        let mut caps = web_caps();
        let mut source = MediaStreamProfile {
            driver_kind: DriverKind::LocalFs,
            is_encrypted_s3: false,
            container: Some("mp4".into()),
            video_codec: Some("hevc".into()),
            hdr: None,
            video_long_edge: None,
            audio: PlaybackAudio::Unindexed(Some("aac".into()), None),
            bitrate_bps: Some(4_000_000),
            filename: "film.mp4".into(),
        };
        for (edge, limit, expected) in [
            (None, None, false),
            (Some(640), None, false),
            (Some(854), Some(1_000_000), true),
            (Some(1920), Some(999_999), false),
            (Some(1920), None, true),
        ] {
            source.video_long_edge = edge;
            caps.max_bitrate_bps = limit;
            let PlaybackDecision::WorkerHls { plan, reason } =
                decide_playback(&source, &caps).unwrap()
            else {
                panic!("HEVC must be converted");
            };
            assert_eq!(plan.adaptive(), expected);
            assert_eq!(reason.contains("adaptive"), expected);
        }
        source.audio = PlaybackAudio::Unindexed(None, None);
        assert!(matches!(decide_playback(&source, &caps).unwrap(),
            PlaybackDecision::WorkerHls { plan, .. } if !plan.adaptive()));
    }

    #[test]
    fn direct_decoders_do_not_imply_fmp4_mux_support() {
        let mut caps = web_caps();
        caps.video_codecs.push("vp8".into());
        caps.audio_codecs.push("truehd".into());
        let mut source = MediaStreamProfile {
            driver_kind: DriverKind::LocalFs,
            is_encrypted_s3: false,
            container: Some("mkv".into()),
            video_codec: Some("vp8".into()),
            hdr: None,
            video_long_edge: None,
            audio: PlaybackAudio::Unindexed(Some("truehd".into()), None),
            bitrate_bps: None,
            filename: "episode.mkv".into(),
        };
        assert!(matches!(decide_playback(&source, &caps).unwrap(),
            PlaybackDecision::WorkerHls { plan, .. } if plan == TranscodePlan::video(None, VideoCodec::H264, AudioCodec::Aac, false, None)));
        source.video_codec = Some("h264".into());
        assert!(matches!(decide_playback(&source, &caps).unwrap(),
            PlaybackDecision::WorkerHls { plan, .. } if matches!(plan.mode(), TranscodeMode::AudioOnly { copy_video: true, .. })));
        caps.containers.push("mkv".into());
        assert!(matches!(
            decide_playback(&source, &caps).unwrap(),
            PlaybackDecision::WorkerDirectStream { .. }
        ));
        assert!(PlaybackAudio::select(Vec::new(), Some(1), Some("aac".into()), None).is_err());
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
            hdr: None,
            video_long_edge: Some(1920),
            audio: PlaybackAudio::Unindexed(Some("dts".into()), None),
            bitrate_bps: Some(200_000),
            filename: "clip.mp4".into(),
        };
        assert!(matches!(decide_playback(&source, &caps).unwrap(),
            PlaybackDecision::WorkerHls { plan, .. } if matches!(plan.mode(), TranscodeMode::AudioOnly { copy_video: true, audio_bps: 85_000, audio: AudioCodec::Aac })));
        for rate in [Some(295_000), Some(310_000), None, Some(0)] {
            source.bitrate_bps = rate;
            assert!(matches!(decide_playback(&source, &caps).unwrap(),
                PlaybackDecision::WorkerHls { plan, .. } if matches!(plan.mode(), TranscodeMode::FullVideo { .. })));
        }
        source.audio = PlaybackAudio::Unindexed(Some("aac".into()), None);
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
