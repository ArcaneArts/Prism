use std::fs;
use std::path::Path;

use prism_core::{PrismError, Result};

use crate::{TranscodeMode, TranscodePlan};

pub(super) const INDEX: &str = "index.m3u8";

#[derive(Clone, Copy)]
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

impl Playlist {
    pub fn is_segment(self, name: &str) -> bool {
        name.strip_prefix(self.prefix)
            .and_then(|rest| rest.strip_suffix(".m4s"))
            .is_some_and(|index| {
                index.len() >= 5 && index.bytes().all(|byte| byte.is_ascii_digit())
            })
    }

    fn playable(self, output: &Path, finished: bool) -> bool {
        let Ok(text) = fs::read_to_string(output.join(self.name)) else {
            return false;
        };
        let exists = |name: &str| {
            fs::metadata(output.join(name)).is_ok_and(|file| file.is_file() && file.len() > 0)
        };
        if !text.starts_with("#EXTM3U")
            || !text.contains(&format!("#EXT-X-MAP:URI=\"{}\"", self.init))
            || text.trim_end().ends_with("#EXT-X-ENDLIST") != finished
            || !exists(self.init)
        {
            return false;
        }
        let mut found_segment = false;
        let mut lines = text.lines();
        while let Some(line) = lines.next() {
            let Some(value) = line.strip_prefix("#EXTINF:") else {
                if !line.is_empty() && !line.starts_with('#') {
                    return false;
                }
                continue;
            };
            if segment_duration(value).is_none()
                || !lines
                    .next()
                    .is_some_and(|name| self.is_segment(name) && exists(name))
            {
                return false;
            }
            if !finished {
                return true;
            }
            found_segment = true;
        }
        found_segment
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

    pub(super) fn segment_playlist(self, name: &str) -> Result<Option<Playlist>> {
        if name == INDEX {
            return Ok(None);
        }
        for &playlist in self.playlists() {
            if name == playlist.name || name == playlist.init {
                return Ok(None);
            }
            if playlist.is_segment(name) {
                return Ok(Some(playlist));
            }
        }
        Err(PrismError::InvalidPath("invalid HLS asset name".into()))
    }

    pub(super) async fn playable(self, output: &Path, finished: bool) -> bool {
        let output = output.to_owned();
        tokio::task::spawn_blocking(move || self.check_playlists(&output, finished))
            .await
            .unwrap_or(false)
    }

    fn check_playlists(self, output: &Path, finished: bool) -> bool {
        if self.adaptive() {
            let Ok(master) = fs::read_to_string(output.join(INDEX)) else {
                return false;
            };
            let variants = master
                .lines()
                .zip(master.lines().skip(1))
                .filter_map(|(tag, name)| tag.starts_with("#EXT-X-STREAM-INF:").then_some(name));
            if !master.starts_with("#EXTM3U")
                || !variants.eq(self.playlists().iter().map(|playlist| playlist.name))
            {
                return false;
            }
        }
        self.playlists()
            .iter()
            .all(|playlist| playlist.playable(output, finished))
    }
}
