use std::net::SocketAddr;
use std::path::PathBuf;

use clap::Parser;
use prism_core::WorkerRuntimeConfig;
use prism_worker_lib::PrismWorkerHandle;
use tracing::info;
use tracing_subscriber::EnvFilter;

#[derive(Debug, Parser)]
#[command(
    name = "prism-worker",
    about = "Prism standalone pure-Rust media worker"
)]
struct Args {
    #[arg(long, env = "PRISM_BIND_ADDR", default_value = "127.0.0.1:8420")]
    bind: SocketAddr,

    #[arg(long, env = "PRISM_DATA_DIR", default_value = ".prism-data")]
    data_dir: PathBuf,

    #[arg(
        long,
        env = "PRISM_TRANSCODE_TEMP_DIR",
        help = "Private HLS scratch directory (defaults to <data-dir>/transcode)"
    )]
    transcode_temp_dir: Option<PathBuf>,

    #[arg(long, env = "DATABASE_URL")]
    database_url: Option<String>,

    #[arg(long, env = "PRISM_DISPLAY_NAME", default_value = "Prism Worker")]
    display_name: String,

    #[arg(long, env = "PRISM_MASTER_KEY_HEX")]
    master_key_hex: Option<String>,

    #[arg(long, env = "PRISM_SETUP_TOKEN")]
    setup_token: Option<String>,
}

fn main() -> anyhow::Result<()> {
    prism_worker_lib::init_hls_supervisor();
    run()
}

#[tokio::main]
async fn run() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let args = Args::parse();
    let cfg = WorkerRuntimeConfig {
        bind_addr: args.bind,
        data_dir: args.data_dir,
        database_url: args.database_url,
        display_name: args.display_name,
        master_key_hex: args.master_key_hex,
        transcode_temp_dir: args.transcode_temp_dir,
        artifacts_dir: None,
        tmdb_api_base_url: std::env::var("PRISM_TMDB_API_BASE_URL").ok(),
        musicbrainz_api_base_url: std::env::var("PRISM_MUSICBRAINZ_API_BASE_URL").ok(),
        coverart_api_base_url: std::env::var("PRISM_COVERART_API_BASE_URL").ok(),
        openlibrary_api_base_url: std::env::var("PRISM_OPENLIBRARY_API_BASE_URL").ok(),
        audnexus_api_base_url: std::env::var("PRISM_AUDNEXUS_API_BASE_URL").ok(),
        audible_api_base_url: std::env::var("PRISM_AUDIBLE_API_BASE_URL").ok(),
        lrclib_api_base_url: std::env::var("PRISM_LRCLIB_API_BASE_URL").ok(),
        deezer_api_base_url: std::env::var("PRISM_DEEZER_API_BASE_URL").ok(),
        itunes_api_base_url: std::env::var("PRISM_ITUNES_API_BASE_URL").ok(),
        tvmaze_api_base_url: std::env::var("PRISM_TVMAZE_API_BASE_URL").ok(),
        cast_receiver_app_id: std::env::var("PRISM_CAST_APP_ID")
            .ok()
            .filter(|s| !s.trim().is_empty()),
    };

    // The HTTP task can serve requests before start returns or the listening
    // log is written. Poll the signal future first and keep the same receiver.
    let shutdown = wait_for_shutdown_signal();
    tokio::pin!(shutdown);
    let handle = tokio::select! {
        biased;
        _ = &mut shutdown => return Ok(()),
        result = PrismWorkerHandle::start(cfg, args.setup_token) => result?,
    };
    info!(
        addr = %handle.local_addr,
        worker_id = %handle.state.identity.worker_id(),
        embedded_pg = handle.state.db.is_embedded(),
        "prism-worker listening"
    );

    shutdown.await;
    info!("received shutdown signal; stopping prism-worker cleanly");
    handle.shutdown().await;
    Ok(())
}

async fn wait_for_shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        let mut sigterm = signal(SignalKind::terminate()).ok();
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = async {
                if let Some(ref mut s) = sigterm {
                    s.recv().await;
                } else {
                    std::future::pending::<()>().await;
                }
            } => {}
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}
