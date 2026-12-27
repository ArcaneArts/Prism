#[cfg(not(target_os = "macos"))]
fn main() {
    panic!("This test uses the macOS Tauri window");
}

#[cfg(target_os = "macos")]
fn main() {
    macos::run();
}

#[cfg(target_os = "macos")]
mod macos {
    use std::process::Command;
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    use objc2_app_kit::{NSColorSpace, NSImageView, NSView};
    use prism_desktop_lib::configure_video_window;
    use prism_desktop_lib::mpv_engine::{
        MpvEngine, MpvEvent, MpvLoadMode, MpvRenderTarget, MpvSidecar,
    };
    use tauri::{LogicalSize, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

    #[derive(Debug)]
    struct Sample {
        width: f64,
        height: f64,
        red: f64,
        green: f64,
        blue: f64,
    }

    fn sample(webview: &NSView) -> Result<Option<Sample>, &'static str> {
        let parent = unsafe { webview.superview() }.ok_or("no WebView parent")?;
        let children = parent.subviews();
        let mut host = None;
        for child in children.iter() {
            if let Some(view) = child.downcast_ref::<NSImageView>() {
                if host.is_some() {
                    return Err("multiple video surfaces");
                }
                host = Some(view.frame());
            } else if std::ptr::eq(&*child, webview) {
                let Some(frame) = host else { continue };
                if frame != webview.frame() || webview.isOpaque() {
                    return Err("WebView is opaque or does not match the video surface");
                }
                let bounds = parent.bounds();
                let bitmap = parent
                    .bitmapImageRepForCachingDisplayInRect(bounds)
                    .ok_or("no bitmap")?;
                parent.cacheDisplayInRect_toBitmapImageRep(bounds, &bitmap);
                let color = bitmap
                    .colorAtX_y(bitmap.pixelsWide() / 2, bitmap.pixelsHigh() / 2)
                    .and_then(|pixel| pixel.colorUsingColorSpace(&NSColorSpace::sRGBColorSpace()))
                    .ok_or("no center pixel")?;
                return Ok(Some(Sample {
                    width: frame.size.width,
                    height: frame.size.height,
                    red: color.redComponent(),
                    green: color.greenComponent(),
                    blue: color.blueComponent(),
                }));
            }
        }
        if host.is_some() {
            return Err("video surface above the controls");
        }
        Ok(None)
    }

    fn capture(window: &WebviewWindow) -> Option<Sample> {
        let (sender, receiver) = mpsc::channel();
        window
            .with_webview(move |platform| {
                let webview = unsafe { &*platform.inner().cast::<NSView>() };
                let _ = sender.send(sample(webview));
            })
            .unwrap();
        receiver
            .recv_timeout(Duration::from_secs(30))
            .unwrap()
            .unwrap()
    }

    // Blu-ray PGS uses a 90 kHz clock. Draw the same green rectangle as the
    // ASS fixture at 2 s, then clear it at 3.5 s. No fonts or sample media.
    fn pgs_overlay() -> Vec<u8> {
        let mut bytes = Vec::new();
        let mut segment = |ms: u32, kind: u8, payload: &[u8]| {
            bytes.extend_from_slice(b"PG");
            bytes.extend_from_slice(&(ms * 90).to_be_bytes());
            bytes.extend_from_slice(&[0; 4]);
            bytes.push(kind);
            bytes.extend_from_slice(&u16::try_from(payload.len()).unwrap().to_be_bytes());
            bytes.extend_from_slice(payload);
        };
        // A 320x180 presentation with one 80x50 object at (120, 65).
        segment(
            2000,
            0x16,
            &[
                1, 64, 0, 180, 0x20, 0, 0, 0x80, 0, 0, 1, 0, 0, 0, 0, 0, 120, 0, 65,
            ],
        );
        segment(2000, 0x17, &[1, 0, 0, 120, 0, 65, 0, 80, 0, 50]);
        // Palette entry 1 in Y, Cr, Cb, alpha order.
        segment(2000, 0x14, &[0, 0, 1, 145, 34, 54, 255]);
        let rows = [0, 0xc0, 80, 1, 0, 0].repeat(50);
        let mut object = vec![0, 0, 0, 0xc0];
        object.extend_from_slice(&(4 + rows.len() as u32).to_be_bytes()[1..]);
        object.extend_from_slice(&[0, 80, 0, 50]);
        object.extend(rows);
        segment(2000, 0x15, &object);
        segment(2000, 0x80, &[]);
        segment(3500, 0x16, &[1, 64, 0, 180, 0x20, 0, 1, 0, 0, 0, 0]);
        segment(3500, 0x80, &[]);
        bytes
    }

    fn exercise(
        window: &WebviewWindow,
        clip: &str,
        sidecar: Option<&str>,
        stream_start_ms: Option<u64>,
        stop: bool,
    ) {
        assert!(capture(window).is_none());
        window.set_size(LogicalSize::new(960., 600.)).unwrap();
        let (events, receive) = mpsc::channel();
        let target = MpvRenderTarget::Webview(Box::new(window.clone()));
        let engine = MpvEngine::open(target, move |event| {
            let _ = events.send(event);
        })
        .unwrap();
        engine
            .load_with_subtitles(
                clip,
                None,
                stream_start_ms,
                sidecar
                    .into_iter()
                    .map(|subtitle| MpvSidecar {
                        id: Some("overlay".into()),
                        selected: stream_start_ms.is_some(),
                        url: subtitle.into(),
                        title: Some("Overlay".into()),
                        lang: Some("en".into()),
                    })
                    .collect(),
                MpvLoadMode::Play,
            )
            .unwrap();
        let mut paused = false;
        let mut position = 0;
        let mut ended = false;
        let stages: &[&str] = if stream_start_ms.is_some() {
            &[
                "play",
                "before cue",
                "during cue",
                "after cue",
                "seek into cue",
                "nudge past cue",
                "rewind",
            ]
        } else if sidecar.is_none() {
            &[
                "play",
                "seek",
                "subtitle",
                "hide PGS",
                "show PGS again",
                "playing PGS",
                "cleared PGS",
                "rewind into PGS",
                "resize",
                "end",
                "replay",
            ]
        } else {
            &["play", "seek", "subtitle", "resize", "end", "replay"]
        };
        for &stage in stages {
            let deadline = Instant::now() + Duration::from_secs(30);
            loop {
                match receive.recv_timeout(Duration::from_millis(50)) {
                    Ok(MpvEvent::PlaybackError { message } | MpvEvent::Error { message }) => {
                        panic!("{message}")
                    }
                    Ok(MpvEvent::Position { position_ms }) => position = position_ms,
                    Ok(MpvEvent::Paused { paused: value }) => paused = value,
                    Ok(MpvEvent::Eof) => {
                        assert_eq!(stage, "end");
                        assert!(!ended);
                        ended = true;
                    }
                    _ => {}
                }
                let frame = capture(window).expect("video host missing");
                let matches = match stage {
                    "play" => {
                        position >= 250
                            && frame.width == 960.
                            && frame.red > 0.8
                            && frame.blue < 0.2
                    }
                    "seek" | "hide PGS" => {
                        paused
                            && position.abs_diff(2500) < 50
                            && frame.blue > 0.8
                            && frame.red < 0.2
                    }
                    "subtitle" | "show PGS again" | "rewind into PGS" => {
                        paused
                            && position.abs_diff(2500) < 50
                            && frame.green > 0.8
                            && frame.blue < 0.2
                    }
                    "playing PGS" => {
                        !paused && (2750..3450).contains(&position) && frame.green > 0.8
                    }
                    "cleared PGS" => {
                        !paused && (3500..4000).contains(&position) && frame.blue > 0.8
                    }
                    "before cue" => (2050..2300).contains(&position) && frame.blue > 0.8,
                    "during cue" => (2300..2700).contains(&position) && frame.green > 0.8,
                    "after cue" => (2750..3500).contains(&position) && frame.blue > 0.8,
                    "seek into cue" => paused && position.abs_diff(2500) < 50 && frame.green > 0.8,
                    "nudge past cue" => paused && position.abs_diff(2667) < 50 && frame.blue > 0.8,
                    "rewind" => paused && position.abs_diff(500) < 50 && frame.red > 0.8,
                    "end" => ended && paused && position > 3700 && frame.blue > 0.8,
                    "replay" => !paused && (200..1500).contains(&position) && frame.red > 0.8,
                    _ => paused && frame.width == 390. && frame.height == 700. && frame.blue > 0.8,
                };
                if matches {
                    println!("[window] {stage}: {position} ms, paused={paused}, {frame:?}");
                    break;
                }
                assert!(
                    Instant::now() < deadline,
                    "{stage}: {position} ms, paused={paused}, {frame:?}"
                );
            }
            if stage == "cleared PGS" {
                engine.set_rate(1.0).unwrap();
                engine.pause().unwrap();
                engine.seek(2500).unwrap();
            } else if (stage == "play" && stream_start_ms.is_none()) || stage == "after cue" {
                engine.pause().unwrap();
                if sidecar.is_none() {
                    engine.set_subtitle_track(None).unwrap();
                }
                engine.seek(2500).unwrap();
            } else if stage == "seek into cue" {
                engine.seek(2667).unwrap();
            } else if stage == "nudge past cue" {
                engine.seek(500).unwrap();
            } else if matches!(stage, "seek" | "play" | "hide PGS") {
                let sidecar_id = sidecar.map(|_| "overlay");
                let overlay = engine
                    .tracks()
                    .into_iter()
                    .find(|track| {
                        track.track_type == "sub" && track.sidecar_id.as_deref() == sidecar_id
                    })
                    .unwrap();
                assert_eq!(overlay.title.as_deref(), Some("Overlay"));
                if sidecar.is_none() {
                    assert_eq!(overlay.codec.as_deref(), Some("hdmv_pgs_subtitle"));
                }
                if stream_start_ms.is_some() {
                    assert!(overlay.selected);
                    // Slow enough for a busy host to capture each cue.
                    engine.set_rate(0.25).unwrap();
                } else {
                    engine.set_subtitle_track(Some(overlay.id)).unwrap();
                }
            } else if stage == "subtitle" && sidecar.is_none() {
                engine.set_subtitle_track(None).unwrap();
            } else if stage == "show PGS again" {
                engine.set_rate(0.25).unwrap();
                engine.play().unwrap();
            } else if stage == "subtitle" || stage == "rewind into PGS" {
                engine.set_subtitle_track(None).unwrap();
                window.set_size(LogicalSize::new(390., 700.)).unwrap();
            } else if stage == "resize" {
                engine.play().unwrap();
            } else if stage == "end" {
                engine.seek(0).unwrap();
                engine.play().unwrap();
            }
        }
        if stop {
            engine.stop().unwrap();
        }
        engine.shutdown();
        assert!(capture(window).is_none());
        println!("[window] removed surface (explicit stop={stop})");
    }

    pub(super) fn run() {
        let dir = tempfile::tempdir().unwrap();
        let subtitle = dir.path().join("overlay.ass");
        let drawing = r"[Script Info]
ScriptType: v4.00+
PlayResX: 320
PlayResY: 180
[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,20,&H0000FF00,&H0000FF00,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,0,0,7,0,0,0,1
[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:02.00,0:00:03.50,Default,,0,0,0,,{\pos(120,65)\p1}m 0 0 l 80 0 80 50 0 50
";
        std::fs::write(&subtitle, drawing).unwrap();
        let delayed = dir.path().join("delayed.ass");
        std::fs::write(
            &delayed,
            drawing.replace("0:00:02.00,0:00:03.50", "0:00:23.20,0:00:23.47"),
        )
        .unwrap();
        let clips = [
            ("avc.mkv", &["libx264"][..]),
            (
                "hevc.mp4",
                &[
                    "libx265",
                    "-x265-params",
                    "log-level=error",
                    "-tag:v",
                    "hvc1",
                ],
            ),
            ("av1.mp4", &["libsvtav1", "-preset", "12"]),
        ]
        .map(|(name, codec)| {
            let clip = dir.path().join(name);
            assert!(
                Command::new("ffmpeg")
                    .args([
                        "-loglevel",
                        "error",
                        "-f",
                        "lavfi",
                        "-i",
                        "color=red:s=320x180:d=2:r=24",
                        "-f",
                        "lavfi",
                        "-i",
                        "color=blue:s=320x180:d=2:r=24",
                        "-filter_complex",
                        "[0:v][1:v]concat=n=2:v=1:a=0",
                        "-an",
                        "-c:v",
                    ])
                    .args(codec)
                    .arg(&clip)
                    .status()
                    .unwrap()
                    .success()
            );
            clip
        });
        let pgs = dir.path().join("embedded.mkv");
        std::fs::write(dir.path().join("overlay.sup"), pgs_overlay()).unwrap();
        assert!(
            Command::new("ffmpeg")
                .current_dir(dir.path())
                .args([
                    "-v",
                    "error",
                    "-copyts", // Keep the first subtitle at 2 s instead of rebasing it to zero.
                    "-i",
                    "avc.mkv",
                    "-i",
                    "overlay.sup",
                    "-map",
                    "0:v",
                    "-map",
                    "1:s",
                    "-c",
                    "copy",
                    "-metadata:s:s:0",
                    "title=Overlay",
                    "-disposition:s:0",
                    "0",
                    "embedded.mkv"
                ])
                .status()
                .unwrap()
                .success()
        );
        let playlist = dir.path().join("window.m3u8");
        assert!(
            Command::new("ffmpeg")
                .current_dir(dir.path())
                .args([
                    "-v",
                    "error",
                    "-i",
                    "avc.mkv",
                    "-c:v",
                    "libx264",
                    "-g",
                    "24",
                    "-bf",
                    "0",
                    "-hls_time",
                    "1",
                    "-hls_segment_type",
                    "fmp4",
                    "window.m3u8",
                ])
                .status()
                .unwrap()
                .success()
        );
        let mut app = tauri::Builder::default()
            .activate_ignoring_other_apps(false)
            .setup(move |app| {
                let mut config = app.config().app.windows[0].clone();
                config.url = WebviewUrl::External("about:blank".parse()?);
                config.visible = false;
                config.focus = false;
                config.incognito = true;
                let window =
                    configure_video_window(WebviewWindowBuilder::from_config(app, &config)?)
                        .inner_size(960., 600.)
                        .build()?;
                let app = app.handle().clone();
                std::thread::spawn(move || {
                    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        for (index, clip) in clips.iter().enumerate() {
                            println!("[window] {}", clip.file_name().unwrap().to_string_lossy());
                            exercise(
                                &window,
                                clip.to_str().unwrap(),
                                Some(subtitle.to_str().unwrap()),
                                None,
                                index == 0,
                            );
                        }
                        println!("[window] MKV with embedded PGS");
                        exercise(&window, pgs.to_str().unwrap(), None, None, true);
                        println!("[window] fMP4 window starting at file time 20834 ms");
                        exercise(
                            &window,
                            playlist.to_str().unwrap(),
                            Some(delayed.to_str().unwrap()),
                            Some(20834),
                            true,
                        );
                    }));
                    app.exit(i32::from(result.is_err()));
                });
                Ok(())
            })
            .build(tauri::generate_context!())
            .unwrap();
        app.set_activation_policy(tauri::ActivationPolicy::Prohibited);
        let code = app.run_return(|_, _| {});
        dir.close().unwrap();
        assert_eq!(code, 0);
    }
}
