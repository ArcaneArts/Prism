pub mod daemon;
pub mod loopback_decrypt;
pub mod media_controls;
pub mod mpv_engine;

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

use daemon::{DesktopDaemonStatus, DesktopWorkerDaemon};
use loopback_decrypt::LoopbackDecryptorServer;
use media_controls::OsMediaControls;
use mpv_engine::{MpvEngine, MpvEvent, MpvRenderTarget, MpvSidecar, MpvTrackDto};
use prism_protocol::S3DecryptionParamsDto;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, RunEvent, State, WindowEvent, Wry};
use tauri_plugin_autostart::{MacosLauncher, ManagerExt};
use tauri_plugin_dialog::DialogExt;
use tokio::sync::Mutex;
use tracing::info;

pub struct DesktopMpvState {
    pub engine: Option<MpvEngine>,
    #[cfg(target_os = "macos")]
    pub macos_host_view: Option<usize>,
}

pub struct DesktopAppState {
    pub worker_daemon: Arc<Mutex<Option<DesktopWorkerDaemon>>>,
    /// Where the worker keeps its data (and embedded PostgreSQL); reused by Restart Worker.
    pub worker_dir: PathBuf,
    pub bind_addr: SocketAddr,
    pub loopback: Arc<Mutex<Option<LoopbackDecryptorServer>>>,
    pub media_controls: Arc<std::sync::Mutex<OsMediaControls>>,
    pub mpv: Arc<std::sync::Mutex<DesktopMpvState>>,
    pub worker_url: Arc<std::sync::RwLock<String>>,
    pub loopback_url: Arc<std::sync::RwLock<String>>,
}

#[tauri::command]
async fn get_desktop_status(
    app: tauri::AppHandle,
    state: State<'_, DesktopAppState>,
) -> Result<DesktopDaemonStatus, String> {
    Ok(desktop_status(&app, &state).await)
}

async fn desktop_status(app: &AppHandle, state: &DesktopAppState) -> DesktopDaemonStatus {
    let worker_url = state
        .worker_url
        .read()
        .map(|s| s.clone())
        .unwrap_or_default();
    let loopback_url = state
        .loopback_url
        .read()
        .map(|s| s.clone())
        .unwrap_or_default();
    let daemon_guard = state.worker_daemon.lock().await;
    let (worker_running, jobs_paused, jobs) = match daemon_guard.as_ref() {
        Some(d) => (true, d.is_jobs_paused(), d.job_summary().await),
        None => (false, false, None),
    };
    DesktopDaemonStatus {
        worker_running,
        worker_url,
        loopback_url,
        jobs_paused,
        autostart_enabled: app.autolaunch().is_enabled().unwrap_or(false),
        data_dir: state.worker_dir.display().to_string(),
        jobs,
    }
}

#[tauri::command]
async fn rescan_all_sources(state: State<'_, DesktopAppState>) -> Result<usize, String> {
    let guard = state.worker_daemon.lock().await;
    let Some(d) = guard.as_ref() else {
        return Err("the worker is not running".into());
    };
    d.rescan_all_sources().await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn restart_worker(state: State<'_, DesktopAppState>) -> Result<String, String> {
    restart_worker_daemon(&state)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn open_worker_data_folder(state: State<'_, DesktopAppState>) -> Result<(), String> {
    open_in_file_manager(&state.worker_dir).map_err(|e| e.to_string())
}

/// Stops the embedded worker (and its PostgreSQL) and starts it again on the same data folder
/// and address. Job pausing carries over.
async fn restart_worker_daemon(state: &DesktopAppState) -> anyhow::Result<String> {
    let mut guard = state.worker_daemon.lock().await;
    let paused = guard.as_ref().is_some_and(|d| d.is_jobs_paused());
    if let Some(d) = guard.take() {
        d.shutdown().await;
    }
    let d = DesktopWorkerDaemon::start(state.worker_dir.clone(), state.bind_addr).await?;
    d.set_jobs_paused(paused);
    let url = d.worker_url();
    if let Ok(mut w) = state.worker_url.write() {
        *w = url.clone();
    }
    *guard = Some(d);
    info!(%url, "worker restarted");
    Ok(url)
}

fn open_in_file_manager(path: &std::path::Path) -> std::io::Result<()> {
    let opener = if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(target_os = "windows") {
        "explorer"
    } else {
        "xdg-open"
    };
    std::process::Command::new(opener)
        .arg(path)
        .spawn()
        .map(|_| ())
}

#[tauri::command]
async fn register_encrypted_stream(
    state: State<'_, DesktopAppState>,
    presigned_url: String,
    decryption: S3DecryptionParamsDto,
    content_type: String,
) -> Result<String, String> {
    let guard = state.loopback.lock().await;
    let Some(server) = guard.as_ref() else {
        return Err("loopback decryptor server is not running".into());
    };
    Ok(server
        .register_stream(presigned_url, decryption, content_type)
        .await)
}

#[tauri::command]
async fn download_offline_decrypted(
    state: State<'_, DesktopAppState>,
    presigned_url: String,
    decryption: S3DecryptionParamsDto,
) -> Result<String, String> {
    let guard = state.loopback.lock().await;
    let Some(server) = guard.as_ref() else {
        return Err("loopback decryptor server is not running".into());
    };
    let path = server
        .download_offline_decrypted(&presigned_url, &decryption)
        .await
        .map_err(|e| e.to_string())?;
    Ok(path.to_string_lossy().to_string())
}

#[tauri::command]
async fn remove_offline_copy(
    state: State<'_, DesktopAppState>,
    source_object_id: uuid::Uuid,
) -> Result<(), String> {
    let guard = state.loopback.lock().await;
    let Some(server) = guard.as_ref() else {
        return Err("loopback decryptor server is not running".into());
    };
    server
        .remove_offline_copy(source_object_id)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn pick_local_folder(app: tauri::AppHandle) -> Result<Option<String>, String> {
    let picked = app.dialog().file().blocking_pick_folder();
    Ok(picked.map(|p| p.to_string()))
}

#[tauri::command]
async fn toggle_autostart(app: tauri::AppHandle, enabled: bool) -> Result<bool, String> {
    let mgr = app.autolaunch();
    if enabled {
        mgr.enable().map_err(|e| e.to_string())?;
    } else {
        mgr.disable().map_err(|e| e.to_string())?;
    }
    Ok(mgr.is_enabled().unwrap_or(enabled))
}

#[tauri::command]
async fn toggle_jobs_paused(
    app: tauri::AppHandle,
    state: State<'_, DesktopAppState>,
    paused: bool,
) -> Result<bool, String> {
    let result = match state.worker_daemon.lock().await.as_ref() {
        Some(d) => d.set_jobs_paused(paused),
        None => false,
    };
    refresh_tray(&app).await;
    Ok(result)
}

#[tauri::command]
async fn update_now_playing(
    state: State<'_, DesktopAppState>,
    title: String,
    artist: Option<String>,
    playing: bool,
) -> Result<(), String> {
    if let Ok(mut mc) = state.media_controls.lock() {
        mc.set_now_playing(&title, artist.as_deref(), playing);
    }
    Ok(())
}

fn emit_mpv_event(app: &AppHandle, event: &MpvEvent) {
    let _ = app.emit("prism:mpv-event", event);
    if let Some(w) = app.get_webview_window("main")
        && let Ok(json) = serde_json::to_string(event)
    {
        let _ = w.eval(format!(
            "window.dispatchEvent(new CustomEvent('prism:mpv-event', {{ detail: {json} }}))"
        ));
    }
}

/// Ensures a native video surface exists under the WebView (on macOS: a dedicated child `NSView`
/// ordered below `WKWebView` with WebView background drawing disabled while active) and returns
/// the native window/view identifier for `libmpv`'s `wid` option.
fn prepare_mpv_render_target(app: &AppHandle, mpv_state: &mut DesktopMpvState) -> MpvRenderTarget {
    let Some(win) = app.get_webview_window("main") else {
        return MpvRenderTarget::Headless;
    };

    #[cfg(target_os = "macos")]
    {
        if let Some(existing) = mpv_state.macos_host_view {
            set_macos_mpv_surface_visible(&win, existing, true);
            return MpvRenderTarget::WindowId(existing as i64);
        }
        if let Ok(handle) = win.window_handle()
            && let RawWindowHandle::AppKit(appkit) = handle.as_raw()
        {
            let webview_addr = appkit.ns_view.as_ptr() as usize;
            let (tx, rx) = std::sync::mpsc::sync_channel::<Option<usize>>(1);
            let _ = win.run_on_main_thread(move || {
                let created = unsafe { attach_macos_mpv_subview(webview_addr) };
                let _ = tx.send(created);
            });
            if let Ok(Some(host_addr)) = rx.recv_timeout(std::time::Duration::from_secs(2)) {
                mpv_state.macos_host_view = Some(host_addr);
                return MpvRenderTarget::WindowId(host_addr as i64);
            }
        }
        MpvRenderTarget::Headless
    }

    #[cfg(not(target_os = "macos"))]
    {
        let _ = mpv_state;
        if let Ok(handle) = win.window_handle() {
            match handle.as_raw() {
                RawWindowHandle::Win32(h) => return MpvRenderTarget::WindowId(h.hwnd.get() as i64),
                RawWindowHandle::Xlib(h) => return MpvRenderTarget::WindowId(h.window as i64),
                RawWindowHandle::Xcb(h) => return MpvRenderTarget::WindowId(h.window.get() as i64),
                _ => {}
            }
        }
        MpvRenderTarget::Headless
    }
}

#[cfg(target_os = "macos")]
unsafe fn attach_macos_mpv_subview(webview_addr: usize) -> Option<usize> {
    use objc2_app_kit::{NSAutoresizingMaskOptions, NSView, NSWindowOrderingMode};
    use objc2_foundation::{NSNumber, NSObjectNSKeyValueCoding, NSString};

    let webview = unsafe { (webview_addr as *mut NSView).as_ref()? };
    let container = unsafe { webview.superview()? };
    let frame = container.bounds();
    let mtm = objc2::MainThreadMarker::new()?;
    let host = NSView::initWithFrame(mtm.alloc::<NSView>(), frame);
    host.setAutoresizingMask(
        NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable,
    );
    unsafe {
        container.addSubview_positioned_relativeTo(
            &host,
            NSWindowOrderingMode::Below,
            Some(webview),
        );
        let key = NSString::from_str("drawsBackground");
        let no = NSNumber::new_bool(false);
        webview.setValue_forKey(Some(&no), &key);
    }
    let ptr = objc2::rc::Retained::into_raw(host) as usize;
    Some(ptr)
}

#[cfg(target_os = "macos")]
fn set_macos_mpv_surface_visible(win: &tauri::WebviewWindow, host_addr: usize, active: bool) {
    use objc2_app_kit::NSView;
    use objc2_foundation::{NSNumber, NSObjectNSKeyValueCoding, NSString};

    let webview_addr = win
        .window_handle()
        .ok()
        .and_then(|h| match h.as_raw() {
            RawWindowHandle::AppKit(a) => Some(a.ns_view.as_ptr() as usize),
            _ => None,
        })
        .unwrap_or(0);

    let _ = win.run_on_main_thread(move || unsafe {
        if let Some(host) = (host_addr as *mut NSView).as_ref() {
            host.setHidden(!active);
        }
        if let Some(webview) = (webview_addr as *mut NSView).as_ref() {
            let key = NSString::from_str("drawsBackground");
            let draws = NSNumber::new_bool(!active);
            webview.setValue_forKey(Some(&draws), &key);
        }
    });
}

#[tauri::command]
async fn mpv_load(
    app: tauri::AppHandle,
    state: State<'_, DesktopAppState>,
    url: String,
    start_position_ms: Option<u64>,
    subtitles: Option<Vec<MpvSidecar>>,
) -> Result<(), String> {
    let mut guard = state
        .mpv
        .lock()
        .map_err(|_| "mpv state poisoned".to_string())?;
    if guard.engine.is_none() {
        // Open libmpv first so we do not alter WebView opacity if dlopen fails.
        let target = prepare_mpv_render_target(&app, &mut guard);
        let emitter_app = app.clone();
        match MpvEngine::open(target, move |evt| emit_mpv_event(&emitter_app, &evt)) {
            Ok(engine) => {
                guard.engine = Some(engine);
            }
            Err(err) => {
                #[cfg(target_os = "macos")]
                if let Some(host_addr) = guard.macos_host_view
                    && let Some(win) = app.get_webview_window("main")
                {
                    set_macos_mpv_surface_visible(&win, host_addr, false);
                }
                return Err(err);
            }
        }
    } else {
        #[cfg(target_os = "macos")]
        if let Some(host_addr) = guard.macos_host_view
            && let Some(win) = app.get_webview_window("main")
        {
            set_macos_mpv_surface_visible(&win, host_addr, true);
        }
    }
    guard
        .engine
        .as_ref()
        .expect("mpv engine initialized")
        .load_with_subtitles(&url, start_position_ms, subtitles.unwrap_or_default())
}

#[tauri::command]
async fn mpv_play(state: State<'_, DesktopAppState>) -> Result<(), String> {
    let guard = state
        .mpv
        .lock()
        .map_err(|_| "mpv state poisoned".to_string())?;
    guard
        .engine
        .as_ref()
        .ok_or_else(|| "mpv engine is not loaded".to_string())?
        .play()
}

#[tauri::command]
async fn mpv_pause(state: State<'_, DesktopAppState>) -> Result<(), String> {
    let guard = state
        .mpv
        .lock()
        .map_err(|_| "mpv state poisoned".to_string())?;
    guard
        .engine
        .as_ref()
        .ok_or_else(|| "mpv engine is not loaded".to_string())?
        .pause()
}

#[tauri::command]
async fn mpv_seek(state: State<'_, DesktopAppState>, position_ms: u64) -> Result<(), String> {
    let guard = state
        .mpv
        .lock()
        .map_err(|_| "mpv state poisoned".to_string())?;
    guard
        .engine
        .as_ref()
        .ok_or_else(|| "mpv engine is not loaded".to_string())?
        .seek(position_ms)
}

#[tauri::command]
async fn mpv_set_audio_track(
    app: tauri::AppHandle,
    state: State<'_, DesktopAppState>,
    track_id: Option<i64>,
) -> Result<Vec<MpvTrackDto>, String> {
    let tracks = {
        let guard = state
            .mpv
            .lock()
            .map_err(|_| "mpv state poisoned".to_string())?;
        guard
            .engine
            .as_ref()
            .ok_or_else(|| "mpv engine is not loaded".to_string())?
            .set_audio_track(track_id)?
    };
    emit_mpv_event(
        &app,
        &MpvEvent::Tracks {
            tracks: tracks.clone(),
        },
    );
    Ok(tracks)
}

#[tauri::command]
async fn mpv_set_subtitle_track(
    app: tauri::AppHandle,
    state: State<'_, DesktopAppState>,
    track_id: Option<i64>,
) -> Result<Vec<MpvTrackDto>, String> {
    let tracks = {
        let guard = state
            .mpv
            .lock()
            .map_err(|_| "mpv state poisoned".to_string())?;
        guard
            .engine
            .as_ref()
            .ok_or_else(|| "mpv engine is not loaded".to_string())?
            .set_subtitle_track(track_id)?
    };
    emit_mpv_event(
        &app,
        &MpvEvent::Tracks {
            tracks: tracks.clone(),
        },
    );
    Ok(tracks)
}

#[tauri::command]
async fn mpv_set_volume(state: State<'_, DesktopAppState>, volume: f64) -> Result<(), String> {
    let guard = state
        .mpv
        .lock()
        .map_err(|_| "mpv state poisoned".to_string())?;
    guard
        .engine
        .as_ref()
        .ok_or_else(|| "mpv engine is not loaded".to_string())?
        .set_volume(volume)
}

#[tauri::command]
async fn mpv_set_rate(state: State<'_, DesktopAppState>, rate: f64) -> Result<(), String> {
    let guard = state
        .mpv
        .lock()
        .map_err(|_| "mpv state poisoned".to_string())?;
    guard
        .engine
        .as_ref()
        .ok_or_else(|| "mpv engine is not loaded".to_string())?
        .set_rate(rate)
}

#[tauri::command]
async fn mpv_stop(app: tauri::AppHandle, state: State<'_, DesktopAppState>) -> Result<(), String> {
    let guard = state
        .mpv
        .lock()
        .map_err(|_| "mpv state poisoned".to_string())?;
    if let Some(engine) = guard.engine.as_ref() {
        let _ = engine.stop();
    }
    #[cfg(target_os = "macos")]
    if let Some(host_addr) = guard.macos_host_view
        && let Some(win) = app.get_webview_window("main")
    {
        set_macos_mpv_surface_visible(&win, host_addr, false);
    }
    #[cfg(not(target_os = "macos"))]
    let _ = (&app, &guard);
    Ok(())
}

fn default_desktop_data_dir() -> PathBuf {
    directories::ProjectDirs::from("dev", "ArcaneArts", "Prism")
        .map(|d| d.data_local_dir().to_path_buf())
        .unwrap_or_else(|| PathBuf::from(".prism-desktop-data"))
}

/// Tray menu entries whose text / check state follows the worker.
struct TrayItems {
    status: MenuItem<Wry>,
    jobs: MenuItem<Wry>,
    pause: CheckMenuItem<Wry>,
    autostart: CheckMenuItem<Wry>,
}

fn jobs_line(status: &DesktopDaemonStatus) -> String {
    let Some(j) = &status.jobs else {
        return "Jobs: unavailable".into();
    };
    let mut parts = Vec::new();
    if j.running > 0 {
        parts.push(format!("{} running", j.running));
    }
    if j.queued > 0 {
        parts.push(format!("{} queued", j.queued));
    }
    if j.cloud_waiting > 0 {
        parts.push(format!("{} waiting for cloud download", j.cloud_waiting));
    }
    if j.failed_last_hour > 0 {
        parts.push(format!("{} failed (last hour)", j.failed_last_hour));
    }
    let body = if parts.is_empty() {
        "idle".to_string()
    } else {
        parts.join(" · ")
    };
    if status.jobs_paused {
        format!("Jobs (paused): {body}")
    } else {
        format!("Jobs: {body}")
    }
}

/// Updates the tray's status lines and check marks from the worker.
async fn refresh_tray(app: &AppHandle) {
    let Some(items) = app.try_state::<TrayItems>() else {
        return;
    };
    let state = app.state::<DesktopAppState>();
    let status = desktop_status(app, &state).await;
    let worker_line = if status.worker_running {
        format!(
            "Worker running · {}",
            status.worker_url.trim_start_matches("http://")
        )
    } else {
        "Worker stopped".to_string()
    };
    let _ = items.status.set_text(worker_line);
    let _ = items.jobs.set_text(jobs_line(&status));
    let _ = items.pause.set_checked(status.jobs_paused);
    let _ = items.autostart.set_checked(status.autostart_enabled);
}

/// macOS: Prism is a menu-bar-only (accessory) app while its window is hidden, so a tray-only
/// launch (login item, `--tray`) shows no Dock icon and never takes focus.
fn set_dock_visible(app: &AppHandle, visible: bool) {
    #[cfg(target_os = "macos")]
    {
        let policy = if visible {
            tauri::ActivationPolicy::Regular
        } else {
            tauri::ActivationPolicy::Accessory
        };
        let _ = app.set_activation_policy(policy);
    }
    #[cfg(not(target_os = "macos"))]
    let _ = (app, visible);
}

fn create_main_window(app: &tauri::App) -> tauri::Result<()> {
    let Some(win_cfg) = app.config().app.windows.first() else {
        return Ok(());
    };
    #[cfg_attr(not(target_os = "macos"), allow(unused_mut))]
    let mut builder = tauri::WebviewWindowBuilder::from_config(app, win_cfg)?;
    #[cfg(target_os = "macos")]
    if let Some(mtm) = objc2::MainThreadMarker::new() {
        let cfg = unsafe { objc2_web_kit::WKWebViewConfiguration::new(mtm) };
        unsafe { cfg.setAllowsAirPlayForMediaPlayback(true) };
        builder = builder.with_webview_configuration(cfg);
    }
    builder.build()?;
    Ok(())
}

fn show_main_window(app: &AppHandle) {
    set_dock_visible(app, true);
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

/// Shows the GUI on one of its tabs (`watch`, `listen`, `read`, `pending`, `import`, `admin`).
fn show_tab(app: &AppHandle, tab: &str) {
    show_main_window(app);
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.eval(format!(
            "window.dispatchEvent(new CustomEvent('prism:navigate', {{ detail: {tab:?} }}))"
        ));
    }
}

/// Stops the worker (and its embedded PostgreSQL) and the loopback decryptor.
fn shutdown_services(app: &AppHandle) {
    let Some(state) = app.try_state::<DesktopAppState>() else {
        return;
    };
    if let Ok(mut mpv_guard) = state.mpv.lock()
        && let Some(engine) = mpv_guard.engine.take()
    {
        engine.shutdown();
    }
    let daemon_arc = state.worker_daemon.clone();
    let loopback_arc = state.loopback.clone();
    tauri::async_runtime::block_on(async {
        if let Some(d) = daemon_arc.lock().await.take() {
            info!("stopping the embedded worker");
            d.shutdown().await;
        }
        if let Some(l) = loopback_arc.lock().await.take() {
            l.shutdown().await;
        }
    });
}

fn build_tray(app: &tauri::App) -> tauri::Result<()> {
    let status = MenuItem::with_id(app, "status", "Worker starting…", false, None::<&str>)?;
    let jobs = MenuItem::with_id(app, "jobs", "Jobs: …", false, None::<&str>)?;
    let open = MenuItem::with_id(app, "open", "Open Prism", true, None::<&str>)?;
    let admin = MenuItem::with_id(app, "admin", "Worker Admin…", true, None::<&str>)?;
    let pending = MenuItem::with_id(app, "pending", "Pending Files…", true, None::<&str>)?;
    let pause = CheckMenuItem::with_id(
        app,
        "toggle_jobs",
        "Pause Background Jobs",
        true,
        false,
        None::<&str>,
    )?;
    let rescan = MenuItem::with_id(app, "rescan", "Rescan All Sources", true, None::<&str>)?;
    let restart = MenuItem::with_id(app, "restart", "Restart Worker", true, None::<&str>)?;
    let data = MenuItem::with_id(
        app,
        "open_data",
        "Open Worker Data Folder",
        true,
        None::<&str>,
    )?;
    let autostart = CheckMenuItem::with_id(
        app,
        "autostart",
        "Start at Login",
        true,
        false,
        None::<&str>,
    )?;
    let quit = MenuItem::with_id(app, "quit", "Quit Prism", true, None::<&str>)?;
    let menu = Menu::with_items(
        app,
        &[
            &status,
            &jobs,
            &PredefinedMenuItem::separator(app)?,
            &open,
            &admin,
            &pending,
            &PredefinedMenuItem::separator(app)?,
            &pause,
            &rescan,
            &restart,
            &data,
            &PredefinedMenuItem::separator(app)?,
            &autostart,
            &quit,
        ],
    )?;

    let mut tray = TrayIconBuilder::with_id("prism")
        .menu(&menu)
        // A click (left or right) opens the menu: the GUI and the worker controls in one place.
        .show_menu_on_left_click(true)
        .tooltip("Prism")
        .on_menu_event(|app, event| {
            let app = app.clone();
            match event.id.as_ref() {
                "open" => show_main_window(&app),
                "admin" => show_tab(&app, "admin"),
                "pending" => show_tab(&app, "pending"),
                "toggle_jobs" => {
                    tauri::async_runtime::spawn(async move {
                        let state = app.state::<DesktopAppState>();
                        if let Some(d) = state.worker_daemon.lock().await.as_ref() {
                            d.set_jobs_paused(!d.is_jobs_paused());
                        }
                        refresh_tray(&app).await;
                    });
                }
                "rescan" => {
                    tauri::async_runtime::spawn(async move {
                        let state = app.state::<DesktopAppState>();
                        if let Some(d) = state.worker_daemon.lock().await.as_ref() {
                            match d.rescan_all_sources().await {
                                Ok(n) => info!(sources = n, "rescan queued from the tray"),
                                Err(e) => tracing::warn!(error = %e, "rescan from the tray failed"),
                            }
                        }
                        refresh_tray(&app).await;
                    });
                }
                "restart" => {
                    tauri::async_runtime::spawn(async move {
                        if let Some(items) = app.try_state::<TrayItems>() {
                            let _ = items.status.set_text("Worker restarting…");
                        }
                        let state = app.state::<DesktopAppState>();
                        if let Err(e) = restart_worker_daemon(&state).await {
                            tracing::error!(error = %e, "worker restart failed");
                        }
                        refresh_tray(&app).await;
                    });
                }
                "open_data" => {
                    let state = app.state::<DesktopAppState>();
                    if let Err(e) = open_in_file_manager(&state.worker_dir) {
                        tracing::warn!(error = %e, "could not open the data folder");
                    }
                }
                "autostart" => {
                    let mgr = app.autolaunch();
                    let _ = if mgr.is_enabled().unwrap_or(false) {
                        mgr.disable()
                    } else {
                        mgr.enable()
                    };
                    tauri::async_runtime::spawn(async move { refresh_tray(&app).await });
                }
                "quit" => app.exit(0),
                _ => {}
            }
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::DoubleClick {
                button: MouseButton::Left,
                ..
            } = event
            {
                show_main_window(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        tray = tray.icon(icon.clone());
    }
    tray.build(app)?;
    app.manage(TrayItems {
        status,
        jobs,
        pause,
        autostart,
    });
    Ok(())
}

/// Ctrl+C / SIGTERM (e.g. from `pnpm devtop`) quit the app the normal way, so the worker and its
/// embedded PostgreSQL shut down cleanly instead of being orphaned.
fn exit_on_termination_signals(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        #[cfg(unix)]
        {
            use tokio::signal::unix::{SignalKind, signal};
            let mut term = signal(SignalKind::terminate()).ok();
            let mut hup = signal(SignalKind::hangup()).ok();
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {}
                _ = async { match term.as_mut() { Some(s) => { s.recv().await; } None => std::future::pending::<()>().await } } => {}
                _ = async { match hup.as_mut() { Some(s) => { s.recv().await; } None => std::future::pending::<()>().await } } => {}
            }
        }
        #[cfg(not(unix))]
        {
            let _ = tokio::signal::ctrl_c().await;
        }
        info!("termination signal received; quitting");
        app.exit(0);
    });
}

pub fn run() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| {
                "prism_desktop=info,prism_desktop_lib=info,prism_worker_lib=info".into()
            }),
        )
        .try_init();

    // `--tray` (login item) or PRISM_DESKTOP_TRAY=1: start in the tray without opening the window.
    let start_in_tray = std::env::args().any(|a| a == "--tray")
        || std::env::var("PRISM_DESKTOP_TRAY")
            .is_ok_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
    let data_dir = std::env::var("PRISM_DATA_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| default_desktop_data_dir());
    // `pnpm devtop` points this at the same folder `pnpm dev` uses, so both share one worker.
    let worker_dir = std::env::var("PRISM_WORKER_DATA_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| data_dir.join("worker"));
    let bind_addr: SocketAddr = std::env::var("PRISM_BIND_ADDR")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or_else(|| "127.0.0.1:8420".parse().expect("valid loopback addr"));

    #[cfg_attr(not(target_os = "macos"), allow(unused_mut))]
    let mut app = tauri::Builder::default()
        .plugin(tauri_plugin_autostart::init(
            MacosLauncher::LaunchAgent,
            Some(vec!["--tray"]),
        ))
        .plugin(tauri_plugin_dialog::init())
        .setup(move |app| {
            let app_handle = app.handle().clone();
            let cache_dir = data_dir.join("offline-decrypted-cache");

            // Boot background prism-worker daemon (w/ embedded Postgres) + native loopback S3 decryptor
            let (daemon, loopback) = tauri::async_runtime::block_on(async {
                let d = DesktopWorkerDaemon::start(worker_dir.clone(), bind_addr).await?;
                let l = LoopbackDecryptorServer::start(cache_dir).await?;
                Ok::<_, anyhow::Error>((d, l))
            })?;

            let worker_url = daemon.worker_url();
            let loopback_url = format!("http://{}", loopback.local_addr);
            info!(%worker_url, %loopback_url, data = %worker_dir.display(), start_in_tray, "Prism desktop services ready");

            let mc_handle = app_handle.clone();
            let media_controls = OsMediaControls::try_new(move |evt| {
                let name = format!("{evt:?}");
                let _ = mc_handle.emit("prism:media-key", name);
            });

            app.manage(DesktopAppState {
                worker_daemon: Arc::new(Mutex::new(Some(daemon))),
                worker_dir: worker_dir.clone(),
                bind_addr,
                loopback: Arc::new(Mutex::new(Some(loopback))),
                media_controls: Arc::new(std::sync::Mutex::new(media_controls)),
                mpv: Arc::new(std::sync::Mutex::new(DesktopMpvState {
                    engine: None,
                    #[cfg(target_os = "macos")]
                    macos_host_view: None,
                })),
                worker_url: Arc::new(std::sync::RwLock::new(worker_url)),
                loopback_url: Arc::new(std::sync::RwLock::new(loopback_url)),
            });

            build_tray(app)?;
            // Keep the tray's status lines current.
            let refresh_handle = app_handle.clone();
            tauri::async_runtime::spawn(async move {
                loop {
                    refresh_tray(&refresh_handle).await;
                    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                }
            });
            exit_on_termination_signals(app_handle.clone());
            create_main_window(app)?;

            // Show window only if NOT launched with `--tray`
            if !start_in_tray {
                show_main_window(&app_handle);
            }

            Ok(())
        })
        .on_window_event(|window, event| {
            // Close-to-tray: hide WebView while background prism-worker + embedded Postgres keep running!
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
                set_dock_visible(window.app_handle(), false);
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_desktop_status,
            register_encrypted_stream,
            download_offline_decrypted,
            remove_offline_copy,
            pick_local_folder,
            toggle_autostart,
            toggle_jobs_paused,
            rescan_all_sources,
            restart_worker,
            open_worker_data_folder,
            update_now_playing,
            mpv_load,
            mpv_play,
            mpv_pause,
            mpv_seek,
            mpv_set_audio_track,
            mpv_set_subtitle_track,
            mpv_set_volume,
            mpv_set_rate,
            mpv_stop,
        ])
        .build(tauri::generate_context!())
        .expect("error while building Prism desktop application");
    #[cfg(target_os = "macos")]
    if start_in_tray {
        app.set_activation_policy(tauri::ActivationPolicy::Accessory);
    }

    app.run(|app, event| match event {
        RunEvent::Exit => shutdown_services(app),
        // Clicking the Dock icon brings the window back after it was closed to the tray.
        #[cfg(target_os = "macos")]
        RunEvent::Reopen { .. } => show_main_window(app),
        _ => {}
    });
}
