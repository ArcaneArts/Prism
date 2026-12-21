#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    prism_worker_lib::init_hls_supervisor();
    prism_desktop_lib::run();
}
