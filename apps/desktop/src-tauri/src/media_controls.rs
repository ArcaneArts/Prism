use souvlaki::{MediaControlEvent, MediaControls, MediaMetadata, MediaPlayback, PlatformConfig};
use tracing::debug;

/// Wrapper around OS media keys / Now Playing metadata via `souvlaki`.
/// Gracefully becomes a no-op if OS media session registration isn't available (e.g. headless CI).
pub struct OsMediaControls {
    inner: Option<MediaControls>,
}

impl OsMediaControls {
    pub fn try_new<F>(on_event: F) -> Self
    where
        F: Fn(MediaControlEvent) + Send + 'static,
    {
        let config = PlatformConfig {
            dbus_name: "dev.arcanearts.prism",
            display_name: "Prism",
            hwnd: None,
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

    pub fn set_now_playing(&mut self, title: &str, artist: Option<&str>, playing: bool) {
        let Some(controls) = self.inner.as_mut() else {
            return;
        };
        let _ = controls.set_metadata(MediaMetadata {
            title: Some(title),
            artist,
            album: Some("Prism"),
            ..Default::default()
        });
        let playback = if playing {
            MediaPlayback::Playing { progress: None }
        } else {
            MediaPlayback::Paused { progress: None }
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
