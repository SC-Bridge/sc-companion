//! The companion without a window: every part running together, for trying
//! the Rust build against the real game. Ctrl+C stops it.
//!
//! ```text
//! companion-headless [--sync] [--data-dir <folder>] [--api-port <port>]
//! ```
//!
//! - `--sync` sends events to SC Bridge. Without it events are only stored.
//! - `--data-dir` uses another folder than `%APPDATA%\SCBridge`, such as a
//!   copy of it.
//! - `--api-port` serves the local API on another port, so it can run while
//!   the Go app has 7942.
//!
//! `RUST_LOG=debug` shows more.

use std::path::PathBuf;
use tokio::sync::watch;
use tracing_subscriber::EnvFilter;

fn usage() -> ! {
    eprintln!("usage: companion-headless [--sync] [--data-dir <folder>] [--api-port <port>]");
    std::process::exit(2);
}

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")))
        .init();

    let mut opts = runtime::Options {
        data_dir: companion_core::data_dir(),
        legacy_config_dirs: std::env::current_dir().into_iter().collect(),
        sync: false,
        api_port: None,
    };
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--sync" => opts.sync = true,
            "--data-dir" => opts.data_dir = PathBuf::from(args.next().unwrap_or_else(|| usage())),
            "--api-port" => opts.api_port = Some(args.next().and_then(|p| p.parse().ok()).unwrap_or_else(|| usage())),
            _ => usage(),
        }
    }
    tracing::info!(data = %opts.data_dir.display(), "starting");

    let (stop_tx, stop) = watch::channel(false);
    tokio::spawn(async move {
        let _ = tokio::signal::ctrl_c().await;
        tracing::info!("stopping");
        let _ = stop_tx.send(true);
    });
    if let Err(e) = runtime::run(opts, stop).await {
        tracing::error!(error = %e, "could not start");
        std::process::exit(1);
    }
}
