use std::path::Path;

use prism_core::{PrismError, Result};
use tokio::fs;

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

impl Playlist {
    pub fn is_segment(self, name: &str) -> bool {
        name.strip_prefix(self.prefix)
            .and_then(|rest| rest.strip_suffix(".m4s"))
            .is_some_and(|index| {
                index.len() >= 5 && index.bytes().all(|byte| byte.is_ascii_digit())
            })
    }

    async fn playable(self, output: &Path, finished: bool) -> bool {
        let Ok(text) = fs::read_to_string(output.join(self.name)).await else {
            return false;
        };
        if !text.starts_with("#EXTM3U")
            || !text.contains(&format!("#EXT-X-MAP:URI=\"{}\"", self.init))
            || (finished && !text.trim_end().ends_with("#EXT-X-ENDLIST"))
        {
            return false;
        }
        let mut lines = text.lines();
        let duration = lines
            .find_map(|line| line.strip_prefix("#EXTINF:"))
            .and_then(|value| value.split_once(','))
            .and_then(|(seconds, _)| seconds.parse::<f64>().ok());
        let Some(segment) = lines.next().filter(|name| self.is_segment(name)) else {
            return false;
        };
        if !duration.is_some_and(|seconds| seconds.is_finite() && seconds > 0.0) {
            return false;
        }
        for asset in [self.init, segment] {
            if !fs::metadata(output.join(asset))
                .await
                .is_ok_and(|file| file.is_file() && file.len() > 0)
            {
                return false;
            }
        }
        true
    }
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
        if self.adaptive() {
            let Ok(master) = fs::read_to_string(output.join(INDEX)).await else {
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
        for playlist in self.playlists() {
            if !playlist.playable(output, finished).await {
                return false;
            }
        }
        true
    }
}
