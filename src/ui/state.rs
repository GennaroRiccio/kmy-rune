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
        events::{EventSummary, EventType},
        logs::LogLine,
        namespaces::NamespaceSummary,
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
    Namespaces,
    Pods,
    Deployments,
    Services,
    Volumes,
    Logs,
    Events,
    Alerts,
}

impl NavTab {
    /// Tabs in sidebar order.
    pub const ALL: [NavTab; 10] = [
        NavTab::Overview,
        NavTab::Nodes,
        NavTab::Namespaces,
        NavTab::Pods,
        NavTab::Deployments,
        NavTab::Services,
        NavTab::Volumes,
        NavTab::Logs,
        NavTab::Events,
        NavTab::Alerts,
    ];

    pub fn label(self) -> &'static str {
        match self {
            NavTab::Overview => "Overview",
            NavTab::Nodes => "Nodes",
            NavTab::Namespaces => "Namespaces",
            NavTab::Pods => "Pods",
            NavTab::Deployments => "Deployments",
            NavTab::Services => "Services",
            NavTab::Volumes => "Volumes",
            NavTab::Logs => "Logs",
            NavTab::Events => "Events",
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
    pub namespaces: Vec<NamespaceSummary>,
    pub nodes: Vec<NodeSummary>,
    pub pods: Vec<PodSummary>,
    pub deployments: Vec<DeploymentSummary>,
    pub services: Vec<ServiceSummary>,
    pub pvs: Vec<PvSummary>,
    pub pvcs: Vec<PvcSummary>,
    pub events: Vec<EventSummary>,

    // --- detail panel ---
    pub selected_pod: Option<String>,
    pub selected_event: Option<(String, String)>,
    pub log_lines: Vec<LogLine>,
    pub log_streaming: bool,

    // --- alerts ---
    pub active_alerts: Vec<Alert>,

    // --- UI state ---
    pub app_title: String,
    pub dark: bool,
    pub loading: bool,
    pub error_message: Option<String>,
    pub search_query: String,
    pub events_warnings_only: bool,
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
    SelectNamespace(Option<String>), // new
    ListNamespaces,                  // new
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
            namespaces: Vec::new(),
            nodes: Vec::new(),
            pods: Vec::new(),
            deployments: Vec::new(),
            services: Vec::new(),
            pvs: Vec::new(),
            pvcs: Vec::new(),
            events: Vec::new(),
            selected_pod: None,
            selected_event: None,
            log_lines: Vec::new(),
            log_streaming: false,
            active_alerts: Vec::new(),
            app_title: crate::config::default_window_title(),
            dark,
            loading: false,
            error_message: None,
            search_query: String::new(),
            events_warnings_only: false,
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
            Update::Namespaces(namespaces) => {
                self.available_namespaces = namespaces.iter().map(|n| n.name.clone()).collect();
                self.namespaces = namespaces;
            }
            Update::Nodes(nodes) => self.nodes = nodes,
            Update::Pods(pods) => self.pods = pods,
            Update::Deployments(deployments) => self.deployments = deployments,
            Update::Services(services) => self.services = services,
            Update::Volumes { pvs, pvcs } => {
                self.pvs = pvs;
                self.pvcs = pvcs;
            }
            Update::Events(events) => self.events = events,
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

    /// Cycle to the next available namespace, or clear the selection at the end.
    pub fn cycle_namespace(&mut self) {
        if self.available_namespaces.is_empty() {
            self.selected_namespace = Some("default".to_string());
            return;
        }
        match &self.selected_namespace {
            None => {
                self.selected_namespace = Some(self.available_namespaces[0].clone());
            }
            Some(current) => {
                let idx = self.available_namespaces.iter().position(|n| n == current);
                match idx {
                    Some(i) if i + 1 < self.available_namespaces.len() => {
                        self.selected_namespace = Some(self.available_namespaces[i + 1].clone());
                    }
                    _ => {
                        self.selected_namespace = None;
                    }
                }
            }
        }
    }

    /// Return pods belonging to a specific namespace.
    pub fn pods_in_namespace<'a>(
        &'a self,
        namespace: &'a str,
    ) -> impl Iterator<Item = &'a PodSummary> {
        self.pods.iter().filter(move |p| p.namespace == namespace)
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

    /// Filter Kubernetes events by selected namespace, warning toggle, and search query.
    pub fn filtered_events(&self) -> impl Iterator<Item = &EventSummary> {
        let ns = self.selected_namespace.as_deref();
        let warnings_only = self.events_warnings_only;
        let q = self.search_query.to_lowercase();
        self.events.iter().filter(move |e| {
            let ns_match = ns.is_none_or(|n| e.namespace == n);
            let type_match = !warnings_only || e.event_type == EventType::Warning;
            let q_match = q.is_empty()
                || e.reason.to_lowercase().contains(&q)
                || e.object.to_lowercase().contains(&q)
                || e.message.to_lowercase().contains(&q);
            ns_match && type_match && q_match
        })
    }

    /// Return the currently selected event summary, if still present.
    pub fn selected_event_summary(&self) -> Option<&EventSummary> {
        let (ns, name) = self.selected_event.as_ref()?;
        self.events
            .iter()
            .find(|e| &e.namespace == ns && &e.name == name)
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::AppConfig;
    use crate::kube_client::pods::PodPhase;

    fn test_state() -> AppState {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let config = AppConfig::default();
        let kube = rt.block_on(async {
            // Build an offline client config without touching ~/.kube/config.
            let kube_cfg = kube::Config::new("http://127.0.0.1:6443".parse().unwrap());
            let client = kube::Client::try_from(kube_cfg).unwrap();
            Arc::new(KubeClient::from_client(client))
        });
        let metrics = Arc::new(MetricsCollector::new(kube.clone()));
        let alerts = Arc::new(AlertManager::new(config.alerting.clone()));
        let (_tx, rx) = mpsc::channel();
        let (cmd_tx, _cmd_rx) = tokio_mpsc::unbounded_channel();
        AppState::new(kube, metrics, alerts, rx, cmd_tx, true)
    }

    fn pod(name: &str, namespace: &str) -> PodSummary {
        PodSummary {
            name: name.to_string(),
            namespace: namespace.to_string(),
            status: PodPhase::Running,
            ready: "1/1".to_string(),
            restarts: 0,
            node: Some("node-1".to_string()),
            age_secs: 60,
            containers: Vec::new(),
            ip: None,
            labels: std::collections::BTreeMap::new(),
        }
    }

    #[test]
    fn update_namespaces_populates_names_and_summaries() {
        let mut state = test_state();
        state.apply(Update::Namespaces(vec![
            NamespaceSummary {
                name: "default".to_string(),
                status: "Active".to_string(),
                age_secs: 100,
            },
            NamespaceSummary {
                name: "kube-system".to_string(),
                status: "Active".to_string(),
                age_secs: 200,
            },
        ]));

        assert_eq!(state.available_namespaces, vec!["default", "kube-system"]);
        assert_eq!(state.namespaces.len(), 2);
    }

    #[test]
    fn cycle_namespace_wraps_to_none() {
        let mut state = test_state();
        state.cycle_namespace();
        assert_eq!(state.selected_namespace.as_deref(), Some("default"));

        state.selected_namespace = None;
        state.available_namespaces = vec!["default".to_string(), "prod".to_string()];

        state.cycle_namespace();
        assert_eq!(state.selected_namespace.as_deref(), Some("default"));
        state.cycle_namespace();
        assert_eq!(state.selected_namespace.as_deref(), Some("prod"));
        state.cycle_namespace();
        assert_eq!(state.selected_namespace, None);
    }

    #[test]
    fn pods_in_namespace_filters_exact_namespace() {
        let mut state = test_state();
        state.pods = vec![
            pod("web-1", "default"),
            pod("coredns", "kube-system"),
            pod("web-2", "default"),
        ];

        let names: Vec<_> = state
            .pods_in_namespace("default")
            .map(|p| p.name.as_str())
            .collect();
        assert_eq!(names, vec!["web-1", "web-2"]);
    }

    #[test]
    fn filtered_events_respects_namespace_warnings_and_query() {
        let mut state = test_state();
        state.events = vec![
            EventSummary {
                name: "ev-1".to_string(),
                namespace: "default".to_string(),
                event_type: EventType::Normal,
                reason: "Scheduled".to_string(),
                object: "Pod/web-1".to_string(),
                message: "Successfully assigned default/web-1".to_string(),
                source: "default-scheduler".to_string(),
                count: 1,
                age_secs: 10,
            },
            EventSummary {
                name: "ev-2".to_string(),
                namespace: "default".to_string(),
                event_type: EventType::Warning,
                reason: "BackOff".to_string(),
                object: "Pod/web-2".to_string(),
                message: "Back-off restarting failed container".to_string(),
                source: "kubelet".to_string(),
                count: 3,
                age_secs: 5,
            },
            EventSummary {
                name: "ev-3".to_string(),
                namespace: "kube-system".to_string(),
                event_type: EventType::Warning,
                reason: "FailedMount".to_string(),
                object: "Pod/coredns".to_string(),
                message: "MountVolume.SetUp failed".to_string(),
                source: "kubelet".to_string(),
                count: 2,
                age_secs: 15,
            },
        ];

        state.selected_namespace = Some("default".to_string());
        assert_eq!(state.filtered_events().count(), 2);

        state.events_warnings_only = true;
        let warnings: Vec<_> = state.filtered_events().map(|e| e.name.as_str()).collect();
        assert_eq!(warnings, vec!["ev-2"]);

        state.selected_namespace = None;
        state.search_query = "mount".to_string();
        let searched: Vec<_> = state.filtered_events().map(|e| e.name.as_str()).collect();
        assert_eq!(searched, vec!["ev-3"]);

        state.selected_event = Some(("default".to_string(), "ev-2".to_string()));
        assert_eq!(
            state.selected_event_summary().map(|e| e.reason.as_str()),
            Some("BackOff")
        );
        state.selected_event = Some(("default".to_string(), "missing".to_string()));
        assert!(state.selected_event_summary().is_none());
    }
}
