use std::net::SocketAddr;

use clap::Parser;
use prism_relay::{RelayConfig, RelayHandle};
use tracing::info;
use tracing_subscriber::EnvFilter;

#[derive(Debug, Parser)]
#[command(
    name = "prism-relay",
    about = "Prism optional 1:1 pure-Rust relay (1 relay forwards 1 worker)"
)]
struct Args {
    #[arg(long, env = "PRISM_RELAY_BIND", default_value = "0.0.0.0:8443")]
    bind: SocketAddr,

    #[arg(long, env = "PRISM_RELAY_WORKER_SECRET")]
    worker_secret: String,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let args = Args::parse();
    let handle = RelayHandle::start(RelayConfig {
        bind_addr: args.bind,
        worker_secret: args.worker_secret,
    })
    .await?;

    info!(addr = %handle.local_addr, "prism-relay (1:1) listening");
    tokio::signal::ctrl_c().await?;
    info!("stopping prism-relay");
    handle.shutdown().await;
    Ok(())
}
