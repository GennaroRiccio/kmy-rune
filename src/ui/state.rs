//! Application state shared across all Rune views.
//!
//! Follows the Rune pattern: a single state struct mutated by event handlers;
//! Rune diffs and re-renders on each mutation.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::mpsc;

use serde::{Deserialize, Serialize};
use tokio::sync::mpsc as tokio_mpsc;

use crate::{
    alerting::{Alert, AlertManager},
    kube_client::{
        KubeClient,
        deployments::DeploymentSummary,
        logs::LogLine,
        nodes::NodeSummary,
        pods::PodSummary,
        services::ServiceSummary,
        volumes::{PvSummary, PvcSummary},
    },
    metrics::MetricsCollector,
};

use super::bridge::Update;

/// Active navigation tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum NavTab {
    #[default]
    Overview,
    Nodes,
    Pods,
    Deployments,
    Services,
    Volumes,
    Logs,
    Alerts,
}

impl NavTab {
    /// Tabs in sidebar order.
    pub const ALL: [NavTab; 8] = [
        NavTab::Overview,
        NavTab::Nodes,
        NavTab::Pods,
        NavTab::Deployments,
        NavTab::Services,
        NavTab::Volumes,
        NavTab::Logs,
        NavTab::Alerts,
    ];

    pub fn label(self) -> &'static str {
        match self {
            NavTab::Overview => "Overview",
            NavTab::Nodes => "Nodes",
            NavTab::Pods => "Pods",
            NavTab::Deployments => "Deployments",
            NavTab::Services => "Services",
            NavTab::Volumes => "Volumes",
            NavTab::Logs => "Logs",
            NavTab::Alerts => "Alerts",
        }
    }
}

/// Global app state (passed to all Rune views).
pub struct AppState {
    // --- backend handles ---
    pub kube: Arc<KubeClient>,
    pub metrics: Arc<MetricsCollector>,
    pub alerts: Arc<AlertManager>,

    // --- background bridge ---
    pub updates: mpsc::Receiver<Update>,
    pub cmd_tx: tokio_mpsc::UnboundedSender<UiEvent>,

    // --- navigation ---
    pub active_tab: NavTab,
    pub selected_namespace: Option<String>,
    pub available_namespaces: Vec<String>,

    // --- resource lists ---
    pub nodes: Vec<NodeSummary>,
    pub pods: Vec<PodSummary>,
    pub deployments: Vec<DeploymentSummary>,
    pub services: Vec<ServiceSummary>,
    pub pvs: Vec<PvSummary>,
    pub pvcs: Vec<PvcSummary>,

    // --- detail panel ---
    pub selected_pod: Option<String>,
    pub log_lines: Vec<LogLine>,
    pub log_streaming: bool,

    // --- alerts ---
    pub active_alerts: Vec<Alert>,

    // --- UI state ---
    pub dark: bool,
    pub loading: bool,
    pub error_message: Option<String>,
    pub search_query: String,
    pub scale_dialog: Option<ScaleDialogState>,
    pub deploy_dialog: Option<DeployDialogState>,
    pub confirm_dialog: Option<ConfirmDialogState>,
}

/// State for the scale-replicas dialog.
#[derive(Debug, Clone)]
pub struct ScaleDialogState {
    pub resource_name: String,
    pub namespace: String,
    pub current_replicas: i32,
    pub desired_replicas: i32,
}

/// State for the deploy-manifest dialog.
#[derive(Debug, Clone)]
pub struct DeployDialogState {
    pub yaml_text: String,
    pub target_namespace: String,
    pub error: Option<String>,
}

/// Generic confirmation dialog.
#[derive(Debug, Clone)]
pub struct ConfirmDialogState {
    pub title: String,
    pub message: String,
    pub confirm_label: String,
    pub cancel_label: String,
    pub action: ConfirmAction,
}

/// Action to execute on confirm.
#[derive(Debug, Clone)]
pub enum ConfirmAction {
    DeletePod { namespace: String, name: String },
    RestartDeployment { namespace: String, name: String },
    CordonNode { name: String },
    UncordonNode { name: String },
}

/// Commands dispatched by event handlers that require async Kubernetes calls.
/// The background refresh task processes these.
#[derive(Debug)]
pub enum UiEvent {
    RefreshAll,
    ScaleDeployment {
        namespace: String,
        name: String,
        replicas: i32,
    },
    RestartDeployment {
        namespace: String,
        name: String,
    },
    DeletePod {
        namespace: String,
        name: String,
    },
    CordonNode {
        name: String,
    },
    UncordonNode {
        name: String,
    },
    ApplyManifest {
        namespace: String,
        yaml: String,
    },
    StreamLogs {
        namespace: String,
        pod: String,
        container: Option<String>,
    },
    StopLogStream,
}

impl AppState {
    pub fn new(
        kube: Arc<KubeClient>,
        metrics: Arc<MetricsCollector>,
        alerts: Arc<AlertManager>,
        updates: mpsc::Receiver<Update>,
        cmd_tx: tokio_mpsc::UnboundedSender<UiEvent>,
        dark: bool,
    ) -> Self {
        Self {
            kube,
            metrics,
            alerts,
            updates,
            cmd_tx,
            active_tab: NavTab::default(),
            selected_namespace: None,
            available_namespaces: Vec::new(),
            nodes: Vec::new(),
            pods: Vec::new(),
            deployments: Vec::new(),
            services: Vec::new(),
            pvs: Vec::new(),
            pvcs: Vec::new(),
            selected_pod: None,
            log_lines: Vec::new(),
            log_streaming: false,
            active_alerts: Vec::new(),
            dark,
            loading: false,
            error_message: None,
            search_query: String::new(),
            scale_dialog: None,
            deploy_dialog: None,
            confirm_dialog: None,
        }
    }

    /// Fold one worker update into the state.
    pub fn apply(&mut self, update: Update) {
        match update {
            Update::Loading(loading) => self.loading = loading,
            Update::Error(message) => {
                self.error_message = Some(message);
                self.loading = false;
            }
            Update::Namespaces(namespaces) => self.available_namespaces = namespaces,
            Update::Nodes(nodes) => self.nodes = nodes,
            Update::Pods(pods) => self.pods = pods,
            Update::Deployments(deployments) => self.deployments = deployments,
            Update::Services(services) => self.services = services,
            Update::Volumes { pvs, pvcs } => {
                self.pvs = pvs;
                self.pvcs = pvcs;
            }
            Update::Alerts(alerts) => self.active_alerts = alerts,
            Update::LogLines(lines) => {
                self.log_lines.extend(lines);
                // Keep the buffer bounded; the view sticks to the tail.
                let excess = self.log_lines.len().saturating_sub(5_000);
                if excess > 0 {
                    self.log_lines.drain(..excess);
                }
            }
            Update::LogStreamEnded => self.log_streaming = false,
        }
    }

    /// Drain every update the worker has produced; true when anything changed.
    pub fn drain_updates(&mut self) -> bool {
        let mut changed = false;
        while let Ok(update) = self.updates.try_recv() {
            self.apply(update);
            changed = true;
        }
        changed
    }

    /// Queue a command for the background worker.
    pub fn dispatch(&self, event: UiEvent) {
        let _ = self.cmd_tx.send(event);
    }

    /// Filter pods by search query and selected namespace.
    pub fn filtered_pods(&self) -> impl Iterator<Item = &PodSummary> {
        let ns = self.selected_namespace.as_deref();
        let q = self.search_query.to_lowercase();
        self.pods.iter().filter(move |p| {
            let ns_match = ns.is_none_or(|n| p.namespace == n);
            let q_match = q.is_empty() || p.name.to_lowercase().contains(&q);
            ns_match && q_match
        })
    }

    /// Count pods by phase for the overview dashboard.
    pub fn pod_phase_counts(&self) -> HashMap<String, usize> {
        let mut map: HashMap<String, usize> = HashMap::new();
        for pod in &self.pods {
            let key = pod.status.to_string();
            *map.entry(key).or_default() += 1;
        }
        map
    }

    /// Count nodes by status.
    pub fn healthy_node_count(&self) -> usize {
        use crate::kube_client::nodes::NodeStatus;
        self.nodes
            .iter()
            .filter(|n| n.status == NodeStatus::Ready)
            .count()
    }

    /// Return active critical alerts.
    pub fn critical_alert_count(&self) -> usize {
        use crate::config::AlertSeverity;
        self.active_alerts
            .iter()
            .filter(|a| a.severity == AlertSeverity::Critical)
            .count()
    }
}
