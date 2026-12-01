//! Application state shared across all Rune views.
//!
//! Follows the Rune pattern: a single state struct mutated by event handlers;
//! Rune diffs and re-renders on each mutation.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc;

use rune::TextEdit;
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc as tokio_mpsc;

use crate::{
    alerting::{Alert, AlertManager},
    app_logs::AppLogLine,
    config::ThemeMode,
    kube_client::{
        KubeClient,
        deployments::DeploymentSummary,
        events::{EventSummary, EventType},
        logs::LogLine,
        namespaces::NamespaceSummary,
        nodes::NodeSummary,
        pods::{ContainerSummary, PodSummary},
        services::ServiceSummary,
        volumes::{PvSummary, PvcSummary},
    },
    metrics::{MetricsCollector, MetricsSnapshot},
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
    Metrics,
    Logs,
    AppLogs,
    Events,
    Alerts,
}

impl NavTab {
    /// Tabs in sidebar order.
    pub const ALL: [NavTab; 12] = [
        NavTab::Overview,
        NavTab::Nodes,
        NavTab::Namespaces,
        NavTab::Pods,
        NavTab::Deployments,
        NavTab::Services,
        NavTab::Volumes,
        NavTab::Metrics,
        NavTab::Logs,
        NavTab::AppLogs,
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
            NavTab::Metrics => "Metrics",
            NavTab::Logs => "Logs",
            NavTab::AppLogs => "App Logs",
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
    /// Whether the namespace picker overlay is open.
    pub ns_menu_open: bool,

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
    /// Container followed in the Logs tab; `None` means the pod default.
    pub log_container: Option<String>,
    /// Read the previous instance's logs (the one before the last restart).
    pub log_previous: bool,

    // --- alerts ---
    pub active_alerts: Vec<Alert>,

    // --- UI state ---
    pub app_title: String,
    pub dark: bool,
    /// Where a theme toggle is persisted; `None` keeps it in memory only.
    pub theme_state_path: Option<PathBuf>,
    pub loading: bool,
    pub error_message: Option<String>,
    pub search_query: String,
    /// Editable buffer behind the top-bar search field.
    pub search_edit: TextEdit,
    /// Latest metrics snapshot pushed by the worker.
    pub metrics_snapshot: MetricsSnapshot,
    /// Application logs captured from `tracing` (App Logs tab).
    pub app_log_lines: Vec<AppLogLine>,
    /// Buffer revision the lines above were copied from.
    pub app_logs_rev: u64,
    pub events_warnings_only: bool,
    pub deploy_dialog: Option<DeployDialogState>,
    /// Open "read file from container" dialog.
    pub file_dialog: Option<FileDialogState>,
    /// Path typed in that dialog; kept outside it so the text input never
    /// points into a dialog that may have closed.
    pub file_path_edit: TextEdit,
    pub confirm_dialog: Option<ConfirmDialogState>,
}

/// State for the deploy-manifest dialog.
#[derive(Debug, Clone)]
pub struct DeployDialogState {
    pub yaml_text: TextEdit,
    pub target_namespace: String,
    pub error: Option<String>,
}

impl DeployDialogState {
    /// Open an empty YAML editor targeting `namespace`.
    pub fn new(namespace: impl Into<String>) -> Self {
        Self {
            yaml_text: TextEdit::default(),
            target_namespace: namespace.into(),
            error: None,
        }
    }
}

/// State for the "read a file inside the container" dialog.
#[derive(Debug, Clone)]
pub struct FileDialogState {
    pub namespace: String,
    pub pod: String,
    pub container: String,
    /// File content, once read.
    pub output: Option<String>,
    pub error: Option<String>,
    pub loading: bool,
}

impl FileDialogState {
    /// Open the dialog for one container.
    pub fn new(
        namespace: impl Into<String>,
        pod: impl Into<String>,
        container: impl Into<String>,
    ) -> Self {
        Self {
            namespace: namespace.into(),
            pod: pod.into(),
            container: container.into(),
            output: None,
            error: None,
            loading: false,
        }
    }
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
        previous: bool,
    },
    /// Read a file from the container's filesystem via exec.
    ReadContainerFile {
        namespace: String,
        pod: String,
        container: String,
        path: String,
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
            ns_menu_open: false,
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
            log_container: None,
            log_previous: false,
            active_alerts: Vec::new(),
            app_title: crate::config::default_window_title(),
            dark,
            theme_state_path: None,
            loading: false,
            error_message: None,
            search_query: String::new(),
            search_edit: TextEdit::default(),
            metrics_snapshot: MetricsSnapshot::default(),
            app_log_lines: Vec::new(),
            app_logs_rev: 0,
            events_warnings_only: false,
            deploy_dialog: None,
            file_dialog: None,
            file_path_edit: TextEdit::default(),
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
            Update::Metrics(snapshot) => self.metrics_snapshot = snapshot,
            Update::ManifestError {
                namespace,
                yaml,
                message,
            } => {
                // Reopen the editor with the text intact so the user can fix it.
                self.deploy_dialog = Some(DeployDialogState {
                    yaml_text: TextEdit::new(yaml),
                    target_namespace: namespace,
                    error: Some(message),
                });
                self.loading = false;
            }
            Update::LogLines(lines) => {
                self.log_lines.extend(lines);
                // Keep the buffer bounded; the view sticks to the tail.
                let excess = self.log_lines.len().saturating_sub(5_000);
                if excess > 0 {
                    self.log_lines.drain(..excess);
                }
            }
            Update::LogStreamEnded => self.log_streaming = false,
            Update::ContainerFile(content) => {
                if let Some(dialog) = &mut self.file_dialog {
                    dialog.output = Some(content);
                    dialog.error = None;
                    dialog.loading = false;
                }
            }
            Update::ContainerFileError(message) => {
                if let Some(dialog) = &mut self.file_dialog {
                    dialog.error = Some(message);
                    dialog.loading = false;
                }
            }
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

    /// Set the namespace filter and close the picker.
    pub fn select_namespace(&mut self, namespace: Option<String>) {
        self.selected_namespace = namespace;
        self.ns_menu_open = false;
    }

    /// Flip between the dark and light palettes at runtime.
    ///
    /// When a state path is configured the choice is written to disk, so it
    /// survives a restart. Without one (as in tests) it stays in memory.
    pub fn toggle_theme(&mut self) {
        self.dark = !self.dark;
        if let Some(path) = &self.theme_state_path {
            let mode = if self.dark {
                ThemeMode::Dark
            } else {
                ThemeMode::Light
            };
            if let Err(error) = crate::config::save_theme_preference_to(path, mode) {
                tracing::warn!(%error, "failed to save theme preference");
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

    /// Containers of the pod currently followed in the Logs tab.
    pub fn log_pod_containers(&self) -> &[ContainerSummary] {
        self.log_pod()
            .map(|p| p.containers.as_slice())
            .unwrap_or(&[])
    }

    /// Init containers of the pod currently followed in the Logs tab.
    pub fn log_pod_init_containers(&self) -> &[ContainerSummary] {
        self.log_pod()
            .map(|p| p.init_containers.as_slice())
            .unwrap_or(&[])
    }

    /// The pod currently followed in the Logs tab, if still in the list.
    fn log_pod(&self) -> Option<&PodSummary> {
        let subject = self.selected_pod.as_deref()?;
        self.pods
            .iter()
            .find(|p| format!("{}/{}", p.namespace, p.name) == subject)
    }

    /// Switch the log stream to `container` (`None` = the pod default).
    ///
    /// Restarts the stream from scratch so lines from the previous container
    /// do not mix with the new ones.
    pub fn follow_container(&mut self, container: Option<String>) {
        self.restart_log_stream(container);
    }

    /// Flip between the current and the previous container instance.
    ///
    /// Previous logs are what you need after a crash: the instance that died
    /// is no longer writing, so the live stream would show nothing.
    pub fn toggle_previous_logs(&mut self) {
        self.log_previous = !self.log_previous;
        let container = self.log_container.clone();
        self.restart_log_stream(container);
    }

    /// Restart the stream for `container`, keeping the instance choice.
    fn restart_log_stream(&mut self, container: Option<String>) {
        let Some(subject) = self.selected_pod.clone() else {
            return;
        };
        let Some((namespace, pod)) = subject.split_once('/') else {
            return;
        };
        self.log_container = container.clone();
        self.log_lines.clear();
        self.log_streaming = true;
        self.dispatch(UiEvent::StreamLogs {
            namespace: namespace.to_string(),
            pod: pod.to_string(),
            container,
            previous: self.log_previous,
        });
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

    /// Filter deployments by the selected namespace.
    pub fn filtered_deployments(&self) -> impl Iterator<Item = &DeploymentSummary> {
        let ns = self.selected_namespace.as_deref();
        self.deployments
            .iter()
            .filter(move |d| ns.is_none_or(|n| d.namespace == n))
    }

    /// Filter services by the selected namespace.
    pub fn filtered_services(&self) -> impl Iterator<Item = &ServiceSummary> {
        let ns = self.selected_namespace.as_deref();
        self.services
            .iter()
            .filter(move |s| ns.is_none_or(|n| s.namespace == n))
    }

    /// Filter persistent volume claims by the selected namespace.
    pub fn filtered_pvcs(&self) -> impl Iterator<Item = &PvcSummary> {
        let ns = self.selected_namespace.as_deref();
        self.pvcs
            .iter()
            .filter(move |p| ns.is_none_or(|n| p.namespace == n))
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
        test_state_with_commands().0
    }

    fn test_state_with_commands() -> (AppState, tokio_mpsc::UnboundedReceiver<UiEvent>) {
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
        let (cmd_tx, cmd_rx) = tokio_mpsc::unbounded_channel();
        (
            AppState::new(kube, metrics, alerts, rx, cmd_tx, true),
            cmd_rx,
        )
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
            init_containers: Vec::new(),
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
    fn manifest_error_reopens_editor_with_text() {
        let mut state = test_state();
        state.apply(Update::ManifestError {
            namespace: "prod".to_string(),
            yaml: "kind: Deployment".to_string(),
            message: "invalid manifest".to_string(),
        });

        let dialog = state.deploy_dialog.expect("editor reopens on failure");
        assert_eq!(dialog.target_namespace, "prod");
        assert_eq!(dialog.yaml_text.text, "kind: Deployment");
        assert_eq!(dialog.error.as_deref(), Some("invalid manifest"));
    }

    #[test]
    fn container_file_updates_the_open_dialog() {
        let mut state = test_state();
        state.file_dialog = Some(FileDialogState::new("default", "web-0", "app"));
        state.file_dialog.as_mut().expect("dialog").loading = true;

        state.apply(Update::ContainerFile("hello".to_string()));

        let dialog = state.file_dialog.as_ref().expect("dialog stays open");
        assert_eq!(dialog.output.as_deref(), Some("hello"));
        assert_eq!(dialog.error, None);
        assert!(!dialog.loading);

        state.apply(Update::ContainerFileError("no such file".to_string()));
        let dialog = state.file_dialog.as_ref().expect("dialog stays open");
        assert_eq!(dialog.error.as_deref(), Some("no such file"));
        assert!(!dialog.loading);
    }

    #[test]
    fn select_namespace_sets_filter_and_closes_menu() {
        let mut state = test_state();
        state.ns_menu_open = true;
        state.select_namespace(Some("prod".to_string()));
        assert_eq!(state.selected_namespace.as_deref(), Some("prod"));
        assert!(!state.ns_menu_open);

        state.ns_menu_open = true;
        state.select_namespace(None);
        assert_eq!(state.selected_namespace, None);
        assert!(!state.ns_menu_open);
    }

    #[test]
    fn toggle_theme_flips_palette() {
        let mut state = test_state();
        let initial = state.dark;
        state.toggle_theme();
        assert_eq!(state.dark, !initial);
        state.toggle_theme();
        assert_eq!(state.dark, initial);
    }

    #[test]
    fn toggle_theme_persists_to_the_state_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ui-state.toml");
        let mut state = test_state();
        state.theme_state_path = Some(path.clone());
        state.dark = true;

        state.toggle_theme();

        assert!(!state.dark);
        assert_eq!(
            crate::config::load_theme_preference_from(&path),
            Some(ThemeMode::Light)
        );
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

    #[test]
    fn filtered_namespaced_lists_respect_selection() {
        let mut state = test_state();
        state.deployments = vec![
            DeploymentSummary {
                name: "web".to_string(),
                namespace: "default".to_string(),
                replicas: 2,
                ready_replicas: 2,
                available_replicas: 2,
                updated_replicas: 2,
                strategy: "RollingUpdate".to_string(),
                image: "nginx:1".to_string(),
                age_secs: 60,
                conditions: Vec::new(),
                labels: std::collections::BTreeMap::new(),
            },
            DeploymentSummary {
                name: "coredns".to_string(),
                namespace: "kube-system".to_string(),
                replicas: 1,
                ready_replicas: 1,
                available_replicas: 1,
                updated_replicas: 1,
                strategy: "RollingUpdate".to_string(),
                image: "coredns:1".to_string(),
                age_secs: 60,
                conditions: Vec::new(),
                labels: std::collections::BTreeMap::new(),
            },
        ];
        state.services = vec![
            ServiceSummary {
                name: "web".to_string(),
                namespace: "default".to_string(),
                service_type: "ClusterIP".to_string(),
                cluster_ip: Some("10.0.0.1".to_string()),
                external_ip: None,
                ports: Vec::new(),
                selector: std::collections::BTreeMap::new(),
                age_secs: 60,
            },
            ServiceSummary {
                name: "kube-dns".to_string(),
                namespace: "kube-system".to_string(),
                service_type: "ClusterIP".to_string(),
                cluster_ip: Some("10.0.0.2".to_string()),
                external_ip: None,
                ports: Vec::new(),
                selector: std::collections::BTreeMap::new(),
                age_secs: 60,
            },
        ];
        state.pvcs = vec![
            PvcSummary {
                name: "data".to_string(),
                namespace: "default".to_string(),
                status: "Bound".to_string(),
                volume: None,
                capacity: None,
                access_modes: Vec::new(),
                storage_class: None,
                age_secs: 60,
            },
            PvcSummary {
                name: "cache".to_string(),
                namespace: "prod".to_string(),
                status: "Bound".to_string(),
                volume: None,
                capacity: None,
                access_modes: Vec::new(),
                storage_class: None,
                age_secs: 60,
            },
        ];

        assert_eq!(state.filtered_deployments().count(), 2);
        assert_eq!(state.filtered_services().count(), 2);
        assert_eq!(state.filtered_pvcs().count(), 2);

        state.selected_namespace = Some("default".to_string());
        let deployments: Vec<_> = state
            .filtered_deployments()
            .map(|d| d.name.as_str())
            .collect();
        let services: Vec<_> = state.filtered_services().map(|s| s.name.as_str()).collect();
        let pvcs: Vec<_> = state.filtered_pvcs().map(|p| p.name.as_str()).collect();
        assert_eq!(deployments, vec!["web"]);
        assert_eq!(services, vec!["web"]);
        assert_eq!(pvcs, vec!["data"]);

        state.selected_namespace = Some("prod".to_string());
        assert_eq!(state.filtered_deployments().count(), 0);
        assert_eq!(state.filtered_services().count(), 0);
        assert_eq!(state.filtered_pvcs().count(), 1);
    }

    fn container(name: &str) -> ContainerSummary {
        ContainerSummary {
            name: name.to_string(),
            image: "nginx:latest".to_string(),
            ready: true,
            restarts: 0,
            state: crate::kube_client::pods::ContainerState::Running,
            cpu_request: None,
            memory_request: None,
            cpu_limit: None,
            memory_limit: None,
        }
    }

    #[test]
    fn log_pod_containers_matches_the_selected_pod() {
        let mut state = test_state();
        let mut web = pod("web-0", "default");
        web.containers = vec![container("app"), container("sidecar")];
        state.pods = vec![web, pod("api-0", "default")];

        state.selected_pod = None;
        assert!(state.log_pod_containers().is_empty());

        state.selected_pod = Some("default/web-0".to_string());
        let names: Vec<_> = state
            .log_pod_containers()
            .iter()
            .map(|c| c.name.as_str())
            .collect();
        assert_eq!(names, vec!["app", "sidecar"]);
    }

    #[test]
    fn follow_container_restarts_the_stream_for_that_container() {
        use crate::kube_client::logs::LogLevel;

        let (mut state, mut commands) = test_state_with_commands();
        state.selected_pod = Some("default/web-0".to_string());
        state.log_container = Some("app".to_string());
        state.log_streaming = false;
        state.log_lines.push(LogLine {
            container: "app".to_string(),
            line: "old line".to_string(),
            level: LogLevel::Info,
        });

        state.follow_container(Some("sidecar".to_string()));

        assert_eq!(state.log_container.as_deref(), Some("sidecar"));
        assert!(state.log_streaming);
        assert!(state.log_lines.is_empty());
        match commands.try_recv().expect("expected a StreamLogs command") {
            UiEvent::StreamLogs {
                namespace,
                pod,
                container,
                previous,
            } => {
                assert_eq!(namespace, "default");
                assert_eq!(pod, "web-0");
                assert_eq!(container.as_deref(), Some("sidecar"));
                assert!(!previous);
            }
            other => panic!("unexpected event: {other:?}"),
        }
    }

    #[test]
    fn log_pod_init_containers_matches_the_selected_pod() {
        let mut state = test_state();
        let mut web = pod("web-0", "default");
        web.containers = vec![container("app")];
        web.init_containers = vec![container("migrate")];
        state.pods = vec![web];

        state.selected_pod = Some("default/web-0".to_string());
        let names: Vec<_> = state
            .log_pod_init_containers()
            .iter()
            .map(|c| c.name.as_str())
            .collect();
        assert_eq!(names, vec!["migrate"]);

        state.selected_pod = Some("default/missing".to_string());
        assert!(state.log_pod_init_containers().is_empty());
    }

    #[test]
    fn toggle_previous_logs_restarts_stream_for_previous_instance() {
        let (mut state, mut commands) = test_state_with_commands();
        state.selected_pod = Some("default/web-0".to_string());
        state.log_container = Some("app".to_string());
        assert!(!state.log_previous);

        state.toggle_previous_logs();

        assert!(state.log_previous);
        match commands.try_recv().expect("expected a StreamLogs command") {
            UiEvent::StreamLogs {
                container,
                previous,
                ..
            } => {
                assert_eq!(container.as_deref(), Some("app"));
                assert!(previous);
            }
            other => panic!("unexpected event: {other:?}"),
        }

        state.toggle_previous_logs();
        assert!(!state.log_previous);
    }
}
