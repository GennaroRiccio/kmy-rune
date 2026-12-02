//! kmy-rune — Kubernetes Cluster Management Application
//!
//! Entry point for the native GUI application.

// Hide the console window on Windows release builds; the GUI is the interface.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::PathBuf;

use anyhow::Result;
use clap::Parser;
use kmy_rune::{config::AppConfig, run};
use tracing_subscriber::{EnvFilter, Layer, fmt, layer::SubscriberExt, util::SubscriberInitExt};

#[derive(Parser, Debug)]
#[command(
    name = "kmy-rune",
    version,
    about = "Kubernetes Cluster Management GUI"
)]
struct Args {
    /// Path to kubeconfig file
    #[arg(long, env = "KUBECONFIG")]
    kubeconfig: Option<PathBuf>,

    /// Path to config file
    #[arg(short, long, env = "KMY_RUNE_CONFIG")]
    config: Option<PathBuf>,

    /// Log level
    #[arg(long, default_value = "info", env = "RUST_LOG")]
    log_level: String,

    /// Enable JSON logging
    #[arg(long)]
    json_logs: bool,
}

fn main() -> Result<()> {
    let args = Args::parse();

    // rustls needs one process-wide crypto provider. Install ring explicitly:
    // it builds with a plain C compiler on every platform, where aws-lc needs
    // CMake and (on Windows) NASM.
    let _ = rustls::crypto::ring::default_provider().install_default();

    // Initialize tracing
    let fmt_layer = if args.json_logs {
        fmt::layer().json().boxed()
    } else {
        fmt::layer().pretty().boxed()
    };

    tracing_subscriber::registry()
        .with(EnvFilter::new(&args.log_level))
        .with(fmt_layer)
        .with(kmy_rune::app_logs::layer())
        .init();

    tracing::info!("Starting kmy-rune");

    // Load configuration
    let config = AppConfig::load(args.config, args.kubeconfig)?;

    // Run the application (blocks on the Rune event loop).
    run(config)?;

    Ok(())
}
