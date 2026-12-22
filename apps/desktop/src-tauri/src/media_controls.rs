use std::time::Duration;

use serde::Serialize;
use souvlaki::{
    MediaControlEvent, MediaControls, MediaMetadata, MediaPlayback, MediaPosition, PlatformConfig,
    SeekDirection,
};
use tauri::Manager;
use tracing::debug;

#[derive(Serialize)]
#[serde(
    tag = "action",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
enum MediaKey {
    Play,
    Pause,
    Toggle,
    Next,
    Previous,
    Stop,
    Seek { position_ms: u64 },
    SeekBy { delta_ms: i64 },
}

impl MediaKey {
    fn from_event(event: MediaControlEvent) -> Option<Self> {
        use MediaControlEvent as Event;
        use SeekDirection::{Backward, Forward};

        Some(match event {
            Event::Play => Self::Play,
            Event::Pause => Self::Pause,
            Event::Toggle => Self::Toggle,
            Event::Next => Self::Next,
            Event::Previous => Self::Previous,
            Event::Stop => Self::Stop,
            Event::SetPosition(position) => Self::Seek {
                position_ms: position.0.as_millis().try_into().ok()?,
            },
            Event::Seek(Forward) => Self::SeekBy { delta_ms: 30_000 },
            Event::Seek(Backward) => Self::SeekBy { delta_ms: -15_000 },
            Event::SeekBy(direction, duration) => {
                let millis = i64::try_from(duration.as_millis()).ok()?;
                Self::SeekBy {
                    delta_ms: match direction {
                        Forward => millis,
                        Backward => -millis,
                    },
                }
            }
            Event::SetVolume(_) | Event::OpenUri(_) | Event::Raise | Event::Quit => return None,
        })
    }
}

/// Wrapper around OS media keys / Now Playing metadata via `souvlaki`.
/// Gracefully becomes a no-op if OS media session registration isn't available (e.g. headless CI).
#[derive(Default)]
pub struct OsMediaControls {
    inner: Option<MediaControls>,
}

impl OsMediaControls {
    pub fn try_new(window: &tauri::WebviewWindow) -> Self {
        #[cfg(target_os = "windows")]
        let hwnd = match window.hwnd() {
            Ok(handle) => Some(handle.0),
            Err(err) => {
                debug!(error = ?err, "window handle unavailable for OS media controls");
                return Self::default();
            }
        };
        #[cfg(not(target_os = "windows"))]
        let hwnd = None;
        let config = PlatformConfig {
            dbus_name: "dev.arcanearts.prism",
            display_name: "Prism",
            hwnd,
        };
        let app = window.app_handle().clone();
        let on_event = move |event| {
            if let Some(key) = MediaKey::from_event(event) {
                crate::emit_player_event(&app, "prism:media-key", &key);
            }
        };
        match MediaControls::new(config) {
            Ok(mut controls) => {
                if let Err(err) = controls.attach(on_event) {
                    debug!(error = ?err, "souvlaki media controls attach skipped");
                    return Self { inner: None };
                }
                Self {
                    inner: Some(controls),
                }
            }
            Err(err) => {
                debug!(error = ?err, "souvlaki media controls unavailable in this environment");
                Self { inner: None }
            }
        }
    }

    pub fn set_now_playing(
        &mut self,
        title: &str,
        artist: Option<&str>,
        playing: bool,
        duration_ms: Option<u64>,
        position_ms: Option<u64>,
    ) {
        let Some(controls) = self.inner.as_mut() else {
            return;
        };
        let _ = controls.set_metadata(MediaMetadata {
            title: Some(title),
            artist,
            album: Some("Prism"),
            duration: duration_ms.map(Duration::from_millis),
            ..Default::default()
        });
        let progress = position_ms.map(|ms| MediaPosition(Duration::from_millis(ms)));
        let playback = if playing {
            MediaPlayback::Playing { progress }
        } else {
            MediaPlayback::Paused { progress }
        };
        let _ = controls.set_playback(playback);
    }

    pub fn clear_now_playing(&mut self) {
        if let Some(controls) = self.inner.as_mut() {
            let _ = controls.set_playback(MediaPlayback::Stopped);
            let _ = controls.set_metadata(MediaMetadata::default());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn translates_os_commands_without_exposing_debug_strings_or_uris() {
        let payload = |event| serde_json::to_value(MediaKey::from_event(event)).unwrap();
        assert_eq!(
            payload(MediaControlEvent::Toggle),
            json!({"action": "toggle"})
        );
        assert_eq!(payload(MediaControlEvent::Next), json!({"action": "next"}));
        assert_eq!(
            payload(MediaControlEvent::SeekBy(
                SeekDirection::Backward,
                Duration::from_millis(2250)
            )),
            json!({"action": "seekBy", "deltaMs": -2250})
        );
        assert_eq!(
            payload(MediaControlEvent::SetPosition(MediaPosition(
                Duration::from_millis(12250)
            ))),
            json!({"action": "seek", "positionMs": 12250})
        );
        assert!(MediaKey::from_event(MediaControlEvent::OpenUri("private".into())).is_none());
    }
}
