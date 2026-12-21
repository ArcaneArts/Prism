use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use prism_core::{PrismError, Result};

use crate::fmp4::Fragment;
use crate::{TranscodeMode, TranscodePlan};

pub(super) const INDEX: &str = "index.m3u8";

#[derive(Clone, Copy)]
pub(super) enum Asset {
    Playlist,
    Init,
    Segment(Playlist),
}

impl Asset {
    pub fn validate(self, bytes: &[u8], expected_size: u64) -> Result<()> {
        match self {
            Self::Playlist if !bytes.starts_with(b"#EXTM3U") => {
                Err(PrismError::Transcode("invalid HLS playlist".into()))
            }
            Self::Playlist => Ok(()),
            _ if bytes.len() as u64 != expected_size => Err(PrismError::Transcode(
                "HLS fragment changed during playback".into(),
            )),
            Self::Init => Fragment::Init.check_bytes(bytes),
            Self::Segment(_) => Fragment::Media.check_bytes(bytes),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Playlist {
    pub name: &'static str,
    init: &'static str,
    prefix: &'static str,
}

const SINGLE: Playlist = Playlist {
    name: INDEX,
    init: "init.mp4",
    prefix: "seg_",
};
const MAIN: Playlist = Playlist {
    name: "main.m3u8",
    init: "init_main.mp4",
    prefix: "seg_main_",
};
const LOW: Playlist = Playlist {
    name: "low.m3u8",
    init: "init_low.mp4",
    prefix: "seg_low_",
};

pub(super) fn is_output(name: &str) -> bool {
    let name = name.strip_suffix(".tmp").unwrap_or(name);
    [SINGLE, MAIN, LOW]
        .iter()
        .any(|playlist| name == playlist.name || name == playlist.init || playlist.is_segment(name))
}

pub(super) struct OutputMeter {
    directory: PathBuf,
    next_segment: Vec<(Playlist, u64)>,
    published_bytes: u64,
}

impl OutputMeter {
    pub fn new(directory: &Path, plan: TranscodePlan) -> Self {
        Self {
            directory: directory.into(),
            next_segment: plan.playlists().iter().map(|&list| (list, 0)).collect(),
            published_bytes: 0,
        }
    }

    pub async fn sample(mut self) -> io::Result<(Self, u64)> {
        tokio::task::spawn_blocking(move || {
            let size = |name: &str| match fs::symlink_metadata(self.directory.join(name)) {
                Ok(file) => Ok(Some(file.len())),
                Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
                Err(error) => Err(error),
            };
            let mut changing_bytes = 0u64;
            if self.next_segment.len() > 1 {
                changing_bytes += size(INDEX)?.unwrap_or_default();
                changing_bytes += size("index.m3u8.tmp")?.unwrap_or_default();
            }
            for (playlist, next) in &mut self.next_segment {
                for name in [playlist.init, playlist.name] {
                    changing_bytes += size(name)?.unwrap_or_default();
                    changing_bytes += size(&format!("{name}.tmp"))?.unwrap_or_default();
                }
                loop {
                    let name = format!("{}{next:05}.m4s", playlist.prefix);
                    let Some(bytes) = size(&name)? else {
                        changing_bytes += size(&format!("{name}.tmp"))?.unwrap_or_default();
                        break;
                    };
                    self.published_bytes = self.published_bytes.saturating_add(bytes);
                    *next += 1;
                }
            }
            let total = self.published_bytes.saturating_add(changing_bytes);
            Ok((self, total))
        })
        .await?
    }
}

impl Playlist {
    pub fn alternate_segment(self, name: &str) -> Option<(Self, String)> {
        let other = match self {
            MAIN => LOW,
            LOW => MAIN,
            _ => return None,
        };
        let suffix = name.strip_prefix(self.prefix)?;
        Some((other, format!("{}{suffix}", other.prefix)))
    }

    pub fn is_segment(self, name: &str) -> bool {
        name.strip_prefix(self.prefix)
            .and_then(|rest| rest.strip_suffix(".m4s"))
            .is_some_and(|index| {
                index.len() >= 5 && index.bytes().all(|byte| byte.is_ascii_digit())
            })
    }

    fn segments(self, text: &str, finished: bool) -> Option<Vec<&str>> {
        if !text.starts_with("#EXTM3U")
            || !text.contains(&format!("#EXT-X-MAP:URI=\"{}\"", self.init))
            || text.trim_end().ends_with("#EXT-X-ENDLIST") != finished
        {
            return None;
        }
        let mut segments = Vec::new();
        let mut lines = text.lines();
        while let Some(line) = lines.next() {
            let Some(value) = line.strip_prefix("#EXTINF:") else {
                if !line.is_empty() && !line.starts_with('#') {
                    return None;
                }
                continue;
            };
            segment_duration(value)?;
            let name = lines.next().filter(|name| self.is_segment(name))?;
            segments.push(name);
            if !finished {
                break;
            }
        }
        (!segments.is_empty()).then_some(segments)
    }
}

pub(super) fn segment_duration(value: &str) -> Option<f64> {
    value
        .split_once(',')
        .and_then(|(duration, _)| duration.parse::<f64>().ok())
        .filter(|duration| duration.is_finite() && *duration > 0.0)
}

impl TranscodePlan {
    pub(super) fn adaptive(self) -> bool {
        matches!(
            self.mode(),
            TranscodeMode::FullVideo {
                low_video_bps: Some(_),
                ..
            }
        )
    }

    pub(super) fn playlists(self) -> &'static [Playlist] {
        if self.adaptive() {
            &[MAIN, LOW]
        } else {
            &[SINGLE]
        }
    }

    pub(super) fn asset(self, name: &str) -> Result<Asset> {
        if name == INDEX {
            return Ok(Asset::Playlist);
        }
        for &playlist in self.playlists() {
            if name == playlist.name {
                return Ok(Asset::Playlist);
            }
            if name == playlist.init {
                return Ok(Asset::Init);
            }
            if playlist.is_segment(name) {
                return Ok(Asset::Segment(playlist));
            }
        }
        Err(PrismError::InvalidPath("invalid HLS asset name".into()))
    }

    pub(super) async fn playable_bytes(self, output: &Path, finished: bool) -> Result<Option<u64>> {
        let output = output.to_owned();
        tokio::task::spawn_blocking(move || self.check_playlists(&output, finished))
            .await
            .map_err(|_| PrismError::Transcode("HLS output check interrupted".into()))?
    }

    fn check_playlists(self, output: &Path, finished: bool) -> Result<Option<u64>> {
        let mut bytes = 0u64;
        if self.adaptive() {
            let Ok(master) = fs::read_to_string(output.join(INDEX)) else {
                return Ok(None);
            };
            let variants = master
                .lines()
                .zip(master.lines().skip(1))
                .filter_map(|(tag, name)| tag.starts_with("#EXT-X-STREAM-INF:").then_some(name));
            if !master.starts_with("#EXTM3U")
                || !variants.eq(self.playlists().iter().map(|playlist| playlist.name))
            {
                return Ok(None);
            }
            bytes = master.len() as u64;
        }
        for playlist in self.playlists() {
            let Ok(text) = fs::read_to_string(output.join(playlist.name)) else {
                return Ok(None);
            };
            let Some(segments) = playlist.segments(&text, finished) else {
                return Ok(None);
            };
            bytes = bytes.saturating_add(text.len() as u64);
            bytes = bytes.saturating_add(Fragment::Init.file_bytes(&output.join(playlist.init))?);
            for name in segments {
                bytes = bytes.saturating_add(Fragment::Media.file_bytes(&output.join(name))?);
            }
        }
        Ok(Some(bytes))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AudioCodec, VideoCodec};

    #[tokio::test]
    async fn output_meter_counts_both_variants_and_only_counts_renames_once() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path();
        let plan = TranscodePlan::video(None, VideoCodec::H264, AudioCodec::Aac, true, None);
        let meter = OutputMeter::new(path, plan);
        for name in [
            INDEX,
            MAIN.init,
            MAIN.name,
            LOW.init,
            LOW.name,
            "seg_main_00000.m4s",
            "seg_low_00000.m4s.tmp",
        ] {
            fs::write(path.join(name), [0; 10]).unwrap();
        }
        fs::write(path.join(".prism-hls"), [0; 100]).unwrap();
        let (meter, bytes) = meter.sample().await.unwrap();
        assert_eq!(bytes, 70);
        fs::rename(
            path.join("seg_low_00000.m4s.tmp"),
            path.join("seg_low_00000.m4s"),
        )
        .unwrap();
        fs::write(path.join("seg_main_00001.m4s"), [0; 20]).unwrap();
        fs::write(path.join("main.m3u8.tmp"), [0; 15]).unwrap();
        let (meter, bytes) = meter.sample().await.unwrap();
        assert_eq!(bytes, 105);
        fs::rename(path.join("main.m3u8.tmp"), path.join(MAIN.name)).unwrap();
        assert_eq!(meter.sample().await.unwrap().1, 95);
    }
}
