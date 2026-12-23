//! Exercise the production --tray path from the isolated desktop acceptance test.
//! The blank, non-persistent WebView never loads the owner's Prism account.

#[cfg(not(target_os = "macos"))]
fn main() {
    panic!("The tray window test uses AppKit");
}

#[cfg(target_os = "macos")]
fn main() {
    use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy, NSWindow};
    use prism_desktop_lib::{DesktopAppState, restart_worker_daemon, run_with_context};
    use std::io::BufRead;
    use std::sync::mpsc;
    use std::time::Duration;
    use tauri::{Manager, WebviewUrl, WindowEvent};
    use tauri_plugin_autostart::ManagerExt;

    prism_worker_lib::init_hls_supervisor();
    let root = std::path::PathBuf::from(
        std::env::var_os("PRISM_TEST_DATA_DIR").expect("acceptance directory"),
    );
    assert_eq!(
        std::env::var_os("PRISM_DATA_DIR").unwrap(),
        root.join("desktop")
    );
    assert!(std::env::var_os("PRISM_WORKER_DATA_DIR").is_none());
    assert!(std::env::args().any(|arg| arg == "--tray"));
    // The LaunchAgent backend writes only under HOME/Library/LaunchAgents.
    assert_eq!(std::env::var_os("HOME").unwrap(), root);
    assert_eq!(std::env::current_dir().unwrap(), root);
    let mut context = tauri::generate_context!();
    context.config_mut().identifier = "dev.arcanearts.prism.traytest".into();
    context.package_info_mut().name = "Prism Tray Test".into();
    let config = &mut context.config_mut().app.windows[0];
    config.url = WebviewUrl::External("about:blank".parse().unwrap());
    config.incognito = true;
    config.focus = false;
    config.focusable = false;
    run_with_context(context, |app| {
        let tray = app.tray_by_id("prism").unwrap();
        tray.set_visible(false).unwrap();
        let window = app.get_webview_window("main").unwrap();
        assert!(!window.is_visible().unwrap());
        assert!(!window.is_focused().unwrap());
        let (closed, events) = mpsc::channel();
        window.on_window_event(move |event| {
            if matches!(event, WindowEvent::CloseRequested { .. }) {
                let _ = closed.send(());
            }
        });
        let app = app.clone();
        std::thread::spawn(move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let state = app.state::<DesktopAppState>();
                println!("[tray] ready {}", state.worker_url.read().unwrap());
                for command in std::io::stdin().lock().lines() {
                    match command.unwrap().as_str() {
                        "open" => {
                            let w = window.clone();
                            window
                                .run_on_main_thread(move || {
                                    // Exercise a visible window at zero opacity, behind all other
                                    // apps. Opening the real tray menu would take the user's focus.
                                    let mtm = objc2::MainThreadMarker::new().unwrap();
                                    let app = NSApplication::sharedApplication(mtm);
                                    assert_eq!(
                                        app.activationPolicy(),
                                        NSApplicationActivationPolicy::Accessory
                                    );
                                    assert!(!app.isActive(), "tray launch took foreground focus");
                                    // SAFETY: w owns this NSWindow and the callback runs on the main thread.
                                    let ns = unsafe { &*w.ns_window().unwrap().cast::<NSWindow>() };
                                    ns.setAlphaValue(0.0);
                                    ns.orderBack(None);
                                    assert!(ns.isVisible() && !ns.isKeyWindow());
                                    println!("[tray] open");
                                })
                                .unwrap();
                        }
                        "close" => {
                            assert!(window.is_visible().unwrap());
                            window.close().unwrap();
                            events.recv_timeout(Duration::from_secs(5)).unwrap();
                            let main = app.get_webview_window("main").unwrap();
                            assert!(!main.is_visible().unwrap());
                            println!("[tray] hidden");
                        }
                        "enable" => {
                            let mgr = app.autolaunch();
                            assert!(!mgr.is_enabled().unwrap());
                            mgr.enable().unwrap();
                            assert!(mgr.is_enabled().unwrap());
                            println!("[tray] enabled");
                        }
                        "disable" => {
                            let mgr = app.autolaunch();
                            assert!(mgr.is_enabled().unwrap());
                            mgr.disable().unwrap();
                            assert!(!mgr.is_enabled().unwrap());
                            println!("[tray] disabled");
                        }
                        "restart" => {
                            let url = tauri::async_runtime::block_on(restart_worker_daemon(&state))
                                .unwrap();
                            println!("[tray] restarted {url}");
                        }
                        "quit" => break,
                        _ => panic!("unexpected tray command"),
                    }
                }
            }));
            app.exit(i32::from(result.is_err()));
        });
    });
}
