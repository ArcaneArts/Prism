use std::io::{self, BufRead};
use std::sync::mpsc;

use prism_desktop_lib::mpv_engine::{
    MpvEngine, MpvLoadMode, MpvRenderTarget, MpvSidecar, MpvTrackDto,
};
use serde::Deserialize;
use serde_json::json;

#[derive(Deserialize)]
#[serde(
    tag = "command",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
enum Command {
    MpvLoad {
        url: String,
        start_position_ms: Option<u64>,
        stream_start_ms: Option<u64>,
        subtitles: Option<Vec<MpvSidecar>>,
        mode: Option<MpvLoadMode>,
    },
    MpvPlay,
    MpvPause,
    MpvSeek {
        position_ms: u64,
    },
    MpvSetAudioTrack {
        track_id: Option<i64>,
    },
    MpvSetSubtitleTrack {
        track_id: Option<i64>,
    },
    MpvSetVolume {
        volume: f64,
    },
    MpvSetRate {
        rate: f64,
    },
    MpvStop,
    Events,
}

impl Command {
    fn run(self, engine: &MpvEngine) -> Result<Option<Vec<MpvTrackDto>>, String> {
        match self {
            Self::MpvLoad {
                url,
                start_position_ms,
                stream_start_ms,
                subtitles,
                mode,
            } => {
                engine.load_with_subtitles(
                    &url,
                    start_position_ms,
                    stream_start_ms,
                    subtitles.unwrap_or_default(),
                    mode.unwrap_or_default(),
                )?;
            }
            Self::MpvPlay => engine.play()?,
            Self::MpvPause => engine.pause()?,
            Self::MpvSeek { position_ms } => engine.seek(position_ms)?,
            Self::MpvSetAudioTrack { track_id } => {
                return engine.set_audio_track(track_id).map(Some);
            }
            Self::MpvSetSubtitleTrack { track_id } => {
                return engine.set_subtitle_track(track_id).map(Some);
            }
            Self::MpvSetVolume { volume } => engine.set_volume(volume)?,
            Self::MpvSetRate { rate } => engine.set_rate(rate)?,
            Self::MpvStop => engine.stop()?,
            Self::Events => {}
        }
        Ok(None)
    }
}

fn main() -> Result<(), String> {
    let (send, receive) = mpsc::channel();
    let engine = MpvEngine::open(MpvRenderTarget::Headless, move |event| {
        let _ = send.send(event);
    })?;
    for line in io::stdin().lock().lines() {
        let command: Command = serde_json::from_str(&line.map_err(|err| err.to_string())?)
            .map_err(|err| err.to_string())?;
        let result = command.run(&engine);
        let events: Vec<_> = receive.try_iter().collect();
        println!("{}", json!({"result": result, "events": events}));
    }
    Ok(())
}
