//! `prism-cloudfile status|download|download-async|evict <path>…`: inspects or changes the download state of
//! synced (iCloud Drive / File Provider) files the same way the worker's cloud lane does.
use prism_storage::cloud::{download, download_blocking, evict_blocking, is_cloud_placeholder};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some((cmd, paths)) = args.split_first() else {
        eprintln!("usage: prism-cloudfile status|download|download-async|evict <path>…");
        std::process::exit(2);
    };
    let mut failed = false;
    for p in paths {
        let path = std::path::Path::new(p);
        let result = match cmd.as_str() {
            "status" => Ok(()),
            "download" => download_blocking(path),
            "download-async" => tokio::runtime::Builder::new_current_thread()
                .enable_time()
                .build()
                .unwrap()
                .block_on(download(path, std::time::Duration::from_secs(300))),
            "evict" => evict_blocking(path),
            other => {
                eprintln!("unknown command {other}");
                std::process::exit(2);
            }
        };
        if let Err(e) = result {
            eprintln!("{p}: {e}");
            failed = true;
        }
        println!(
            "{}\t{p}",
            if is_cloud_placeholder(path) {
                "cloud-only"
            } else {
                "local"
            }
        );
    }
    std::process::exit(i32::from(failed));
}
