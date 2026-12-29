//! UI root: Rune app wiring and the bridge to the tokio worker.

pub mod bridge;
pub mod components;
pub mod sessions;
pub mod state;
pub mod theme;
pub mod views;

use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use rune::{AppSpec, Tx};

use crate::alerting::AlertManager;
use crate::config::{AppConfig, ThemeMode};
use crate::kube_client::KubeClient;
use crate::metrics::MetricsCollector;

use bridge::Backend;
use state::AppState;

/// Open the Rune window and run until it closes.
///
/// `runtime` is kept alive for the whole call: the refresh worker runs on it,
/// while the UI itself is single-threaded on this (the main) thread.
pub fn run(
    kube: Arc<KubeClient>,
    metrics: Arc<MetricsCollector>,
    alerts: Arc<AlertManager>,
    config: AppConfig,
    runtime: tokio::runtime::Runtime,
) -> Result<()> {
    let size = (config.ui.window_width, config.ui.window_height);
    // `AppSpec::title` is `&'static str`; the title is configured once per process.
    let title_str = crate::config::format_title_with_version(&config.ui.window_title);
    let title: &'static str = Box::leak(title_str.into_boxed_str());

    bridge::install(
        Backend {
            kube,
            metrics,
            alerts,
            config,
        },
        runtime.handle(),
    );

    let _runtime = runtime;
    rune::run(AppSpec {
        poll: Some(poll),
        on_key: Some(state::global_key),
        // Ship Inter and IBM Plex Mono with the binary so the typography matches
        // the design system instead of depending on system fonts.
        fonts: rune_theme_opencode::FONTS,
        families: rune_theme_opencode::FAMILIES,
        ..AppSpec::new(title, size, init_state, views::root_view)
    });

    Ok(())
}

/// Build the UI state once, before the first frame.
fn init_state() -> AppState {
    let connection = bridge::initial();
    let backend = connection.backend;
    // A theme chosen at runtime wins over the config file.
    let dark = match crate::config::load_theme_preference() {
        Some(ThemeMode::Light) => false,
        Some(_) => true,
        None => backend.config.ui.theme != ThemeMode::Light,
    };
    let mut state = AppState::new(
        backend.kube.clone(),
        backend.metrics.clone(),
        backend.alerts.clone(),
        connection.updates,
        connection.commands,
        dark,
    );
    state.app_title = crate::config::format_title_with_version(&backend.config.ui.window_title);
    state.theme_state_path = crate::config::ui_state_path();
    // Restore the namespace filter; a name that no longer exists is dropped by
    // the first `Update::Namespaces`.
    if let Some(namespace) = crate::config::load_namespace_preference() {
        state.selected_namespace = Some(namespace);
    }
    state
}

/// Drain worker updates at the start of every frame.
///
/// The wake timer is what keeps the UI responsive while the window is idle:
/// without it, nothing would run until the next pointer move.
fn poll(state: &mut AppState, _clock: f64, tx: &mut Tx) -> bool {
    let mut changed = state.drain_updates();
    changed |= state.tools.poll();

    // Toasts expire on their own; a changed count is a visible change.
    let toasts_before = state.toasts.len();
    state.prune_toasts();
    changed = changed || state.toasts.len() != toasts_before;

    // The tracing layer writes to a global buffer; copy it in when it moved.
    let revision = crate::app_logs::revision();
    if revision != state.app_logs_rev {
        state.app_logs_rev = revision;
        state.app_log_lines = crate::app_logs::snapshot();
        changed = true;
    }

    tx.wake_after(Duration::from_millis(
        if state.tools.terminal.is_some() && state.active_tab == state::NavTab::Connections {
            33
        } else {
            300
        },
    ));
    changed
}
