use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::Body;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::Response;
use axum::routing::get;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use prism_core::CipherSuite;
use prism_crypto::{PRISM_CRYPT_DEFAULT_CHUNK_SIZE, PrismCryptFileKey, encrypt_all};
use prism_desktop_lib::loopback_decrypt::LoopbackDecryptorServer;
use prism_desktop_lib::mpv_engine::{
    MpvEngine, MpvEvent, MpvLoadMode, MpvRenderTarget, MpvSidecar,
};
use prism_protocol::S3DecryptionParamsDto;
use uuid::Uuid;

static ENV_LOCK: Mutex<()> = Mutex::new(());

fn generate_video_fixtures(dir: &Path) -> (PathBuf, PathBuf, PathBuf) {
    let hevc = dir.join("fixture_hevc.mp4");
    let st = Command::new("ffmpeg")
        .args([
            "-y",
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc=duration=2:size=160x90:rate=24",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=2",
            "-c:v",
            "libx265",
            "-pix_fmt",
            "yuv420p",
            "-tag:v",
            "hvc1",
            "-c:a",
            "aac",
            "-b:a",
            "64k",
        ])
        .arg(&hevc)
        .status()
        .expect("ffmpeg must be available to build HEVC fixture");
    assert!(st.success(), "ffmpeg HEVC fixture failed");

    let av1 = dir.join("fixture_av1.mp4");
    let st = Command::new("ffmpeg")
        .args([
            "-y",
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc=duration=2:size=160x90:rate=24",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=528:duration=2",
            "-c:v",
            "libsvtav1",
            "-preset",
            "12",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-b:a",
            "64k",
        ])
        .arg(&av1)
        .status()
        .expect("ffmpeg must be available to build AV1 fixture");
    assert!(st.success(), "ffmpeg AV1 fixture failed");

    let srt = dir.join("subs.srt");
    std::fs::write(&srt, "1\n00:00:00,100 --> 00:00:01,800\nHello from MKV\n").unwrap();

    let mkv = dir.join("fixture_multi.mkv");
    let st = Command::new("ffmpeg")
        .args([
            "-y",
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc=duration=2:size=160x90:rate=24",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=2",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=660:duration=2",
            "-i",
            srt.to_str().unwrap(),
            "-map",
            "0:v:0",
            "-map",
            "1:a:0",
            "-map",
            "3:s:0",
            "-map",
            "2:a:0",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-b:a",
            "64k",
            "-c:s",
            "srt",
            "-metadata:s:a:0",
            "language=eng",
            "-metadata:s:a:1",
            "language=jpn",
            "-metadata:s:s:0",
            "language=eng",
        ])
        .arg(&mkv)
        .status()
        .expect("ffmpeg must be available to build MKV fixture");
    assert!(st.success(), "ffmpeg MKV fixture failed");

    (hevc, av1, mkv)
}

/// What macOS says about this process.
fn keeps_display_on() -> bool {
    cfg!(target_os = "macos") && {
        let listed = std::process::Command::new("pmset")
            .args(["-g", "assertions"])
            .output()
            .unwrap();
        let owner = format!("pid {}(", std::process::id());
        String::from_utf8_lossy(&listed.stdout)
            .lines()
            .any(|line| line.contains(&owner) && line.contains("PreventUserIdleDisplaySleep"))
    }
}

fn wait_for_event<F>(
    events: &Arc<Mutex<Vec<MpvEvent>>>,
    timeout: Duration,
    pred: F,
) -> Option<MpvEvent>
where
    F: Fn(&MpvEvent) -> bool,
{
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if let Some(found) = events.lock().unwrap().iter().find(|e| pred(e)).cloned() {
            return Some(found);
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    None
}

#[test]
fn headless_mpv_hevc_av1_mkv_or_reports_real_dlopen_error() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    // `PRISM_TEST_LIBMPV_PATH` points the test at a libmpv outside the default search paths.
    unsafe {
        match std::env::var("PRISM_TEST_LIBMPV_PATH") {
            Ok(path) if !path.trim().is_empty() => std::env::set_var("PRISM_LIBMPV_PATH", path),
            _ => std::env::remove_var("PRISM_LIBMPV_PATH"),
        }
    }

    let tmp = tempfile::tempdir().unwrap();
    let (hevc, av1, mkv) = generate_video_fixtures(tmp.path());

    let events: Arc<Mutex<Vec<MpvEvent>>> = Arc::new(Mutex::new(Vec::new()));
    let ev_sink = Arc::clone(&events);

    match MpvEngine::open(MpvRenderTarget::Headless, move |evt| {
        ev_sink.lock().unwrap().push(evt);
    }) {
        Ok(engine) => {
            let missing = tmp.path().join("missing.mkv");
            engine.load(missing.to_str().unwrap(), None).unwrap();
            let failure = wait_for_event(
                &events,
                Duration::from_secs(5),
                |event| matches!(event, MpvEvent::PlaybackError { message } if message.contains("mpv playback error")),
            );
            assert!(
                failure.is_some(),
                "fatal load event: {:?}",
                events.lock().unwrap()
            );
            let sidecar = tmp.path().join("external.vtt");
            std::fs::write(
                &sidecar,
                "WEBVTT\n\n00:00:00.000 --> 00:00:01.900\nExternal\n",
            )
            .unwrap();
            for (label, path, expect_subs) in [
                ("hevc", &hevc, false),
                ("av1", &av1, false),
                ("mkv", &mkv, true),
            ] {
                // The last clip reports its final position shortly after its end.
                std::thread::sleep(Duration::from_millis(300));
                events.lock().unwrap().clear();
                let subtitles = if expect_subs {
                    vec![MpvSidecar {
                        id: Some("external-vtt".into()),
                        selected: false,
                        url: sidecar.to_str().unwrap().into(),
                        title: Some("External".into()),
                        lang: Some("fr".into()),
                    }]
                } else {
                    Vec::new()
                };
                engine
                    .load_with_subtitles(
                        path.to_str().unwrap(),
                        Some(500),
                        None,
                        subtitles.clone(),
                        MpvLoadMode::Paused,
                    )
                    .unwrap_or_else(|e| panic!("{label}: load failed: {e}"));

                let dur = wait_for_event(
                    &events,
                    Duration::from_secs(10),
                    |e| matches!(e, MpvEvent::Duration { duration_ms } if *duration_ms >= 1_500),
                );
                assert!(dur.is_some(), "{label}: expected duration >= 1500ms");

                let tracks_evt = wait_for_event(
                    &events,
                    Duration::from_secs(10),
                    |e| matches!(e, MpvEvent::Tracks { tracks } if tracks.iter().any(|t| t.track_type == "video") && tracks.iter().any(|t| t.track_type == "audio")),
                );
                assert!(
                    tracks_evt.is_some(),
                    "{label}: expected video + audio tracks"
                );
                let first_position = wait_for_event(&events, Duration::from_secs(5), |event| {
                    matches!(event, MpvEvent::Position { .. })
                });
                assert!(
                    matches!(
                        first_position,
                        Some(MpvEvent::Position {
                            position_ms: 450..=900
                        })
                    ),
                    "{label}: expected to start at 500 ms, got {first_position:?}"
                );
                engine.play().unwrap();
                assert!(
                    wait_for_event(&events, Duration::from_secs(10), |event| {
                        matches!(event, MpvEvent::Position { position_ms } if *position_ms > 950)
                    })
                    .is_some(),
                    "{label}: expected playback to move on"
                );
                engine.pause().unwrap();
                if expect_subs {
                    assert!(wait_for_event(&events, Duration::from_secs(5), |event| {
                        matches!(event, MpvEvent::Tracks { tracks } if tracks.iter().any(|track| track.title.as_deref() == Some("External")))
                    }).is_some(), "missing WebVTT sidecar: {:?}", engine.tracks());
                    let tracks = engine.tracks();
                    assert_eq!(
                        tracks
                            .iter()
                            .filter(|track| track.track_type == "sub")
                            .count(),
                        2
                    );
                    let external = tracks
                        .iter()
                        .find(|track| track.title.as_deref() == Some("External"))
                        .unwrap();
                    assert!(!external.selected);
                    assert_eq!(external.sidecar_id.as_deref(), Some("external-vtt"));
                    assert!(
                        tracks
                            .iter()
                            .filter(|track| track.track_type == "sub" && track.id != external.id)
                            .all(|track| track.sidecar_id.is_none())
                    );
                    let selected = engine.set_subtitle_track(Some(external.id)).unwrap();
                    assert!(selected.iter().any(|track| track.track_type == "sub"
                        && track.id == external.id
                        && track.selected));
                    let second = tracks
                        .iter()
                        .find(|track| {
                            track.track_type == "audio" && track.lang.as_deref() == Some("jpn")
                        })
                        .unwrap();
                    let selected = engine.set_audio_track(Some(second.id)).unwrap();
                    let audio = selected
                        .iter()
                        .find(|track| track.track_type == "audio" && track.selected)
                        .unwrap();
                    assert_eq!(audio.id, second.id);
                    assert_eq!(audio.id, 2);
                    assert_eq!(audio.source_index, Some(3));
                    engine.set_rate(1.25).unwrap();
                    engine.set_volume(70.0).unwrap();
                    let embedded = tracks
                        .iter()
                        .find(|track| track.track_type == "sub" && track.sidecar_id.is_none())
                        .unwrap();
                    engine.set_subtitle_track(Some(embedded.id)).unwrap();
                    events.lock().unwrap().clear();
                    engine
                        .load_with_subtitles(
                            path.to_str().unwrap(),
                            Some(500),
                            None,
                            subtitles,
                            MpvLoadMode::Renew,
                        )
                        .unwrap();
                    assert!(wait_for_event(&events, Duration::from_secs(5), |event| {
                        matches!(event, MpvEvent::Tracks { tracks } if tracks.iter().any(|track| track.sidecar_id.is_some())
                            && tracks.iter().any(|track| track.selected && track.track_type == "audio" && track.source_index == Some(3))
                            && tracks.iter().any(|track| track.selected && track.track_type == "sub" && track.id == embedded.id))
                    }).is_some(), "renewal lost selected streams: {:?}", engine.tracks());
                    engine.set_subtitle_track(Some(external.id)).unwrap();
                }

                events.lock().unwrap().clear();
                engine.seek(1_200).expect("seek should succeed");
                assert!(
                    wait_for_event(&events, Duration::from_secs(5), |event| {
                        matches!(
                            event,
                            MpvEvent::Position {
                                position_ms: 1150..=1250
                            }
                        )
                    })
                    .is_some(),
                    "{label}: paused seek: {:?}",
                    events.lock().unwrap()
                );
                engine.play().unwrap();
                let eof = wait_for_event(&events, Duration::from_secs(15), |e| {
                    matches!(e, MpvEvent::Eof)
                });
                assert!(eof.is_some(), "{label}: expected EOF with vo=null/ao=null");
                assert_eq!(
                    events
                        .lock()
                        .unwrap()
                        .iter()
                        .filter(|event| matches!(event, MpvEvent::Eof))
                        .count(),
                    1
                );
                events.lock().unwrap().clear();
                engine.seek(0).expect("seek after EOF");
                engine.play().unwrap();
                assert!(
                    wait_for_event(&events, Duration::from_secs(5), |event| {
                        matches!(
                            event,
                            MpvEvent::Position {
                                position_ms: 100..=450
                            }
                        )
                    })
                    .is_some(),
                    "{label}: replay did not advance from zero"
                );
                if expect_subs {
                    let tracks = engine.tracks();
                    assert!(
                        tracks
                            .iter()
                            .any(|track| track.selected && track.lang.as_deref() == Some("jpn"))
                    );
                    assert!(
                        tracks
                            .iter()
                            .any(|track| track.selected
                                && track.title.as_deref() == Some("External"))
                    );
                }
                assert!(
                    wait_for_event(&events, Duration::from_secs(5), |event| matches!(
                        event,
                        MpvEvent::Eof
                    ))
                    .is_some(),
                    "{label}: replay did not finish"
                );
            }
            // Open a fresh engine as the app does between videos. Neither the
            // previous selection nor its final position should enter this test.
            engine.shutdown();
            events.lock().unwrap().clear();
            let sink = Arc::clone(&events);
            let engine = MpvEngine::open(MpvRenderTarget::Headless, move |evt| {
                sink.lock().unwrap().push(evt);
            })
            .unwrap();
            // A subtitle separates the audio streams, so file stream 3 is audio ID 2.
            engine
                .load_with_subtitles(
                    mkv.to_str().unwrap(),
                    Some(500),
                    None,
                    Vec::new(),
                    MpvLoadMode::SelectAudio {
                        index: 3,
                        paused: true,
                    },
                )
                .unwrap();
            assert!(wait_for_event(&events, Duration::from_secs(5), |event| {
                matches!(event, MpvEvent::Tracks { tracks } if tracks.iter().any(|track|
                    track.track_type == "audio" && track.selected && track.id == 2 && track.source_index == Some(3)))
            }).is_some());
            assert!(
                wait_for_event(&events, Duration::from_secs(5), |event| {
                    matches!(
                        event,
                        MpvEvent::Position {
                            position_ms: 450..=550
                        }
                    )
                })
                .is_some()
            );
            assert!(
                wait_for_event(&events, Duration::from_millis(350), |event| {
                    matches!(event, MpvEvent::Position { position_ms: 600.. })
                })
                .is_none(),
                "Selecting the saved track resumed a paused video: {:?}",
                events.lock().unwrap()
            );
            assert!(!keeps_display_on(), "a paused video kept the display on");
            engine.play().unwrap();
            assert!(
                wait_for_event(&events, Duration::from_secs(5), |event| {
                    matches!(event, MpvEvent::Position { position_ms: 700.. })
                })
                .is_some()
            );
            assert_eq!(keeps_display_on(), cfg!(target_os = "macos"));
            engine.shutdown();
            assert!(!keeps_display_on(), "a closed player kept the display on");
            eprintln!(
                "mpv_headless: real libmpv reported a missing file, played HEVC, AV1 and MKV from 500 ms to EOF, sought while paused and replayed from zero with audio and sidecar selections intact"
            );
        }
        Err(err) => {
            eprintln!("mpv_headless: libmpv did not load; real loader error: {err}");
            assert!(
                std::env::var_os("PRISM_LIBMPV_PATH").is_none(),
                "explicit libmpv must decode the fixtures"
            );
            // When libmpv is not installed on the build host, MpvEngine must surface the real OS
            // dynamic-linker error directly rather than a synthetic pre-flight gate.
            assert!(
                err.contains("Failed to load libmpv") && err.contains("libmpv"),
                "expected real libmpv loader error, got: {err}"
            );
            #[cfg(unix)]
            assert!(
                err.contains("dlopen") || err.contains("cannot open shared object"),
                "expected real dlopen/ld.so message in: {err}"
            );
        }
    }
}

#[cfg(unix)]
#[tokio::test]
async fn dynamic_ffi_mpv_engine_commands_events_and_loopback_s3_decrypt() {
    let tmp = tempfile::tempdir().unwrap();
    let shim_c = tmp.path().join("shim_mpv.c");
    let shim_lib = if cfg!(target_os = "macos") {
        tmp.path().join("libshim_mpv.dylib")
    } else {
        tmp.path().join("libshim_mpv.so")
    };

    // Minimal C ABI implementation of libmpv's client.h that connects over TCP when given an
    // http://127.0.0.1:<port>/... URL so we prove MpvEngine's dynamic dlopen FFI, property
    // observers, track switching, seek, and encrypted S3 loopback streaming end to end.
    std::fs::write(
        &shim_c,
        r#"
#include <arpa/inet.h>
#include <pthread.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <unistd.h>

typedef struct {
    int event_id;
    int error;
    uint64_t reply_userdata;
    void *data;
} mpv_event;

typedef struct {
    const char *name;
    int format;
    void *data;
} mpv_event_property;

typedef struct {
    int reason;
    int error;
} mpv_event_end_file;

typedef struct {
    pthread_mutex_t mu;
    pthread_cond_t cv;
    int shutdown;
    int loaded;
    int seeked;
    int eof_sent;
    int step;
    int paused;
    int64_t starting_id;
    int64_t aid;
    int64_t sid;
    int extra_subs;
    char sub_url[512];
    char sub_title[128];
    char sub_lang[16];
    double time_pos;
    double duration;
    int http_ok;
    mpv_event ev;
    mpv_event_property prop;
    mpv_event_end_file endf;
} shim_ctx;

static int fetch_loopback_prefix(const char *url) {
    int port = 0;
    char path[512] = {0};
    if (sscanf(url, "http://127.0.0.1:%d%511s", &port, path) != 2) return 0;
    int fd = socket(AF_INET, SOCK_STREAM, 0);
    if (fd < 0) return 0;
    struct sockaddr_in addr;
    memset(&addr, 0, sizeof(addr));
    addr.sin_family = AF_INET;
    addr.sin_port = htons((uint16_t)port);
    inet_pton(AF_INET, "127.0.0.1", &addr.sin_addr);
    if (connect(fd, (struct sockaddr *)&addr, sizeof(addr)) != 0) {
        close(fd);
        return 0;
    }
    char req[768];
    int n = snprintf(req, sizeof(req),
        "GET %s HTTP/1.1\r\nHost: 127.0.0.1:%d\r\nRange: bytes=0-63\r\nConnection: close\r\n\r\n",
        path, port);
    (void)send(fd, req, (size_t)n, 0);
    char buf[1024] = {0};
    ssize_t got = recv(fd, buf, sizeof(buf) - 1, 0);
    close(fd);
    return (got > 0 && strstr(buf, "206 Partial Content") != NULL && strstr(buf, "PRISM_MPV_MAGIC") != NULL) ? 1 : 0;
}

void *mpv_create(void) {
    shim_ctx *c = (shim_ctx *)calloc(1, sizeof(shim_ctx));
    pthread_mutex_init(&c->mu, NULL);
    pthread_cond_init(&c->cv, NULL);
    c->aid = 1;
    c->sid = 3;
    c->duration = 4.2;
    return c;
}
int mpv_initialize(void *p) { (void)p; return 0; }
void mpv_wakeup(void *p) {
    shim_ctx *c = (shim_ctx *)p;
    pthread_mutex_lock(&c->mu);
    pthread_cond_broadcast(&c->cv);
    pthread_mutex_unlock(&c->mu);
}
void mpv_terminate_destroy(void *p) {
    shim_ctx *c = (shim_ctx *)p;
    pthread_mutex_destroy(&c->mu);
    pthread_cond_destroy(&c->cv);
    free(c);
}
int mpv_set_option_string(void *p, const char *k, const char *v) { (void)p; (void)k; (void)v; return 0; }
int mpv_set_option(void *p, const char *k, int fmt, const void *v) { (void)p; (void)k; (void)fmt; (void)v; return 0; }
int mpv_observe_property(void *p, uint64_t ud, const char *n, int fmt) { (void)p; (void)ud; (void)n; (void)fmt; return 0; }
const char *mpv_error_string(int err) { return err == 0 ? "success" : "shim error"; }
void mpv_free(void *ptr) { free(ptr); }

int mpv_command(void *p, const char **args) {
    shim_ctx *c = (shim_ctx *)p;
    if (!args || !args[0]) return -1;
    pthread_mutex_lock(&c->mu);
    if (strcmp(args[0], "loadfile") == 0 && args[1]) {
        if (strncmp(args[1], "http://127.0.0.1:", 17) == 0) {
            c->http_ok = fetch_loopback_prefix(args[1]);
            if (!c->http_ok) {
                pthread_mutex_unlock(&c->mu);
                return -10;
            }
        }
        c->loaded = 1;
        c->step = -3;
        pthread_cond_broadcast(&c->cv);
    } else if (strcmp(args[0], "sub-add") == 0 && args[1]) {
        /* Like mpv: no file loaded yet, no sub-add. A "bad:" URL fails to open. */
        if (c->step < 2 || strncmp(args[1], "bad:", 4) == 0) {
            pthread_mutex_unlock(&c->mu);
            return -13;
        }
        c->extra_subs = 1;
        snprintf(c->sub_url, sizeof(c->sub_url), "%s", args[1]);
        snprintf(c->sub_title, sizeof(c->sub_title), "%s", args[3] ? args[3] : "");
        snprintf(c->sub_lang, sizeof(c->sub_lang), "%s", (args[3] && args[4]) ? args[4] : "");
    } else if (strcmp(args[0], "seek") == 0 && args[1]) {
        c->time_pos = atof(args[1]);
        c->seeked = 1;
        pthread_cond_broadcast(&c->cv);
    } else if (strcmp(args[0], "stop") == 0) {
        c->loaded = 0;
        pthread_cond_broadcast(&c->cv);
    }
    pthread_mutex_unlock(&c->mu);
    return 0;
}

int mpv_set_property_string(void *p, const char *k, const char *v) {
    shim_ctx *c = (shim_ctx *)p;
    pthread_mutex_lock(&c->mu);
    if (strcmp(k, "aid") == 0) c->aid = strcmp(v, "no") == 0 ? 0 : atoll(v);
    if (strcmp(k, "sid") == 0) c->sid = strcmp(v, "no") == 0 ? 0 : atoll(v);
    if (strcmp(k, "pause") == 0) c->paused = strcmp(v, "yes") == 0 ? 1 : 0;
    pthread_cond_broadcast(&c->cv);
    pthread_mutex_unlock(&c->mu);
    return 0;
}

int mpv_get_property(void *p, const char *k, int fmt, void *out) {
    shim_ctx *c = (shim_ctx *)p;
    if (strcmp(k, "playlist/0/id") == 0 && fmt == 4) {
        *(int64_t *)out = 42;
        return 0;
    }
    if (strcmp(k, "track-list/count") == 0 && fmt == 4) {
        *(int64_t *)out = 3 + c->extra_subs;
        return 0;
    }
    return -1;
}

static char *dup_str(const char *s) {
    size_t n = strlen(s) + 1;
    char *d = (char *)malloc(n);
    memcpy(d, s, n);
    return d;
}

char *mpv_get_property_string(void *p, const char *k) {
    shim_ctx *c = (shim_ctx *)p;
    if (strcmp(k, "track-list/count") == 0) return dup_str(c->extra_subs ? "4" : "3");
    if (c->extra_subs && strcmp(k, "track-list/3/id") == 0) return dup_str("4");
    if (c->extra_subs && strcmp(k, "track-list/3/type") == 0) return dup_str("sub");
    if (c->extra_subs && strcmp(k, "track-list/3/external-filename") == 0) return dup_str(c->sub_url);
    if (c->extra_subs && strcmp(k, "track-list/3/title") == 0) return dup_str(c->sub_title);
    if (c->extra_subs && strcmp(k, "track-list/3/lang") == 0) return dup_str(c->sub_lang);
    if (c->extra_subs && strcmp(k, "track-list/3/codec") == 0) return dup_str(strstr(c->sub_url, "format=vtt") ? "webvtt" : "subrip");
    if (c->extra_subs && strcmp(k, "track-list/3/selected") == 0) return dup_str(c->sid == 4 ? "yes" : "no");
    if (strcmp(k, "track-list/0/id") == 0) return dup_str("1");
    if (strcmp(k, "track-list/0/type") == 0) return dup_str("video");
    if (strcmp(k, "track-list/0/codec") == 0) return dup_str("hevc");
    if (strcmp(k, "track-list/0/selected") == 0) return dup_str("yes");
    if (strcmp(k, "track-list/1/id") == 0) return dup_str("2");
    if (strcmp(k, "track-list/1/type") == 0) return dup_str("audio");
    if (strcmp(k, "track-list/1/lang") == 0) return dup_str("jpn");
    if (strcmp(k, "track-list/1/codec") == 0) return dup_str("aac");
    if (strcmp(k, "track-list/1/selected") == 0) return dup_str(c->aid == 2 ? "yes" : "no");
    if (strcmp(k, "track-list/2/id") == 0) return dup_str("3");
    if (strcmp(k, "track-list/2/type") == 0) return dup_str("sub");
    if (strcmp(k, "track-list/2/lang") == 0) return dup_str("eng");
    if (strcmp(k, "track-list/2/codec") == 0) return dup_str("subrip");
    if (strcmp(k, "track-list/2/selected") == 0) return dup_str(c->sid == 3 ? "yes" : "no");
    return NULL;
}

mpv_event *mpv_wait_event(void *p, double timeout) {
    shim_ctx *c = (shim_ctx *)p;
    pthread_mutex_lock(&c->mu);
    memset(&c->ev, 0, sizeof(c->ev));
    /* The player accepted entry 42 while 41 was still opening. The event
       thread hasn't read 41's start, final position or end yet. */
    if (c->loaded && c->step <= 0) {
        switch (c->step++) {
        case -3:
        case 0:
            c->starting_id = c->step == 1 ? 42 : 41;
            c->ev.event_id = 6; /* START_FILE */
            c->ev.data = &c->starting_id;
            break;
        case -2:
            c->prop.name = "time-pos";
            c->prop.format = 5;
            c->prop.data = &c->duration;
            c->ev.event_id = 22;
            c->ev.data = &c->prop;
            break;
        case -1:
            c->endf.reason = 0;
            c->ev.event_id = 7;
            c->ev.data = &c->endf;
            break;
        }
        pthread_mutex_unlock(&c->mu);
        return &c->ev;
    }
    if (c->loaded && c->step == 1) {
        c->step = 2;
        c->ev.event_id = 8; /* FILE_LOADED */
        pthread_mutex_unlock(&c->mu);
        return &c->ev;
    }
    if (c->loaded && c->step == 2) {
        c->step = 3;
        c->prop.name = "duration";
        c->prop.format = 5;
        c->prop.data = &c->duration;
        c->ev.event_id = 22;
        c->ev.data = &c->prop;
        pthread_mutex_unlock(&c->mu);
        return &c->ev;
    }
    if (c->loaded && c->seeked) {
        c->seeked = 0;
        c->step = 4;
        c->prop.name = "time-pos";
        c->prop.format = 5;
        c->prop.data = &c->time_pos;
        c->ev.event_id = 22;
        c->ev.data = &c->prop;
        pthread_mutex_unlock(&c->mu);
        return &c->ev;
    }
    if (c->loaded && c->step == 4 && !c->eof_sent) {
        c->eof_sent = 1;
        c->endf.reason = 0;
        c->endf.error = 0;
        c->ev.event_id = 7; /* END_FILE */
        c->ev.data = &c->endf;
        pthread_mutex_unlock(&c->mu);
        return &c->ev;
    }
    pthread_mutex_unlock(&c->mu);
    usleep((useconds_t)(timeout > 0.05 ? 20000 : timeout * 1000000.0));
    return &c->ev;
}
"#,
    )
    .unwrap();

    let mut cc = Command::new("cc");
    #[cfg(target_os = "macos")]
    cc.arg("-dynamiclib");
    #[cfg(not(target_os = "macos"))]
    cc.args(["-shared", "-fPIC"]);
    let st = cc.arg(&shim_c).arg("-o").arg(&shim_lib).status().unwrap();
    assert!(st.success(), "compiling C libmpv shim must succeed");

    // Spin up an encrypted S3 Range origin + desktop LoopbackDecryptorServer so mpv loads a real
    // AES-256-GCM decrypted loopback stream URL.
    let mut plaintext = b"PRISM_MPV_MAGIC:".to_vec();
    plaintext.extend((0..32_768).map(|i| (i % 251) as u8));
    let file_key = PrismCryptFileKey::generate(PRISM_CRYPT_DEFAULT_CHUNK_SIZE).unwrap();
    let ciphertext = Arc::new(encrypt_all(&file_key, &plaintext).unwrap());

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin_addr = listener.local_addr().unwrap();
    let app = Router::new()
        .route(
            "/encrypted.mkv",
            get(
                |State(blob): State<Arc<Vec<u8>>>, headers: HeaderMap| async move {
                    if let Some(r) = headers.get(header::RANGE).and_then(|v| v.to_str().ok())
                        && let Some(spec) = r.strip_prefix("bytes=")
                        && let Some((a, b)) = spec.split_once('-')
                        && let (Ok(start), Ok(end)) = (a.parse::<usize>(), b.parse::<usize>())
                    {
                        let end = end.min(blob.len().saturating_sub(1));
                        let slice = blob[start..=end].to_vec();
                        return Response::builder()
                            .status(StatusCode::PARTIAL_CONTENT)
                            .header(
                                header::CONTENT_RANGE,
                                format!("bytes {start}-{end}/{}", blob.len()),
                            )
                            .header(header::CONTENT_LENGTH, slice.len().to_string())
                            .body(Body::from(slice))
                            .unwrap();
                    }
                    Response::builder()
                        .status(StatusCode::OK)
                        .header(header::CONTENT_LENGTH, blob.len().to_string())
                        .body(Body::from((*blob).clone()))
                        .unwrap()
                },
            ),
        )
        .with_state(Arc::clone(&ciphertext));
    let server_task = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let cache_dir = tempfile::tempdir().unwrap();
    let loopback = LoopbackDecryptorServer::start(cache_dir.path().to_path_buf())
        .await
        .unwrap();
    let loopback_url = loopback
        .register_stream(
            format!("http://{origin_addr}/encrypted.mkv"),
            S3DecryptionParamsDto {
                source_object_id: Uuid::now_v7(),
                cipher_suite: CipherSuite::Aes256GcmV1,
                chunk_size_bytes: PRISM_CRYPT_DEFAULT_CHUNK_SIZE,
                plaintext_size_bytes: plaintext.len() as u64,
                ciphertext_size_bytes: ciphertext.len() as u64,
                file_salt_b64: STANDARD.encode(file_key.salt),
                file_key_b64: STANDARD.encode(file_key.key),
            },
            "video/x-matroska".into(),
        )
        .await;

    let events: Arc<Mutex<Vec<MpvEvent>>> = Arc::new(Mutex::new(Vec::new()));
    let ev_sink = Arc::clone(&events);

    // Run blocking MpvEngine FFI work on spawn_blocking while the Tokio loopback server runs!
    let shim_path_str = shim_lib.to_string_lossy().into_owned();
    tokio::task::spawn_blocking(move || {
        let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        unsafe {
            std::env::set_var("PRISM_LIBMPV_PATH", &shim_path_str);
        }
        let engine = MpvEngine::open(MpvRenderTarget::Headless, move |evt| {
            ev_sink.lock().unwrap().push(evt);
        })
        .expect("shim libmpv should open via dlopen");

        // Two sidecars: one mpv adds once the file is loaded, one it can't open.
        engine
            .load_with_subtitles(
                &loopback_url,
                Some(500),
                None,
                vec![
                    MpvSidecar {
                        id: Some("abc".into()),
                        selected: false,
                        url: "http://127.0.0.1:9/api/v1/subtitles/abc?format=vtt&token=t".into(),
                        title: Some("English (Forced)".into()),
                        lang: Some("en".into()),
                    },
                    MpvSidecar {
                        id: Some("missing".into()),
                        selected: false,
                        url: "bad:missing.srt".into(),
                        title: Some("Broken".into()),
                        lang: None,
                    },
                ],
                MpvLoadMode::Play,
            )
            .expect("mpv load over loopback decryptor must succeed");

        assert!(
            wait_for_event(&events, Duration::from_secs(3), |e| {
                matches!(e, MpvEvent::Duration { duration_ms: 4_200 })
            })
            .is_some(),
            "expected Duration(4200)"
        );
        assert!(
            !events.lock().unwrap().iter().any(|e| matches!(
                e,
                MpvEvent::Position { .. } | MpvEvent::Eof
            )),
            "the replaced entry must not supply the new file's position or end"
        );
        assert!(
            wait_for_event(&events, Duration::from_secs(3), |e| {
                matches!(e, MpvEvent::Tracks { tracks } if tracks.len() == 4)
            })
            .is_some(),
            "expected 3 tracks plus the sidecar"
        );
        let sidecar = engine
            .tracks()
            .into_iter()
            .find(|t| t.id == 4)
            .expect("sidecar track");
        assert_eq!(sidecar.track_type, "sub");
        assert_eq!(sidecar.sidecar_id.as_deref(), Some("abc"));
        assert!(!serde_json::to_string(&sidecar).unwrap().contains("token="));
        assert_eq!(sidecar.title.as_deref(), Some("English (Forced)"));
        assert_eq!(sidecar.lang.as_deref(), Some("en"));
        assert_eq!(sidecar.codec.as_deref(), Some("webvtt"));
        assert!(!sidecar.selected, "a sidecar is added, not selected");
        assert!(
            wait_for_event(&events, Duration::from_secs(3), |e| {
                matches!(e, MpvEvent::Error { message } if message.starts_with("Broken didn't load"))
            })
            .is_some(),
            "expected the broken sidecar's own error"
        );
        let picked = engine.set_subtitle_track(Some(4)).unwrap();
        assert!(picked.iter().any(|t| t.id == 4 && t.selected));

        let updated_audio = engine.set_audio_track(Some(2)).unwrap();
        assert!(updated_audio.iter().any(|t| t.id == 2 && t.selected));
        let updated_subs = engine.set_subtitle_track(None).unwrap();
        assert!(
            updated_subs
                .iter()
                .all(|t| t.track_type != "sub" || !t.selected)
        );

        engine.set_volume(80.0).unwrap();
        engine.set_rate(1.25).unwrap();
        engine.pause().unwrap();
        engine.play().unwrap();
        engine.seek(1_750).unwrap();

        assert!(
            wait_for_event(&events, Duration::from_secs(3), |e| {
                matches!(e, MpvEvent::Position { position_ms: 1_750 })
            })
            .is_some(),
            "expected Position(1750) after seek"
        );
        assert!(
            wait_for_event(&events, Duration::from_secs(3), |e| matches!(
                e,
                MpvEvent::Eof
            ))
            .is_some(),
            "expected Eof"
        );

        engine.shutdown();
        unsafe {
            std::env::remove_var("PRISM_LIBMPV_PATH");
        }
    })
    .await
    .unwrap();

    loopback.shutdown().await;
    server_task.abort();
}
