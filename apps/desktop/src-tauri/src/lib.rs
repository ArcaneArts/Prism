pub mod daemon;
pub mod loopback_decrypt;
pub mod media_controls;

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

use daemon::{DesktopDaemonStatus, DesktopWorkerDaemon};
use loopback_decrypt::LoopbackDecryptorServer;
use media_controls::OsMediaControls;
use prism_protocol::S3DecryptionParamsDto;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{Emitter, Manager, State, WindowEvent};
use tauri_plugin_autostart::{MacosLauncher, ManagerExt};
use tauri_plugin_dialog::DialogExt;
use tokio::sync::Mutex;
use tracing::info;

pub struct DesktopAppState {
    pub worker_daemon: Arc<Mutex<Option<DesktopWorkerDaemon>>>,
    pub loopback: Arc<Mutex<Option<LoopbackDecryptorServer>>>,
    pub media_controls: Arc<std::sync::Mutex<OsMediaControls>>,
    pub worker_url: Arc<std::sync::RwLock<String>>,
    pub loopback_url: Arc<std::sync::RwLock<String>>,
}

#[tauri::command]
async fn get_desktop_status(
    app: tauri::AppHandle,
    state: State<'_, DesktopAppState>,
) -> Result<DesktopDaemonStatus, String> {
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
    let (worker_running, jobs_paused) = match daemon_guard.as_ref() {
        Some(d) => (true, d.is_jobs_paused()),
        None => (false, false),
    };
    let autostart_enabled = app.autolaunch().is_enabled().unwrap_or(false);
    Ok(DesktopDaemonStatus {
        worker_running,
        worker_url,
        loopback_url,
        jobs_paused,
        autostart_enabled,
    })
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
    state: State<'_, DesktopAppState>,
    paused: bool,
) -> Result<bool, String> {
    let guard = state.worker_daemon.lock().await;
    if let Some(d) = guard.as_ref() {
        return Ok(d.set_jobs_paused(paused));
    }
    Ok(false)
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

fn default_desktop_data_dir() -> PathBuf {
    directories::ProjectDirs::from("dev", "ArcaneArts", "Prism")
        .map(|d| d.data_local_dir().to_path_buf())
        .unwrap_or_else(|| PathBuf::from(".prism-desktop-data"))
}

pub fn run() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "prism_desktop=info,prism_worker_lib=info".into()),
        )
        .try_init();

    let start_in_tray = std::env::args().any(|a| a == "--tray");
    let data_dir = std::env::var("PRISM_DATA_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| default_desktop_data_dir());
    let bind_addr: SocketAddr = std::env::var("PRISM_BIND_ADDR")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or_else(|| "127.0.0.1:8420".parse().expect("valid loopback addr"));

    tauri::Builder::default()
        .plugin(tauri_plugin_autostart::init(
            MacosLauncher::LaunchAgent,
            Some(vec!["--tray"]),
        ))
        .plugin(tauri_plugin_dialog::init())
        .setup(move |app| {
            let app_handle = app.handle().clone();
            let worker_dir = data_dir.join("worker");
            let cache_dir = data_dir.join("offline-decrypted-cache");

            // Boot background prism-worker daemon (w/ embedded Postgres) + native loopback S3 decryptor
            let (daemon, loopback) = tauri::async_runtime::block_on(async {
                let d = DesktopWorkerDaemon::start(worker_dir, bind_addr).await?;
                let l = LoopbackDecryptorServer::start(cache_dir).await?;
                Ok::<_, anyhow::Error>((d, l))
            })?;

            let worker_url = daemon.worker_url();
            let loopback_url = format!("http://{}", loopback.local_addr);
            info!(%worker_url, %loopback_url, start_in_tray, "Prism desktop services ready");

            let mc_handle = app_handle.clone();
            let media_controls = OsMediaControls::try_new(move |evt| {
                let name = format!("{evt:?}");
                let _ = mc_handle.emit("prism:media-key", name);
            });

            app.manage(DesktopAppState {
                worker_daemon: Arc::new(Mutex::new(Some(daemon))),
                loopback: Arc::new(Mutex::new(Some(loopback))),
                media_controls: Arc::new(std::sync::Mutex::new(media_controls)),
                worker_url: Arc::new(std::sync::RwLock::new(worker_url)),
                loopback_url: Arc::new(std::sync::RwLock::new(loopback_url)),
            });

            // Build system tray menu (Worker status, Open Prism, Pause/Resume Jobs, Quick Add Folder, Start at Login, Quit)
            let open_item = MenuItem::with_id(app, "open", "Open Prism", true, None::<&str>)?;
            let status_item = MenuItem::with_id(
                app,
                "status",
                "Worker Running (127.0.0.1:8420)",
                false,
                None::<&str>,
            )?;
            let pause_item = MenuItem::with_id(
                app,
                "toggle_jobs",
                "Pause / Resume Background Jobs",
                true,
                None::<&str>,
            )?;
            let add_folder_item = MenuItem::with_id(
                app,
                "add_folder",
                "Quick Add Local Folder...",
                true,
                None::<&str>,
            )?;
            let autostart_item = MenuItem::with_id(
                app,
                "autostart",
                "Toggle Start at Login",
                true,
                None::<&str>,
            )?;
            let quit_item = MenuItem::with_id(app, "quit", "Quit Prism", true, None::<&str>)?;

            let tray_menu = Menu::with_items(
                app,
                &[
                    &status_item,
                    &open_item,
                    &pause_item,
                    &add_folder_item,
                    &autostart_item,
                    &quit_item,
                ],
            )?;

            let mut tray_builder = TrayIconBuilder::new()
                .menu(&tray_menu)
                .tooltip("Prism Media Worker")
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "open" => {
                        if let Some(w) = app.get_webview_window("main") {
                            let _ = w.show();
                            let _ = w.set_focus();
                        }
                    }
                    "toggle_jobs" => {
                        let state = app.state::<DesktopAppState>();
                        let daemon_arc = state.worker_daemon.clone();
                        tauri::async_runtime::spawn(async move {
                            if let Some(d) = daemon_arc.lock().await.as_ref() {
                                let next = !d.is_jobs_paused();
                                d.set_jobs_paused(next);
                            }
                        });
                    }
                    "add_folder" => {
                        if let Some(folder) = app.dialog().file().blocking_pick_folder() {
                            let _ = app.emit("prism:quick-add-folder", folder.to_string());
                        }
                    }
                    "autostart" => {
                        let mgr = app.autolaunch();
                        if mgr.is_enabled().unwrap_or(false) {
                            let _ = mgr.disable();
                        } else {
                            let _ = mgr.enable();
                        }
                    }
                    "quit" => {
                        let state = app.state::<DesktopAppState>();
                        let daemon_arc = state.worker_daemon.clone();
                        let loopback_arc = state.loopback.clone();
                        tauri::async_runtime::block_on(async {
                            if let Some(d) = daemon_arc.lock().await.take() {
                                d.shutdown().await;
                            }
                            if let Some(l) = loopback_arc.lock().await.take() {
                                l.shutdown().await;
                            }
                        });
                        app.exit(0);
                    }
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                        && let Some(w) = tray.app_handle().get_webview_window("main")
                    {
                        let _ = w.show();
                        let _ = w.set_focus();
                    }
                });

            if let Some(icon) = app.default_window_icon() {
                tray_builder = tray_builder.icon(icon.clone());
            }
            let _tray = tray_builder.build(app)?;

            // Show window only if NOT launched with `--tray`
            if !start_in_tray
                && let Some(w) = app.get_webview_window("main")
            {
                let _ = w.show();
            }

            Ok(())
        })
        .on_window_event(|window, event| {
            // Close-to-tray: hide WebView while background prism-worker + embedded Postgres keep running!
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_desktop_status,
            register_encrypted_stream,
            download_offline_decrypted,
            pick_local_folder,
            toggle_autostart,
            toggle_jobs_paused,
            update_now_playing,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Prism desktop application");
}
