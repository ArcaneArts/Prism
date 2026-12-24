use std::path::Path;

use prism_core::{HdrSource, PrismError, Result};
use tokio::fs;

use crate::hls::{segment_duration, Playlist};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BitrateLimit(i64);

impl BitrateLimit {
    pub fn new(bps: i64) -> Result<Self> {
        if bps < 64_000 {
            return Err(PrismError::BadRequest(
                "Playback bitrate must be at least 64000 bps, or null for automatic quality".into(),
            ));
        }
        Ok(Self(bps))
    }

    pub fn allows(self, source_bps: Option<i64>) -> bool {
        source_bps.is_some_and(|rate| rate > 0 && rate <= self.0)
    }

    fn payload(self) -> i64 {
        self.0 - (self.0 / 20).max(9_000)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoCodec {
    H264,
    Vp9,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioCodec {
    Aac,
    Opus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TranscodeMode {
    Remux,
    AudioOnly {
        audio: AudioCodec,
        audio_bps: i64,
        copy_video: bool,
    },
    FullVideo {
        video: VideoCodec,
        hdr: Option<HdrSource>,
        audio: AudioCodec,
        video_bps: i64,
        peak_bps: i64,
        low_video_bps: Option<i64>,
        audio_bps: i64,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TranscodePlan {
    mode: TranscodeMode,
    limit: Option<BitrateLimit>,
    pub(super) audio_stream_index: Option<i32>,
    pub(super) mono_audio: bool,
}

impl TranscodePlan {
    pub fn remux(limit: Option<BitrateLimit>) -> Self {
        Self {
            mode: TranscodeMode::Remux,
            limit,
            audio_stream_index: None,
            mono_audio: false,
        }
    }

    pub fn audio(limit: Option<BitrateLimit>, audio: AudioCodec) -> Self {
        let audio_bps = limit.map_or(192_000, |cap| cap.payload().min(192_000));
        Self {
            mode: TranscodeMode::AudioOnly {
                audio,
                audio_bps,
                copy_video: false,
            },
            limit,
            audio_stream_index: None,
            mono_audio: false,
        }
    }

    pub(crate) fn copy_video(
        limit: Option<BitrateLimit>,
        source_bps: Option<i64>,
        audio: AudioCodec,
    ) -> Option<Self> {
        let audio_bps = match limit {
            None => 192_000,
            Some(cap) => (cap.payload() - source_bps.filter(|rate| *rate > 0)?).min(192_000),
        };
        (audio_bps >= 48_000).then_some(Self {
            mode: TranscodeMode::AudioOnly {
                audio,
                audio_bps,
                copy_video: true,
            },
            limit,
            audio_stream_index: None,
            mono_audio: false,
        })
    }

    pub fn video(
        limit: Option<BitrateLimit>,
        video: VideoCodec,
        audio: AudioCodec,
        adaptive: bool,
        hdr: Option<HdrSource>,
    ) -> Self {
        let (video_bps, peak_bps, audio_bps) = match limit {
            None => (4_000_000, 4_000_000, 160_000),
            Some(cap) => {
                let audio = (cap.0 / 32_000 * 8_000).clamp(24_000, 160_000);
                let available = cap.payload() - audio;
                let peak = (available - available / 16).min(12_000_000);
                (peak - peak / 12, peak, audio)
            }
        };
        Self {
            mode: TranscodeMode::FullVideo {
                video,
                hdr,
                audio,
                video_bps,
                peak_bps,
                low_video_bps: adaptive.then_some((video_bps / 3).min(480_000)),
                audio_bps,
            },
            limit,
            audio_stream_index: None,
            mono_audio: false,
        }
    }

    pub(super) fn encoded_audio_channels(self) -> Option<u8> {
        let rate = match self.mode {
            TranscodeMode::Remux => return None,
            TranscodeMode::AudioOnly { audio_bps, .. }
            | TranscodeMode::FullVideo { audio_bps, .. } => audio_bps,
        };
        Some(if rate < 48_000 || self.mono_audio {
            1
        } else {
            2
        })
    }

    pub fn mode(self) -> TranscodeMode {
        self.mode
    }

    pub(super) fn copies_video(self) -> bool {
        matches!(
            self.mode,
            TranscodeMode::Remux
                | TranscodeMode::AudioOnly {
                    copy_video: true,
                    ..
                }
        )
    }

    pub fn limit_bps(self) -> Option<i64> {
        self.limit.map(|cap| cap.0)
    }

    pub(super) fn check_limit(self, current_limit: Option<BitrateLimit>) -> Result<()> {
        if current_limit.is_some_and(|limit| !limit.allows(self.limit_bps())) {
            return Err(PrismError::Forbidden(
                "The bitrate limit changed. Reopen playback to use the new limit.".into(),
            ));
        }
        Ok(())
    }

    pub(super) fn exceeded_rate(self, bytes: u64, seconds: f64) -> Option<i64> {
        self.limit_bps()
            .filter(|&limit| bytes as f64 * 8.0 > seconds * limit as f64)
    }

    pub(super) async fn exceeded_segment_limit(
        self,
        playlist: Playlist,
        path: &Path,
        name: &str,
        bytes: u64,
    ) -> Result<Option<i64>> {
        if self.limit.is_none() {
            return Ok(None);
        }
        let index = fs::read_to_string(path.with_file_name(playlist.name))
            .await
            .map_err(|_| PrismError::NotFound("HLS playlist unavailable".into()))?;
        let mut previous = None;
        let mut lines = index.lines().peekable();
        while let Some(line) = lines.next() {
            let Some(value) = line.strip_prefix("#EXTINF:") else {
                continue;
            };
            let Some(segment) = lines.next().filter(|entry| playlist.is_segment(entry)) else {
                break;
            };
            let Some(mut seconds) = segment_duration(value) else {
                break;
            };
            if segment != name {
                previous = Some((segment, seconds));
                continue;
            }
            let mut total = bytes;
            if let Some((prior, duration)) =
                previous.filter(|_| seconds < 2.0 && lines.peek() == Some(&"#EXT-X-ENDLIST"))
            {
                let prior_file = fs::metadata(path.with_file_name(prior))
                    .await
                    .map_err(|_| {
                        PrismError::NotFound("preceding HLS segment unavailable".into())
                    })?;
                seconds += duration;
                total = total.saturating_add(prior_file.len());
            }
            return Ok(self.exceeded_rate(total, seconds));
        }
        Err(PrismError::NotFound("HLS segment not published".into()))
    }

    pub fn target_bps(self, source_bps: Option<i64>) -> Option<i64> {
        match self.mode {
            TranscodeMode::Remux => source_bps,
            TranscodeMode::AudioOnly {
                copy_video: false,
                audio_bps,
                ..
            } => Some(audio_bps),
            TranscodeMode::AudioOnly {
                copy_video: true, ..
            } => None,
            TranscodeMode::FullVideo {
                audio_bps,
                video_bps,
                ..
            } => Some(video_bps + audio_bps),
        }
    }
}
