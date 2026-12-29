//! kmy-rune — Kubernetes Cluster Management Application
//!
//! A native Rust GUI application for managing Kubernetes clusters,
//! built with the Rune UI framework.

pub mod alerting;
pub mod app_logs;
pub mod config;
pub mod error;
pub mod kube_client;
pub mod logging;
pub mod metrics;
pub mod ui;

use std::sync::Arc;

use anyhow::Result;
use config::AppConfig;
use kube_client::KubeClient;
use metrics::MetricsCollector;

/// Application entry point.
///
/// Builds the tokio runtime that hosts the background worker, then hands the
/// main thread to Rune's event loop (winit requires the main thread on macOS).
pub fn run(config: AppConfig) -> Result<()> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;

    let kube_client = Arc::new(runtime.block_on(KubeClient::for_context(
        config.kubeconfig_path(),
        config.kubernetes.context.as_deref(),
    ))?);
    let metrics_collector = Arc::new(MetricsCollector::new(kube_client.clone()));
    let alerts = Arc::new(alerting::AlertManager::new(config.alerting.clone()));

    ui::run(kube_client, metrics_collector, alerts, config, runtime)
}

#[cfg(test)]
mod tests {
    #[test]
    fn config_defaults_are_valid() {
        let config = crate::config::AppConfig::default();
        assert!(config.ui.window_width > 0.0);
    }
}
