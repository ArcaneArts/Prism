//! Runtime-loaded `libmpv` video engine for Prism Desktop.
//!
//! `libmpv` is opened via `dlopen` (`libloading::Library`) when playback starts rather than
//! linked at build time, so Prism Desktop compiles and launches whether or not `libmpv` is
//! installed on the host. No pre-flight existence checks are performed: `MpvEngine::open`
//! directly attempts `Library::new` and returns the real OS loader error on failure so the
//! web player can show it and fall back to HTML5 `<video>`.

use std::ffi::{CStr, CString, c_char, c_double, c_int, c_void};
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use libloading::Library;
use serde::{Deserialize, Serialize};

#[cfg(target_os = "macos")]
mod macos;

const MPV_FORMAT_FLAG: c_int = 3;
const MPV_FORMAT_INT64: c_int = 4;
const MPV_FORMAT_DOUBLE: c_int = 5;

const MPV_EVENT_NONE: c_int = 0;
const MPV_EVENT_SHUTDOWN: c_int = 1;
const MPV_EVENT_END_FILE: c_int = 7;
const MPV_EVENT_FILE_LOADED: c_int = 8;
const MPV_EVENT_PROPERTY_CHANGE: c_int = 22;

const MPV_END_FILE_REASON_EOF: c_int = 0;
const MPV_END_FILE_REASON_ERROR: c_int = 4;

#[cfg(target_os = "macos")]
const LC_NUMERIC: c_int = 4;
#[cfg(target_os = "linux")]
const LC_NUMERIC: c_int = 1;

#[cfg(unix)]
unsafe extern "C" {
    fn setlocale(category: c_int, locale: *const c_char) -> *mut c_char;
}

#[repr(C)]
struct MpvRawEvent {
    event_id: c_int,
    error: c_int,
    reply_userdata: u64,
    data: *mut c_void,
}

#[repr(C)]
struct MpvRawEventProperty {
    name: *const c_char,
    format: c_int,
    data: *mut c_void,
}

#[repr(C)]
struct MpvRawEventEndFile {
    reason: c_int,
    error: c_int,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MpvTrackDto {
    pub id: i64,
    pub source_index: Option<i32>,
    pub track_type: String,
    pub title: Option<String>,
    pub lang: Option<String>,
    pub codec: Option<String>,
    pub selected: bool,
}

/// A subtitle file to add next to the video (the worker's sidecar URL, token included).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MpvSidecar {
    pub url: String,
    pub title: Option<String>,
    pub lang: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum MpvEvent {
    Position { position_ms: u64 },
    Duration { duration_ms: u64 },
    Tracks { tracks: Vec<MpvTrackDto> },
    Buffering { buffering: bool },
    Paused { paused: bool },
    Eof,
    PlaybackError { message: String },
    Error { message: String },
}

pub enum MpvRenderTarget {
    /// Headless decode (`vo=null`, `ao=null`) for automated codec/container verification.
    Headless,
    #[cfg(target_os = "macos")]
    Webview(Box<tauri::WebviewWindow>),
    #[cfg(not(target_os = "macos"))]
    WindowId(i64),
}

struct MpvSymbols {
    create: unsafe extern "C" fn() -> *mut c_void,
    initialize: unsafe extern "C" fn(*mut c_void) -> c_int,
    terminate_destroy: unsafe extern "C" fn(*mut c_void),
    wakeup: unsafe extern "C" fn(*mut c_void),
    set_option_string: unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char) -> c_int,
    command: unsafe extern "C" fn(*mut c_void, *mut *const c_char) -> c_int,
    set_property_string: unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char) -> c_int,
    get_property: unsafe extern "C" fn(*mut c_void, *const c_char, c_int, *mut c_void) -> c_int,
    get_property_string: unsafe extern "C" fn(*mut c_void, *const c_char) -> *mut c_char,
    observe_property: unsafe extern "C" fn(*mut c_void, u64, *const c_char, c_int) -> c_int,
    wait_event: unsafe extern "C" fn(*mut c_void, c_double) -> *mut MpvRawEvent,
    free: unsafe extern "C" fn(*mut c_void),
    error_string: unsafe extern "C" fn(c_int) -> *const c_char,
}

struct MpvHandle {
    ctx: *mut c_void,
    syms: MpvSymbols,
    _library: Library,
}

// `mpv_handle` is documented as thread-safe in libmpv's client.h.
unsafe impl Send for MpvHandle {}
unsafe impl Sync for MpvHandle {}

impl Drop for MpvHandle {
    fn drop(&mut self) {
        unsafe { (self.syms.terminate_destroy)(self.ctx) };
    }
}

impl MpvHandle {
    fn err_msg(&self, code: c_int, context: &str) -> String {
        let detail = unsafe {
            let ptr = (self.syms.error_string)(code);
            if ptr.is_null() {
                format!("error {code}")
            } else {
                CStr::from_ptr(ptr).to_string_lossy().into_owned()
            }
        };
        format!("{context}: {detail} ({code})")
    }

    fn set_opt_str(&self, key: &str, val: &str) -> Result<(), String> {
        let k = CString::new(key).map_err(|e| e.to_string())?;
        let v = CString::new(val).map_err(|e| e.to_string())?;
        let rc = unsafe { (self.syms.set_option_string)(self.ctx, k.as_ptr(), v.as_ptr()) };
        if rc < 0 {
            Err(self.err_msg(rc, &format!("mpv_set_option_string({key})")))
        } else {
            Ok(())
        }
    }

    fn set_prop_str(&self, key: &str, val: &str) -> Result<(), String> {
        let k = CString::new(key).map_err(|e| e.to_string())?;
        let v = CString::new(val).map_err(|e| e.to_string())?;
        let rc = unsafe { (self.syms.set_property_string)(self.ctx, k.as_ptr(), v.as_ptr()) };
        if rc < 0 {
            Err(self.err_msg(rc, &format!("mpv_set_property_string({key}={val})")))
        } else {
            Ok(())
        }
    }

    fn get_prop_str(&self, key: &str) -> Option<String> {
        let k = CString::new(key).ok()?;
        unsafe {
            let raw = (self.syms.get_property_string)(self.ctx, k.as_ptr());
            if raw.is_null() {
                return None;
            }
            let text = CStr::from_ptr(raw).to_string_lossy().into_owned();
            (self.syms.free)(raw.cast::<c_void>());
            Some(text)
        }
    }

    fn get_prop_i64(&self, key: &str) -> Option<i64> {
        let k = CString::new(key).ok()?;
        let mut out: i64 = 0;
        let rc = unsafe {
            (self.syms.get_property)(
                self.ctx,
                k.as_ptr(),
                MPV_FORMAT_INT64,
                (&mut out as *mut i64).cast::<c_void>(),
            )
        };
        if rc >= 0 {
            Some(out)
        } else {
            self.get_prop_str(key).and_then(|s| s.parse::<i64>().ok())
        }
    }

    fn run_cmd(&self, args: &[&str]) -> Result<(), String> {
        let cstrings: Vec<CString> = args
            .iter()
            .map(|a| CString::new(*a).map_err(|e| e.to_string()))
            .collect::<Result<_, _>>()?;
        let mut ptrs: Vec<*const c_char> = cstrings.iter().map(|s| s.as_ptr()).collect();
        ptrs.push(ptr::null());
        let rc = unsafe { (self.syms.command)(self.ctx, ptrs.as_mut_ptr()) };
        if rc < 0 {
            Err(self.err_msg(
                rc,
                &format!("mpv_command({})", args.first().copied().unwrap_or("")),
            ))
        } else {
            Ok(())
        }
    }

    fn observe(&self, userdata: u64, name: &str, format: c_int) -> Result<(), String> {
        let n = CString::new(name).map_err(|e| e.to_string())?;
        let rc = unsafe { (self.syms.observe_property)(self.ctx, userdata, n.as_ptr(), format) };
        if rc < 0 {
            Err(self.err_msg(rc, &format!("mpv_observe_property({name})")))
        } else {
            Ok(())
        }
    }

    fn read_tracks(&self) -> Vec<MpvTrackDto> {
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
            tracks.push(MpvTrackDto {
                id,
                source_index,
                track_type,
                title,
                lang,
                codec,
                selected,
            });
        }
        tracks
    }
}

pub fn candidate_libmpv_paths() -> Vec<String> {
    if let Ok(explicit) = std::env::var("PRISM_LIBMPV_PATH")
        && !explicit.trim().is_empty()
    {
        return vec![explicit];
    }
    #[cfg(target_os = "macos")]
    {
        vec![
            "libmpv.2.dylib".into(),
            "/opt/homebrew/lib/libmpv.2.dylib".into(),
            "/usr/local/lib/libmpv.2.dylib".into(),
        ]
    }
    #[cfg(target_os = "linux")]
    {
        vec!["libmpv.so.2".into(), "libmpv.so".into()]
    }
    #[cfg(target_os = "windows")]
    {
        vec!["libmpv-2.dll".into(), "mpv-2.dll".into()]
    }
}

fn load_libmpv_library() -> Result<Library, String> {
    let candidates = candidate_libmpv_paths();
    let mut errors = Vec::with_capacity(candidates.len());
    for candidate in &candidates {
        // Attempt the real dynamic load directly without any pre-flight path check.
        match unsafe { Library::new(candidate) } {
            Ok(lib) => return Ok(lib),
            Err(err) => errors.push(format!("{candidate}: {err}")),
        }
    }
    Err(format!("Failed to load libmpv ({})", errors.join("; ")))
}

unsafe fn load_sym<T: Copy>(lib: &Library, name: &[u8]) -> Result<T, String> {
    unsafe {
        lib.get::<T>(name).map(|s| *s).map_err(|e| {
            format!(
                "missing libmpv symbol {}: {e}",
                String::from_utf8_lossy(name)
            )
        })
    }
}

pub struct MpvEngine {
    #[cfg(target_os = "macos")]
    _renderer: Option<macos::Renderer>,
    handle: Arc<MpvHandle>,
    stopping: Arc<AtomicBool>,
    /// Sidecars for the file being loaded; `sub-add` needs the file loaded first.
    sidecars: Arc<Mutex<Vec<MpvSidecar>>>,
    event_thread: Option<JoinHandle<()>>,
}

impl MpvEngine {
    pub fn open<F>(target: MpvRenderTarget, on_event: F) -> Result<Self, String>
    where
        F: Fn(MpvEvent) + Send + Sync + 'static,
    {
        let lib = load_libmpv_library()?;
        let syms = unsafe {
            MpvSymbols {
                create: load_sym(&lib, b"mpv_create\0")?,
                initialize: load_sym(&lib, b"mpv_initialize\0")?,
                terminate_destroy: load_sym(&lib, b"mpv_terminate_destroy\0")?,
                wakeup: load_sym(&lib, b"mpv_wakeup\0")?,
                set_option_string: load_sym(&lib, b"mpv_set_option_string\0")?,
                command: load_sym(&lib, b"mpv_command\0")?,
                set_property_string: load_sym(&lib, b"mpv_set_property_string\0")?,
                get_property: load_sym(&lib, b"mpv_get_property\0")?,
                get_property_string: load_sym(&lib, b"mpv_get_property_string\0")?,
                observe_property: load_sym(&lib, b"mpv_observe_property\0")?,
                wait_event: load_sym(&lib, b"mpv_wait_event\0")?,
                free: load_sym(&lib, b"mpv_free\0")?,
                error_string: load_sym(&lib, b"mpv_error_string\0")?,
            }
        };

        // libmpv refuses `mpv_create()` unless `LC_NUMERIC` is `"C"`.
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        unsafe {
            setlocale(LC_NUMERIC, c"C".as_ptr());
        }

        let ctx = unsafe { (syms.create)() };
        if ctx.is_null() {
            return Err("mpv_create returned null".into());
        }

        let handle = Arc::new(MpvHandle {
            ctx,
            syms,
            _library: lib,
        });

        {
            let _ = handle.set_opt_str("config", "no");
            let _ = handle.set_opt_str("terminal", "no");
            let _ = handle.set_opt_str("osc", "no");
            let _ = handle.set_opt_str("input-default-bindings", "no");
            let _ = handle.set_opt_str("input-vo-keyboard", "no");
            let _ = handle.set_opt_str("idle", "yes");
            handle.set_opt_str("keep-open", "yes")?;
            handle.set_opt_str("demuxer-lavf-o", "live_start_index=0")?;
            match &target {
                MpvRenderTarget::Headless => {
                    handle.set_opt_str("vo", "null")?;
                    handle.set_opt_str("ao", "null")?;
                }
                #[cfg(target_os = "macos")]
                MpvRenderTarget::Webview(_) => {
                    handle.set_opt_str("vo", "libmpv")?;
                    let _ = handle.set_opt_str("hwdec", "auto-safe");
                }
                #[cfg(not(target_os = "macos"))]
                MpvRenderTarget::WindowId(wid) => {
                    handle.set_opt_str("wid", &wid.to_string())?;
                    let _ = handle.set_opt_str("hwdec", "auto-safe");
                }
            }
            let rc = unsafe { (handle.syms.initialize)(handle.ctx) };
            if rc < 0 {
                return Err(handle.err_msg(rc, "mpv_initialize"));
            }
            handle.observe(1, "time-pos", MPV_FORMAT_DOUBLE)?;
            handle.observe(2, "duration", MPV_FORMAT_DOUBLE)?;
            handle.observe(3, "paused-for-cache", MPV_FORMAT_FLAG)?;
            handle.observe(4, "pause", MPV_FORMAT_FLAG)?;
            handle.observe(5, "track-list/count", MPV_FORMAT_INT64)?;
            handle.observe(6, "eof-reached", MPV_FORMAT_FLAG)?;
        }

        let stopping = Arc::new(AtomicBool::new(false));
        let sidecars = Arc::new(Mutex::new(Vec::new()));
        let pump_handle = Arc::clone(&handle);
        let pump_stopping = Arc::clone(&stopping);
        let pump_sidecars = Arc::clone(&sidecars);
        let callback: Arc<dyn Fn(MpvEvent) + Send + Sync> = Arc::new(on_event);
        #[cfg(target_os = "macos")]
        let renderer = match target {
            MpvRenderTarget::Headless => None,
            MpvRenderTarget::Webview(window) => Some(macos::Renderer::start(
                &window,
                handle.clone(),
                callback.clone(),
            )?),
        };
        #[cfg(target_os = "macos")]
        let picture = renderer.as_ref().map(macos::Renderer::picture);
        let join = std::thread::Builder::new()
            .name("prism-mpv-events".into())
            .spawn(move || {
                event_loop(
                    pump_handle,
                    pump_stopping,
                    pump_sidecars,
                    callback,
                    #[cfg(target_os = "macos")]
                    picture,
                )
            })
            .map_err(|e| format!("failed to spawn mpv event thread: {e}"))?;

        Ok(Self {
            #[cfg(target_os = "macos")]
            _renderer: renderer,
            handle,
            stopping,
            sidecars,
            event_thread: Some(join),
        })
    }

    pub fn load(&self, url: &str, start_position_ms: Option<u64>) -> Result<(), String> {
        self.load_with_subtitles(url, start_position_ms, Vec::new())
    }

    /// Loads `url` and, once mpv has opened it, adds each sidecar as a subtitle track (not
    /// selected). A sidecar mpv can't read is reported as an `Error` event; playback goes on.
    pub fn load_with_subtitles(
        &self,
        url: &str,
        start_position_ms: Option<u64>,
        subtitles: Vec<MpvSidecar>,
    ) -> Result<(), String> {
        if let Ok(mut pending) = self.sidecars.lock() {
            *pending = subtitles;
        }
        if let Some(ms) = start_position_ms
            && ms > 0
        {
            let secs = format!("{:.3}", (ms as f64) / 1000.0);
            let _ = self.handle.set_prop_str("start", &secs);
        } else {
            let _ = self.handle.set_prop_str("start", "none");
        }
        self.handle.run_cmd(&["loadfile", url, "replace"])?;
        let _ = self.handle.set_prop_str("pause", "no");
        Ok(())
    }

    pub fn play(&self) -> Result<(), String> {
        self.handle.set_prop_str("pause", "no")
    }

    pub fn pause(&self) -> Result<(), String> {
        self.handle.set_prop_str("pause", "yes")
    }

    pub fn seek(&self, position_ms: u64) -> Result<(), String> {
        let secs = format!("{:.3}", (position_ms as f64) / 1000.0);
        self.handle.run_cmd(&["seek", &secs, "absolute+exact"])
    }

    pub fn set_audio_track(&self, track_id: Option<i64>) -> Result<Vec<MpvTrackDto>, String> {
        let val = track_id
            .map(|id| id.to_string())
            .unwrap_or_else(|| "no".into());
        self.handle.set_prop_str("aid", &val)?;
        Ok(self.handle.read_tracks())
    }

    pub fn set_subtitle_track(&self, track_id: Option<i64>) -> Result<Vec<MpvTrackDto>, String> {
        let val = track_id
            .map(|id| id.to_string())
            .unwrap_or_else(|| "no".into());
        self.handle.set_prop_str("sid", &val)?;
        Ok(self.handle.read_tracks())
    }

    pub fn set_volume(&self, volume_0_to_100: f64) -> Result<(), String> {
        let clamped = volume_0_to_100.clamp(0.0, 100.0);
        self.handle.set_prop_str("volume", &format!("{clamped:.1}"))
    }

    pub fn set_rate(&self, rate: f64) -> Result<(), String> {
        let clamped = rate.clamp(0.25, 4.0);
        self.handle.set_prop_str("speed", &format!("{clamped:.2}"))
    }

    pub fn stop(&self) -> Result<(), String> {
        self.handle.run_cmd(&["stop"])
    }

    pub fn tracks(&self) -> Vec<MpvTrackDto> {
        self.handle.read_tracks()
    }

    pub fn shutdown(self) {
        drop(self);
    }
}

impl Drop for MpvEngine {
    fn drop(&mut self) {
        self.stopping.store(true, Ordering::SeqCst);
        unsafe { (self.handle.syms.wakeup)(self.handle.ctx) };
        if let Some(join) = self.event_thread.take() {
            let _ = join.join();
        }
    }
}

fn add_sidecars(handle: &MpvHandle, sidecars: &[MpvSidecar], callback: &dyn Fn(MpvEvent)) {
    for sub in sidecars {
        let title = sub.title.as_deref().unwrap_or("");
        let lang = sub.lang.as_deref().unwrap_or("");
        if let Err(err) = handle.run_cmd(&["sub-add", &sub.url, "auto", title, lang]) {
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
}

fn event_loop(
    handle: Arc<MpvHandle>,
    stopping: Arc<AtomicBool>,
    sidecars: Arc<Mutex<Vec<MpvSidecar>>>,
    callback: Arc<dyn Fn(MpvEvent) + Send + Sync>,
    #[cfg(target_os = "macos")] picture: Option<macos::Picture>,
) {
    let mut last_pos_emit: Option<Instant> = None;
    let mut last_pos_ms: u64 = u64::MAX;
    let mut ended = false;

    while !stopping.load(Ordering::SeqCst) {
        let ev_ptr = unsafe { (handle.syms.wait_event)(handle.ctx, 0.25) };
        if ev_ptr.is_null() {
            continue;
        }
        let ev = unsafe { &*ev_ptr };
        match ev.event_id {
            MPV_EVENT_NONE => continue,
            MPV_EVENT_SHUTDOWN => break,
            #[cfg(target_os = "macos")]
            macos::MPV_EVENT_VIDEO_RECONFIG => {
                if let Some(picture) = &picture {
                    picture.resize(&handle);
                }
            }
            MPV_EVENT_FILE_LOADED => {
                ended = false;
                last_pos_emit = None;
                let pending = sidecars
                    .lock()
                    .map(|mut s| std::mem::take(&mut *s))
                    .unwrap_or_default();
                add_sidecars(&handle, &pending, callback.as_ref());
                callback(MpvEvent::Tracks {
                    tracks: handle.read_tracks(),
                });
            }
            MPV_EVENT_END_FILE => {
                if !ev.data.is_null() {
                    let end = unsafe { &*(ev.data.cast::<MpvRawEventEndFile>()) };
                    if end.reason == MPV_END_FILE_REASON_EOF && !ended {
                        ended = true;
                        callback(MpvEvent::Eof);
                    } else if end.reason == MPV_END_FILE_REASON_ERROR {
                        callback(MpvEvent::PlaybackError {
                            message: handle.err_msg(end.error, "mpv playback error"),
                        });
                    }
                }
            }
            MPV_EVENT_PROPERTY_CHANGE => {
                if ev.data.is_null() {
                    continue;
                }
                let prop = unsafe { &*(ev.data.cast::<MpvRawEventProperty>()) };
                if prop.name.is_null() {
                    continue;
                }
                let name = unsafe { CStr::from_ptr(prop.name).to_string_lossy() };
                match name.as_ref() {
                    "eof-reached" if prop.format == MPV_FORMAT_FLAG && !prop.data.is_null() => {
                        let reached = unsafe { *prop.data.cast::<c_int>() } != 0;
                        if reached && !ended {
                            callback(MpvEvent::Eof);
                        }
                        ended = reached;
                    }
                    "time-pos" if prop.format == MPV_FORMAT_DOUBLE && !prop.data.is_null() => {
                        let secs = unsafe { *(prop.data.cast::<c_double>()) };
                        if secs.is_finite() && secs >= 0.0 {
                            let ms = (secs * 1000.0).round() as u64;
                            let due = last_pos_emit
                                .is_none_or(|t| t.elapsed() >= Duration::from_millis(80))
                                || ms.abs_diff(last_pos_ms) >= 250;
                            if due {
                                last_pos_emit = Some(Instant::now());
                                last_pos_ms = ms;
                                callback(MpvEvent::Position { position_ms: ms });
                            }
                        }
                    }
                    "duration" if prop.format == MPV_FORMAT_DOUBLE && !prop.data.is_null() => {
                        let secs = unsafe { *(prop.data.cast::<c_double>()) };
                        if secs.is_finite() && secs > 0.0 {
                            callback(MpvEvent::Duration {
                                duration_ms: (secs * 1000.0).round() as u64,
                            });
                        }
                    }
                    "paused-for-cache"
                        if prop.format == MPV_FORMAT_FLAG && !prop.data.is_null() =>
                    {
                        let flag = unsafe { *(prop.data.cast::<c_int>()) } != 0;
                        callback(MpvEvent::Buffering { buffering: flag });
                    }
                    "pause" if prop.format == MPV_FORMAT_FLAG && !prop.data.is_null() => {
                        let flag = unsafe { *(prop.data.cast::<c_int>()) } != 0;
                        callback(MpvEvent::Paused { paused: flag });
                    }
                    "track-list/count" => {
                        callback(MpvEvent::Tracks {
                            tracks: handle.read_tracks(),
                        });
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
}
