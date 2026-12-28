use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use prism_core::{PrismError, Result};

use crate::fmp4::Fragment;
use crate::{TranscodeMode, TranscodePlan};

pub(super) const INDEX: &str = "index.m3u8";

/// A fast encoder finishes several segments a second. One reload picks them up together.
const RELOAD_FLOOR: Duration = Duration::from_millis(500);
/// hls.js gives up on a playlist that has not started to arrive after 10 s.
const RELOAD_LIMIT: Duration = Duration::from_secs(9);

/// Whether to keep a player waiting for segment `awaited` of a playlist that is still growing.
pub(super) fn holds_reload(playlist: &[u8], awaited: u64, waited: Duration) -> bool {
    let listed = playlist
        .split(|&byte| byte == b'\n')
        .filter(|line| line.starts_with(b"#EXTINF:"))
        .count() as u64;
    // hls.js needs up to three segments before it can start. Release each
    // opening segment as soon as it appears, then batch subsequent reloads.
    let batching = awaited >= 3 && waited < RELOAD_FLOOR;
    // A master playlist lists no segments and never changes.
    listed > 0 && waited < RELOAD_LIMIT && (listed <= awaited || batching)
}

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

    fn segments(self, text: &str, finished: bool) -> Option<Vec<(&str, f64)>> {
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
            let seconds = segment_duration(value)?;
            let name = lines.next().filter(|name| self.is_segment(name))?;
            segments.push((name, seconds));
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

fn replace_playlist(output: &Path, name: &str, text: &str) -> Result<()> {
    let temp = output.join(format!("{name}.tmp"));
    fs::File::create_new(&temp)
        .and_then(|mut file| file.write_all(text.as_bytes()))
        .and_then(|()| fs::rename(temp, output.join(name)))
        .map_err(|_| {
            PrismError::Transcode(format!(
                "cannot finish HLS playlist; {}",
                crate::fmp4::STORAGE_HINT
            ))
        })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct PlayableOutput {
    pub bytes: u64,
    pub opening_over_limit: bool,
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

    pub(super) async fn playable_output(
        self,
        output: &Path,
        finished: bool,
    ) -> Result<Option<PlayableOutput>> {
        let output = output.to_owned();
        tokio::task::spawn_blocking(move || self.check_playlists(&output, finished))
            .await
            .map_err(|_| PrismError::Transcode("HLS output check interrupted".into()))?
    }

    fn check_playlists(self, output: &Path, finished: bool) -> Result<Option<PlayableOutput>> {
        let mut opening_over_limit = false;
        let mut bytes = 0u64;
        // FFmpeg can round the target duration to zero and omit both
        // STREAM-INF entries when the entire clip lasts at most 500 ms.
        // Wait for both complete, validated renditions before changing files.
        let mut replacements = Vec::new();
        let mut short_master = None;
        if self.adaptive() {
            let Ok(master) = fs::read_to_string(output.join(INDEX)) else {
                return Ok(None);
            };
            let variants = master
                .lines()
                .zip(master.lines().skip(1))
                .filter_map(|(tag, name)| tag.starts_with("#EXT-X-STREAM-INF:").then_some(name));
            if finished && master.lines().eq(["#EXTM3U", "#EXT-X-VERSION:7"]) {
                short_master = Some(String::from("#EXTM3U\n#EXT-X-VERSION:7\n"));
            } else if !master.starts_with("#EXTM3U")
                || !variants.eq(self.playlists().iter().map(|playlist| playlist.name))
            {
                return Ok(None);
            } else {
                bytes = master.len() as u64;
            }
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
            let zero_target = text.lines().any(|line| line == "#EXT-X-TARGETDURATION:0");
            if zero_target {
                if !finished || segments.len() != 1 || segments[0].1 > 0.5 {
                    return Ok(None);
                }
                let fixed = text.replacen("#EXT-X-TARGETDURATION:0", "#EXT-X-TARGETDURATION:1", 1);
                replacements.push((playlist.name, fixed));
            } else if short_master.is_some() {
                return Ok(None);
            }
            for (index, (name, seconds)) in segments.into_iter().enumerate() {
                let media_bytes = Fragment::Media.file_bytes(&output.join(name))?;
                if index == 0 && self.exceeded_rate(media_bytes, seconds).is_some() {
                    opening_over_limit = true;
                }
                bytes = bytes.saturating_add(media_bytes);
                if let Some(master) = &mut short_master {
                    let bandwidth = (media_bytes as f64 * 8.0 / seconds).ceil() as u64;
                    master.push_str(&format!(
                        "#EXT-X-STREAM-INF:BANDWIDTH={bandwidth}\n{}\n",
                        playlist.name
                    ));
                }
            }
        }
        if let Some(master) = short_master {
            bytes = bytes.saturating_add(master.len() as u64);
            replacements.push((INDEX, master));
        }
        for (name, text) in replacements {
            replace_playlist(output, name, &text)?;
        }
        Ok(Some(PlayableOutput {
            bytes,
            opening_over_limit,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AudioCodec, VideoCodec};

    #[test]
    fn opening_reloads_wait_for_the_requested_segment_but_not_a_batch() {
        let mut playlist = b"#EXTM3U\n".to_vec();
        for segment in 0..3 {
            playlist.extend_from_slice(format!("#EXTINF:2,\nseg_{segment}.m4s\n").as_bytes());
            assert!(!holds_reload(&playlist, segment, Duration::ZERO));
            assert!(holds_reload(&playlist, segment + 1, RELOAD_FLOOR));
        }
        playlist.extend_from_slice(b"#EXTINF:2,\nseg_3.m4s\n");
        assert!(holds_reload(&playlist, 3, Duration::ZERO));
        assert!(!holds_reload(&playlist, 3, RELOAD_FLOOR));
        assert!(!holds_reload(&playlist, 4, RELOAD_LIMIT));
    }

    #[test]
    fn short_master_requires_both_complete_fragments_and_counts_final_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        let plan = TranscodePlan::video(None, VideoCodec::H264, AudioCodec::Aac, true, None);
        let header = "#EXTM3U\n#EXT-X-VERSION:7\n";
        fs::write(path.join(INDEX), header).unwrap();
        let media = |kind: &str, duration: &str| {
            format!(
                "{header}#EXT-X-TARGETDURATION:0\n#EXT-X-MAP:URI=\"init_{kind}.mp4\"\n#EXTINF:{duration},\nseg_{kind}_00000.m4s\n#EXT-X-ENDLIST\n"
            )
        };
        let fragment = b"\0\0\0\x0cmoofdata\0\0\0\x0cmdataaaa";
        for name in ["main", "low"] {
            fs::write(
                path.join(format!("init_{name}.mp4")),
                b"\0\0\0\x0cftypiso5\0\0\0\x0cmoovdata",
            )
            .unwrap();
            fs::write(path.join(format!("{name}.m3u8")), media(name, "0.5")).unwrap();
        }
        fs::write(path.join("seg_main_00000.m4s"), fragment).unwrap();
        let low = path.join("seg_low_00000.m4s");
        fs::write(&low, &fragment[..20]).unwrap();
        assert!(plan.check_playlists(path, true).is_err());
        fs::write(&low, fragment).unwrap();
        fs::write(path.join(LOW.name), media("low", "2.0")).unwrap();
        assert_eq!(plan.check_playlists(path, true).unwrap(), None);
        fs::write(path.join(LOW.name), media("low", "0.5")).unwrap();
        assert_eq!(plan.check_playlists(path, false).unwrap(), None);
        assert_eq!(
            fs::read_to_string(path.join(MAIN.name)).unwrap(),
            media("main", "0.5")
        );
        assert_eq!(fs::read_to_string(path.join(INDEX)).unwrap(), header);

        let checked = plan.check_playlists(path, true).unwrap().unwrap();
        assert!(!checked.opening_over_limit);
        let master = fs::read_to_string(path.join(INDEX)).unwrap();
        assert_eq!(
            master.matches("#EXT-X-STREAM-INF:BANDWIDTH=384\n").count(),
            2
        );
        assert_eq!(
            checked.bytes,
            fs::read_dir(path)
                .unwrap()
                .map(|f| f.unwrap().metadata().unwrap().len())
                .sum::<u64>()
        );
        assert_eq!(plan.check_playlists(path, true).unwrap(), Some(checked));
    }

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
