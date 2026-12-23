use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::{MpvEvent, MpvHandle};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MpvTrackDto {
    pub id: i64,
    pub source_index: Option<i32>,
    pub sidecar_id: Option<String>,
    pub track_type: String,
    pub title: Option<String>,
    pub lang: Option<String>,
    pub codec: Option<String>,
    pub selected: bool,
}

/// A subtitle file to add next to the video (the worker's sidecar URL, token included).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MpvSidecar {
    pub id: Option<String>,
    #[serde(default)]
    pub selected: bool,
    pub url: String,
    pub title: Option<String>,
    pub lang: Option<String>,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MpvLoadMode {
    #[default]
    Play,
    Paused,
    Renew,
    SelectAudio {
        index: i32,
        paused: bool,
    },
}

#[derive(Default)]
pub(super) struct FileTracks {
    stream_start_ms: Option<u64>,
    files: Vec<MpvSidecar>,
    mode: MpvLoadMode,
    audio: Option<String>,
    subtitle: Option<String>,
}

impl MpvHandle {
    pub(super) fn prepare_tracks(
        &self,
        stream_start_ms: Option<u64>,
        files: Vec<MpvSidecar>,
        mode: MpvLoadMode,
    ) -> Result<(), String> {
        let mut tracks = FileTracks {
            stream_start_ms,
            files,
            mode,
            ..FileTracks::default()
        };
        match mode {
            MpvLoadMode::Play => self.set_prop_str("pause", "no")?,
            // Keep the default soundtrack silent until the file's track list is available.
            MpvLoadMode::Paused | MpvLoadMode::SelectAudio { .. } => {
                self.set_prop_str("pause", "yes")?
            }
            MpvLoadMode::Renew => {
                tracks.audio = self.get_prop_str("aid");
                if !tracks.files.iter().any(|sub| sub.selected) {
                    tracks.subtitle = self.get_prop_str("sid");
                }
            }
        }
        let mut current = self
            .file_tracks
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        *current = Arc::new(tracks);
        Ok(())
    }

    pub(super) fn is_hls(&self) -> bool {
        self.file_tracks().stream_start_ms.is_some()
    }

    fn file_tracks(&self) -> Arc<FileTracks> {
        self.file_tracks
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .clone()
    }

    pub(super) fn read_tracks(&self) -> Vec<MpvTrackDto> {
        let sidecars = self.file_tracks();
        let count = self.get_prop_i64("track-list/count").unwrap_or(0).max(0);
        let mut tracks = Vec::with_capacity(count as usize);
        for idx in 0..count {
            let id = self
                .get_prop_i64(&format!("track-list/{idx}/id"))
                .unwrap_or(idx + 1);
            let Some(track_type) = self.get_prop_str(&format!("track-list/{idx}/type")) else {
                continue;
            };
            let title = self
                .get_prop_str(&format!("track-list/{idx}/title"))
                .filter(|s| !s.is_empty());
            let lang = self
                .get_prop_str(&format!("track-list/{idx}/lang"))
                .filter(|s| !s.is_empty());
            let codec = self
                .get_prop_str(&format!("track-list/{idx}/codec"))
                .filter(|s| !s.is_empty());
            let selected = self
                .get_prop_str(&format!("track-list/{idx}/selected"))
                .is_some_and(|s| s == "yes" || s == "true" || s == "1");
            let source_index = self
                .get_prop_i64(&format!("track-list/{idx}/ff-index"))
                .and_then(|index| i32::try_from(index).ok())
                .filter(|index| *index >= 0);
            let sidecar_id = if track_type == "sub" && !sidecars.files.is_empty() {
                self.get_prop_str(&format!("track-list/{idx}/external-filename"))
                    .and_then(|url| sidecars.files.iter().find(|sub| sub.url == url))
                    .and_then(|sub| sub.id.clone())
            } else {
                None
            };
            tracks.push(MpvTrackDto {
                id,
                source_index,
                sidecar_id,
                track_type,
                title,
                lang,
                codec,
                selected,
            });
        }
        tracks
    }

    pub(super) fn restore_tracks(&self, callback: &dyn Fn(MpvEvent)) {
        let sidecars = self.file_tracks();
        if let MpvLoadMode::SelectAudio { index, paused } = sidecars.mode {
            let result = self
                .read_tracks()
                .into_iter()
                .find(|track| track.track_type == "audio" && track.source_index == Some(index))
                .ok_or_else(|| format!("Audio stream {index} is missing from this file."))
                .and_then(|track| self.set_prop_str("aid", &track.id.to_string()));
            if let Err(message) = result {
                callback(MpvEvent::PlaybackError { message });
                return;
            }
            if !paused && let Err(message) = self.set_prop_str("pause", "no") {
                callback(MpvEvent::PlaybackError { message });
                return;
            }
        }
        if let Some(audio) = &sidecars.audio
            && let Err(message) = self.set_prop_str("aid", audio)
        {
            callback(MpvEvent::Error {
                message: format!("Couldn't restore audio: {message}"),
            });
        }
        let delay = -(sidecars.stream_start_ms.unwrap_or_default() as f64) / 1000.0;
        if let Err(message) = self.set_prop_str("sub-delay", &format!("{delay:.3}"))
            && !sidecars.files.is_empty()
        {
            callback(MpvEvent::Error {
                message: format!("Couldn't sync subtitles: {message}"),
            });
        }
        for sub in &sidecars.files {
            let title = sub.title.as_deref().unwrap_or("");
            let lang = sub.lang.as_deref().unwrap_or("");
            let mode = if sub.selected { "select" } else { "auto" };
            if let Err(err) = self.run_cmd(&["sub-add", &sub.url, mode, title, lang]) {
                let name = if title.is_empty() {
                    "A subtitle"
                } else {
                    title
                };
                callback(MpvEvent::Error {
                    message: format!("{name} didn't load: {err}"),
                });
            }
        }
        if let Some(subtitle) = &sidecars.subtitle
            && let Err(message) = self.set_prop_str("sid", subtitle)
        {
            callback(MpvEvent::Error {
                message: format!("Couldn't restore subtitles: {message}"),
            });
        }
    }
}
