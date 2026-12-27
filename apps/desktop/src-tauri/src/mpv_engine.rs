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

use crate::awake::{Awake, Keep};

#[cfg(target_os = "macos")]
mod macos;
mod tracks;

pub use tracks::{MpvLoadMode, MpvSidecar, MpvTrackDto};

const MPV_FORMAT_FLAG: c_int = 3;
const MPV_FORMAT_INT64: c_int = 4;
const MPV_FORMAT_DOUBLE: c_int = 5;

const MPV_EVENT_NONE: c_int = 0;
const MPV_EVENT_SHUTDOWN: c_int = 1;
const MPV_EVENT_START_FILE: c_int = 6;
const MPV_EVENT_END_FILE: c_int = 7;
const MPV_EVENT_FILE_LOADED: c_int = 8;
const MPV_EVENT_PLAYBACK_RESTART: c_int = 21;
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
struct MpvRawEventStartFile {
    playlist_entry_id: i64,
}

#[repr(C)]
struct MpvRawEventEndFile {
    reason: c_int,
    error: c_int,
}

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
struct DemuxerCache {
    cache_end: Option<f64>,
    seekable_ranges: Vec<SeekableRange>,
}

impl DemuxerCache {
    fn contains(&self, target: f64) -> bool {
        if self.seekable_ranges.is_empty() {
            return self.cache_end.is_none_or(|end| target <= end);
        }
        self.seekable_ranges
            .iter()
            .any(|range| (range.start..=range.end).contains(&target))
    }
}

#[derive(Deserialize)]
struct SeekableRange {
    start: f64,
    end: f64,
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
    file_tracks: Mutex<Arc<tracks::FileTracks>>,
    /// Until START_FILE for this playlist entry, queued file events belong to an older load.
    pending_entry: Mutex<Option<i64>>,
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
    fn demuxer_cache(&self) -> Option<DemuxerCache> {
        serde_json::from_str(&self.get_prop_str("demuxer-cache-state")?).ok()
    }

    fn finish_preroll(&self) -> Result<(), String> {
        if self.get_prop_str("demuxer-cache-wait").as_deref() == Some("yes") {
            self.set_prop_str("demuxer-cache-wait", "no")?;
            self.set_prop_str("hr-seek-demuxer-offset", "0")?;
            if let Some(seconds) = self.get_prop_str("option-info/cache-secs/default-value") {
                self.set_prop_str("cache-secs", &seconds)?;
            }
        }
        Ok(())
    }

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
            file_tracks: Mutex::default(),
            pending_entry: Mutex::default(),
            _library: lib,
        });

        {
            let _ = handle.set_opt_str("config", "no");
            let _ = handle.set_opt_str("terminal", "no");
            let _ = handle.set_opt_str("osc", "no");
            let _ = handle.set_opt_str("input-default-bindings", "no");
            let _ = handle.set_opt_str("input-vo-keyboard", "no");
            let _ = handle.set_opt_str("idle", "yes");
            // Give local files the same seekable packet cache as network streams.
            // Otherwise a subtitle refresh can discard the keyframe of a concurrent seek.
            handle.set_opt_str("demuxer-seekable-cache", "yes")?;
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
        let pump_handle = Arc::clone(&handle);
        let pump_stopping = Arc::clone(&stopping);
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
            event_thread: Some(join),
        })
    }

    pub fn load(&self, url: &str, start_position_ms: Option<u64>) -> Result<(), String> {
        self.load_with_subtitles(url, start_position_ms, None, Vec::new(), MpvLoadMode::Play)
    }

    pub fn load_with_subtitles(
        &self,
        url: &str,
        start_position_ms: Option<u64>,
        stream_start_ms: Option<u64>,
        subtitles: Vec<MpvSidecar>,
        mode: MpvLoadMode,
    ) -> Result<(), String> {
        // Keep the event thread from consuming START_FILE before we know which entry
        // loadfile selected. IDs distinguish even two opens of the same URL.
        let mut pending = self.handle.pending_entry.lock().unwrap();
        self.handle
            .prepare_tracks(stream_start_ms, subtitles, mode)?;
        self.handle.finish_preroll()?;
        let hls = stream_start_ms.is_some();
        self.handle
            .set_prop_str("cache", if hls { "yes" } else { "auto" })?;
        if let Some(ms) = start_position_ms
            && ms > 0
        {
            let secs = format!("{:.3}", (ms as f64) / 1000.0);
            if hls {
                self.handle.set_prop_str("demuxer-cache-wait", "yes")?;
                self.handle.set_prop_str("cache-secs", "30")?;
                self.handle.set_prop_str("hr-seek-demuxer-offset", &secs)?;
            }
            self.handle.set_prop_str("start", &secs)?;
        } else {
            self.handle.set_prop_str("start", "none")?;
        }
        self.handle.run_cmd(&["loadfile", url, "replace"])?;
        *pending = self.handle.get_prop_i64("playlist/0/id");
        Ok(())
    }

    pub fn play(&self) -> Result<(), String> {
        self.handle.set_prop_str("pause", "no")
    }

    pub fn pause(&self) -> Result<(), String> {
        self.handle.set_prop_str("pause", "yes")
    }

    pub fn seek(&self, position_ms: u64) -> Result<(), String> {
        let target = position_ms as f64 / 1000.0;
        if self.handle.is_hls()
            && let Some(cache) = self.handle.demuxer_cache()
            && !cache.contains(target)
        {
            return Err("Position outside mpv's seekable HLS ranges".into());
        }
        self.handle
            .run_cmd(&["seek", &format!("{target:.3}"), "absolute+exact"])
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
        let tracks = self.handle.read_tracks();
        // A paused frame can outlive the demuxer's asynchronous track switch.
        // Decode it again at the same timestamp with the embedded bitmap selected.
        if track_id.is_some()
            && tracks.iter().any(|track| {
                track.track_type == "sub"
                    && track.selected
                    && track.sidecar_id.is_none()
                    && matches!(
                        track.codec.as_deref(),
                        Some("hdmv_pgs_subtitle" | "dvd_subtitle" | "dvb_subtitle")
                    )
            })
            && self.handle.get_prop_str("pause").as_deref() == Some("yes")
        {
            self.handle.run_cmd(&["seek", "0", "relative+exact"])?;
        }
        Ok(tracks)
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

fn event_loop(
    handle: Arc<MpvHandle>,
    stopping: Arc<AtomicBool>,
    callback: Arc<dyn Fn(MpvEvent) + Send + Sync>,
    #[cfg(target_os = "macos")] picture: Option<macos::Picture>,
) {
    let mut last_pos_emit: Option<Instant> = None;
    let mut last_pos_ms: u64 = u64::MAX;
    let mut ended = false;
    let mut paused = false;
    let mut waiting_for_keyframe = false;
    let mut loaded = false;
    // libmpv leaves the display to whoever draws its picture.
    let mut awake: Option<Awake> = None;

    while !stopping.load(Ordering::SeqCst) {
        let timeout = if waiting_for_keyframe { 0.05 } else { 0.25 };
        let ev_ptr = unsafe { (handle.syms.wait_event)(handle.ctx, timeout) };
        if ev_ptr.is_null() {
            continue;
        }
        let ev = unsafe { &*ev_ptr };
        if ev.event_id == MPV_EVENT_SHUTDOWN {
            break;
        }
        let replacing = {
            let mut pending = handle.pending_entry.lock().unwrap();
            if ev.event_id == MPV_EVENT_START_FILE && !ev.data.is_null() {
                // libmpv 2 supplies the playlist entry ID with each START_FILE.
                let start = unsafe { &*ev.data.cast::<MpvRawEventStartFile>() };
                if *pending == Some(start.playlist_entry_id) {
                    *pending = None;
                    loaded = false;
                    waiting_for_keyframe = false;
                }
            }
            pending.is_some()
        };
        // Pause belongs to the player, so it can change even before the new file starts.
        if replacing && ev.event_id != MPV_EVENT_PROPERTY_CHANGE {
            continue;
        }
        if ev.event_id == MPV_EVENT_FILE_LOADED {
            waiting_for_keyframe =
                handle.get_prop_str("demuxer-cache-wait").as_deref() == Some("yes");
        }
        if waiting_for_keyframe
            && !replacing
            && (handle.get_prop_str("duration").is_none()
                || handle
                    .demuxer_cache()
                    .is_none_or(|cache| !cache.seekable_ranges.is_empty()))
        {
            waiting_for_keyframe = false;
            if let Err(message) = handle.set_prop_str("cache-secs", "1") {
                callback(MpvEvent::Error { message });
            }
        }
        match ev.event_id {
            MPV_EVENT_NONE => continue,
            #[cfg(target_os = "macos")]
            macos::MPV_EVENT_VIDEO_RECONFIG => {
                if let Some(picture) = &picture {
                    picture.resize(&handle);
                }
            }
            MPV_EVENT_FILE_LOADED => {
                loaded = true;
                ended = false;
                last_pos_emit = None;
                handle.restore_tracks(callback.as_ref());
                callback(MpvEvent::Tracks {
                    tracks: handle.read_tracks(),
                });
            }
            MPV_EVENT_PLAYBACK_RESTART => {
                waiting_for_keyframe = false;
                if let Err(message) = handle.finish_preroll() {
                    callback(MpvEvent::Error { message });
                }
            }
            MPV_EVENT_END_FILE => {
                loaded = false;
                waiting_for_keyframe = false;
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
                if replacing && name != "pause" {
                    continue;
                }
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
                            let due = paused
                                || last_pos_emit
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
                        paused = unsafe { *(prop.data.cast::<c_int>()) } != 0;
                        callback(MpvEvent::Paused { paused });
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
        let playing = loaded && !paused && !ended;
        if playing != awake.is_some() {
            awake = playing
                .then(|| Awake::hold(Keep::Display, "Prism is playing a video"))
                .flatten();
        }
    }
}
