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
            .recv_timeout(Duration::from_secs(3))
            .unwrap()
            .unwrap()
    }

    fn exercise(
        window: &WebviewWindow,
        clip: &str,
        subtitle: &str,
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
                vec![MpvSidecar {
                    id: Some("overlay".into()),
                    selected: stream_start_ms.is_some(),
                    url: subtitle.into(),
                    title: Some("Overlay".into()),
                    lang: Some("en".into()),
                }],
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
        } else {
            &["play", "seek", "subtitle", "resize", "end", "replay"]
        };
        for &stage in stages {
            let deadline = Instant::now() + Duration::from_secs(6);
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
                    "seek" => {
                        paused
                            && position.abs_diff(2500) < 50
                            && frame.blue > 0.8
                            && frame.red < 0.2
                    }
                    "subtitle" => paused && frame.green > 0.8 && frame.blue < 0.2,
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
            if (stage == "play" && stream_start_ms.is_none()) || stage == "after cue" {
                engine.pause().unwrap();
                engine.seek(2500).unwrap();
            } else if stage == "seek into cue" {
                engine.seek(2667).unwrap();
            } else if stage == "nudge past cue" {
                engine.seek(500).unwrap();
            } else if stage == "seek" || stage == "play" {
                let sidecar = engine
                    .tracks()
                    .into_iter()
                    .find(|track| track.sidecar_id.as_deref() == Some("overlay"))
                    .unwrap();
                assert_eq!(sidecar.title.as_deref(), Some("Overlay"));
                if stream_start_ms.is_some() {
                    assert!(sidecar.selected);
                } else {
                    engine.set_subtitle_track(Some(sidecar.id)).unwrap();
                }
            } else if stage == "subtitle" {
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
                                subtitle.to_str().unwrap(),
                                None,
                                index == 0,
                            );
                        }
                        println!("[window] fMP4 window starting at file time 20834 ms");
                        exercise(
                            &window,
                            playlist.to_str().unwrap(),
                            delayed.to_str().unwrap(),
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
