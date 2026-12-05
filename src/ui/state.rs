//! Application state shared across all Rune views.
//!
//! Follows the Rune pattern: a single state struct mutated by event handlers;
//! Rune diffs and re-renders on each mutation.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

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
        gateway::{GatewaySummary, HttpRouteSummary},
        logs::LogLine,
        namespaces::NamespaceSummary,
        networking::{EndpointSummary, IngressBackend, IngressSummary},
        networkpolicies::NetworkPolicySummary,
        nodes::NodeSummary,
        pods::{ContainerSummary, PodDetail, PodSummary},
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
    Ingresses,
    Endpoints,
    NetworkPolicies,
    Volumes,
    Metrics,
    Logs,
    AppLogs,
    Events,
    Alerts,
    Gateways,
    HttpRoutes,
}

impl NavTab {
    /// Tabs in sidebar order.
    ///
    /// `Gateways` and `HttpRoutes` only render when the cluster exposes the
    /// Gateway API; see [`NavTab::needs_gateway_api`].
    pub const ALL: [NavTab; 17] = [
        NavTab::Overview,
        NavTab::Nodes,
        NavTab::Namespaces,
        NavTab::Pods,
        NavTab::Deployments,
        NavTab::Services,
        NavTab::Ingresses,
        NavTab::Endpoints,
        NavTab::NetworkPolicies,
        NavTab::Volumes,
        NavTab::Metrics,
        NavTab::Logs,
        NavTab::AppLogs,
        NavTab::Events,
        NavTab::Alerts,
        NavTab::Gateways,
        NavTab::HttpRoutes,
    ];

    pub fn label(self) -> &'static str {
        match self {
            NavTab::Overview => "Overview",
            NavTab::Nodes => "Nodes",
            NavTab::Namespaces => "Namespaces",
            NavTab::Pods => "Pods",
            NavTab::Deployments => "Deployments",
            NavTab::Services => "Services",
            NavTab::Ingresses => "Ingresses",
            NavTab::Endpoints => "Endpoints",
            NavTab::NetworkPolicies => "Network Policies",
            NavTab::Volumes => "Volumes",
            NavTab::Metrics => "Metrics",
            NavTab::Logs => "Logs",
            NavTab::AppLogs => "App Logs",
            NavTab::Events => "Events",
            NavTab::Alerts => "Alerts",
            NavTab::Gateways => "Gateways",
            NavTab::HttpRoutes => "HTTP Routes",
        }
    }

    /// Tabs that only make sense when the Gateway API CRDs are installed.
    pub fn needs_gateway_api(self) -> bool {
        matches!(self, NavTab::Gateways | NavTab::HttpRoutes)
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
    /// Whether the "new namespace" inline form is open.
    pub ns_create_open: bool,
    /// Name typed in that form; kept outside it so the input never points into
    /// a dialog that may have closed.
    pub ns_name_edit: TextEdit,

    // --- resource lists ---
    pub namespaces: Vec<NamespaceSummary>,
    pub nodes: Vec<NodeSummary>,
    pub pods: Vec<PodSummary>,
    pub deployments: Vec<DeploymentSummary>,
    pub services: Vec<ServiceSummary>,
    pub ingresses: Vec<IngressSummary>,
    pub endpoints: Vec<EndpointSummary>,
    pub network_policies: Vec<NetworkPolicySummary>,
    pub pvs: Vec<PvSummary>,
    pub pvcs: Vec<PvcSummary>,
    pub events: Vec<EventSummary>,

    // --- Gateway API (optional; empty when the CRDs are absent) ---
    pub gateways: Vec<GatewaySummary>,
    pub http_routes: Vec<HttpRouteSummary>,
    pub gateway_api: bool,

    // --- detail panel ---
    pub selected_pod: Option<String>,
    pub selected_event: Option<(String, String)>,
    /// Ingress shown in the detail panel, as `(namespace, name)`.
    pub selected_ingress: Option<(String, String)>,
    /// NetworkPolicy shown in the detail panel, as `(namespace, name)`.
    pub selected_network_policy: Option<(String, String)>,
    /// Pod shown in the Pods detail panel, as `(namespace, name)`.
    pub selected_pod_detail: Option<(String, String)>,
    /// Fetched detail for that pod; `None` while loading or when closed.
    pub pod_detail: Option<PodDetail>,
    pub pod_detail_loading: bool,
    /// Whether the panel shows the manifest instead of the describe view.
    pub pod_detail_manifest: bool,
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
    /// Transient action results shown in the corner.
    pub toasts: Vec<ToastItem>,
    next_toast_id: u64,
}

/// One transient notification: the result of a cluster action.
#[derive(Debug, Clone)]
pub struct ToastItem {
    pub id: u64,
    pub title: String,
    pub detail: Option<String>,
    /// Success (true) or failure (false), used to pick the icon colour.
    pub ok: bool,
    pub at: Instant,
}

/// How long a toast stays on screen.
pub const TOAST_TTL: Duration = Duration::from_secs(6);
/// How many toasts are kept at once.
const TOAST_LIMIT: usize = 4;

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
    DeleteDeployment { namespace: String, name: String },
    RestartDeployment { namespace: String, name: String },
    CordonNode { name: String },
    UncordonNode { name: String },
    DeleteNamespace { name: String },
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
    /// Fetch a pod's describe data and manifest for the detail panel.
    LoadPodDetail {
        namespace: String,
        name: String,
    },
    /// Delete a deployment together with the pods it owns.
    DeleteDeployment {
        namespace: String,
        name: String,
    },
    CordonNode {
        name: String,
    },
    UncordonNode {
        name: String,
    },
    /// Create an empty namespace.
    CreateNamespace {
        name: String,
    },
    /// Delete a namespace and everything inside it.
    DeleteNamespace {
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
            ns_create_open: false,
            ns_name_edit: TextEdit::default(),
            namespaces: Vec::new(),
            nodes: Vec::new(),
            pods: Vec::new(),
            deployments: Vec::new(),
            services: Vec::new(),
            ingresses: Vec::new(),
            endpoints: Vec::new(),
            network_policies: Vec::new(),
            gateways: Vec::new(),
            http_routes: Vec::new(),
            gateway_api: false,
            pvs: Vec::new(),
            pvcs: Vec::new(),
            events: Vec::new(),
            selected_pod: None,
            selected_event: None,
            selected_ingress: None,
            selected_network_policy: None,
            selected_pod_detail: None,
            pod_detail: None,
            pod_detail_loading: false,
            pod_detail_manifest: false,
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
            toasts: Vec::new(),
            next_toast_id: 0,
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
                // A deleted namespace must not stay selected: its pods are gone.
                if let Some(selected) = &self.selected_namespace
                    && !self.available_namespaces.contains(selected)
                {
                    self.selected_namespace = None;
                }
            }
            Update::Nodes(nodes) => self.nodes = nodes,
            Update::Pods(pods) => {
                self.pods = pods;
                // A pod that left the list must not keep the panel open.
                if let Some((ns, name)) = &self.selected_pod_detail
                    && !self
                        .pods
                        .iter()
                        .any(|p| &p.namespace == ns && &p.name == name)
                {
                    self.selected_pod_detail = None;
                    self.pod_detail = None;
                    self.pod_detail_loading = false;
                }
            }
            Update::Deployments(deployments) => self.deployments = deployments,
            Update::Services(services) => self.services = services,
            Update::Ingresses(ingresses) => {
                self.ingresses = ingresses;
                // A deleted ingress must not keep the detail panel open.
                if let Some((ns, name)) = &self.selected_ingress
                    && !self
                        .ingresses
                        .iter()
                        .any(|i| &i.namespace == ns && &i.name == name)
                {
                    self.selected_ingress = None;
                }
            }
            Update::Endpoints(endpoints) => self.endpoints = endpoints,
            Update::NetworkPolicies(policies) => {
                self.network_policies = policies;
                // A deleted policy must not keep the detail panel open.
                if let Some((ns, name)) = &self.selected_network_policy
                    && !self
                        .network_policies
                        .iter()
                        .any(|p| &p.namespace == ns && &p.name == name)
                {
                    self.selected_network_policy = None;
                }
            }
            Update::GatewayApiSupported(supported) => {
                self.gateway_api = supported;
                // Leaving a hidden tab selected would render nothing.
                if !supported && self.active_tab.needs_gateway_api() {
                    self.active_tab = NavTab::Overview;
                }
            }
            Update::Gateways(gateways) => self.gateways = gateways,
            Update::HttpRoutes(routes) => self.http_routes = routes,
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
            Update::PodDetail(detail) => {
                self.pod_detail_loading = false;
                // A response for a pod the user already navigated away from is
                // stale: the panel must not show the previous pod's data.
                if self.selected_pod_detail.as_ref()
                    == Some(&(detail.namespace.clone(), detail.name.clone()))
                {
                    self.pod_detail = Some(*detail);
                }
            }
            Update::PodDetailFailed(message) => {
                self.pod_detail_loading = false;
                self.error_message = Some(message);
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
            Update::ActionDone(message) => {
                self.push_toast(true, message);
                self.error_message = None;
            }
            Update::ActionFailed(message) => {
                self.push_toast(false, message.clone());
                self.error_message = Some(message);
                self.loading = false;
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

    /// Open the detail panel for a pod and fetch its manifest.
    pub fn open_pod_detail(&mut self, namespace: &str, name: &str) {
        self.selected_pod_detail = Some((namespace.to_string(), name.to_string()));
        self.pod_detail = None;
        self.pod_detail_loading = true;
        self.dispatch(UiEvent::LoadPodDetail {
            namespace: namespace.to_string(),
            name: name.to_string(),
        });
    }

    /// Close the pod detail panel.
    pub fn close_pod_detail(&mut self) {
        self.selected_pod_detail = None;
        self.pod_detail = None;
        self.pod_detail_loading = false;
    }

    /// Push a toast with the outcome of an action, keeping only the newest few.
    pub fn push_toast(&mut self, ok: bool, title: impl Into<String>) {
        self.prune_toasts();
        self.next_toast_id += 1;
        let id = self.next_toast_id;
        self.toasts.push(ToastItem {
            id,
            title: title.into(),
            detail: None,
            ok,
            at: Instant::now(),
        });
        if self.toasts.len() > TOAST_LIMIT {
            let overflow = self.toasts.len() - TOAST_LIMIT;
            self.toasts.drain(..overflow);
        }
    }

    /// Drop toasts that outlived [`TOAST_TTL`].
    pub fn prune_toasts(&mut self) {
        let now = Instant::now();
        self.toasts
            .retain(|toast| now.duration_since(toast.at) < TOAST_TTL);
    }

    /// Dismiss a single toast by id.
    pub fn dismiss_toast(&mut self, id: u64) {
        self.toasts.retain(|toast| toast.id != id);
    }

    /// Set the namespace filter and close the picker.
    ///
    /// The pod detail panel closes with it: it would otherwise keep showing a
    /// pod from a namespace that is no longer selected.
    pub fn select_namespace(&mut self, namespace: Option<String>) {
        if self.selected_namespace != namespace {
            self.close_pod_detail();
        }
        self.selected_namespace = namespace;
        self.ns_menu_open = false;
        self.persist_ui_state();
    }

    /// Open the inline "new namespace" form with a clean buffer.
    pub fn open_namespace_form(&mut self) {
        self.ns_name_edit = TextEdit::default();
        self.ns_create_open = true;
        self.ns_menu_open = false;
    }

    /// Close the form and drop whatever was typed.
    pub fn close_namespace_form(&mut self) {
        self.ns_create_open = false;
        self.ns_name_edit = TextEdit::default();
    }

    /// Create the namespace named in the form.
    ///
    /// An empty name is rejected here instead of round-tripping to the API
    /// server, which would answer with a generic message.
    pub fn create_namespace(&mut self) {
        let name = self.ns_name_edit.text.trim().to_string();
        if name.is_empty() {
            self.error_message = Some("Namespace name cannot be empty.".into());
            return;
        }
        self.close_namespace_form();
        self.dispatch(UiEvent::CreateNamespace { name });
    }

    /// Flip between the dark and light palettes at runtime.
    ///
    /// When a state path is configured the choice is written to disk, so it
    /// survives a restart. Without one (as in tests) it stays in memory.
    pub fn toggle_theme(&mut self) {
        self.dark = !self.dark;
        self.persist_ui_state();
    }

    /// Write the runtime UI preferences next to the config file.
    ///
    /// The file holds both the theme and the namespace filter, so it is always
    /// rewritten as a whole.
    fn persist_ui_state(&self) {
        let Some(path) = &self.theme_state_path else {
            return;
        };
        let mode = if self.dark {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        };
        if let Err(error) =
            crate::config::save_ui_state_to(path, mode, self.selected_namespace.as_deref())
        {
            tracing::warn!(%error, "failed to save UI state");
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

    /// Filter deployments by namespace and search query (name, namespace, image).
    pub fn filtered_deployments(&self) -> impl Iterator<Item = &DeploymentSummary> {
        let ns = self.selected_namespace.as_deref();
        let q = self.search_query.to_lowercase();
        self.deployments.iter().filter(move |d| {
            let ns_match = ns.is_none_or(|n| d.namespace == n);
            let q_match = q.is_empty()
                || d.name.to_lowercase().contains(&q)
                || d.namespace.to_lowercase().contains(&q)
                || d.image.to_lowercase().contains(&q);
            ns_match && q_match
        })
    }

    /// Filter services by namespace and search query (name, namespace, type).
    pub fn filtered_services(&self) -> impl Iterator<Item = &ServiceSummary> {
        let ns = self.selected_namespace.as_deref();
        let q = self.search_query.to_lowercase();
        self.services.iter().filter(move |s| {
            let ns_match = ns.is_none_or(|n| s.namespace == n);
            let q_match = q.is_empty()
                || s.name.to_lowercase().contains(&q)
                || s.namespace.to_lowercase().contains(&q)
                || s.service_type.to_lowercase().contains(&q);
            ns_match && q_match
        })
    }

    /// Filter ingresses by namespace and search query (name, namespace, hosts,
    /// class, backend services).
    pub fn filtered_ingresses(&self) -> impl Iterator<Item = &IngressSummary> {
        let ns = self.selected_namespace.as_deref();
        let q = self.search_query.to_lowercase();
        self.ingresses.iter().filter(move |i| {
            let ns_match = ns.is_none_or(|n| i.namespace == n);
            let q_match = q.is_empty()
                || i.name.to_lowercase().contains(&q)
                || i.namespace.to_lowercase().contains(&q)
                || i.hosts.iter().any(|host| host.to_lowercase().contains(&q))
                || i.class
                    .as_ref()
                    .is_some_and(|class| class.to_lowercase().contains(&q))
                || i.backends().any(|backend| {
                    backend
                        .service
                        .as_ref()
                        .is_some_and(|service| service.to_lowercase().contains(&q))
                });
            ns_match && q_match
        })
    }

    /// Filter endpoints by namespace and search query (service name).
    pub fn filtered_endpoints(&self) -> impl Iterator<Item = &EndpointSummary> {
        let ns = self.selected_namespace.as_deref();
        let q = self.search_query.to_lowercase();
        self.endpoints.iter().filter(move |e| {
            let ns_match = ns.is_none_or(|n| e.namespace == n);
            let q_match = q.is_empty()
                || e.service.to_lowercase().contains(&q)
                || e.namespace.to_lowercase().contains(&q);
            ns_match && q_match
        })
    }

    /// Filter NetworkPolicies by namespace and search query.
    pub fn filtered_network_policies(&self) -> impl Iterator<Item = &NetworkPolicySummary> {
        let ns = self.selected_namespace.as_deref();
        let q = self.search_query.to_lowercase();
        self.network_policies.iter().filter(move |p| {
            let ns_match = ns.is_none_or(|n| p.namespace == n);
            let q_match = q.is_empty()
                || p.name.to_lowercase().contains(&q)
                || p.namespace.to_lowercase().contains(&q)
                || p.pod_selector.describe().to_lowercase().contains(&q)
                || p.policy_types
                    .iter()
                    .any(|policy_type| policy_type.to_lowercase().contains(&q));
            ns_match && q_match
        })
    }

    /// Filter Gateway API gateways by namespace and search query.
    pub fn filtered_gateways(&self) -> impl Iterator<Item = &GatewaySummary> {
        let ns = self.selected_namespace.as_deref();
        let q = self.search_query.to_lowercase();
        self.gateways.iter().filter(move |g| {
            let ns_match = ns.is_none_or(|n| g.namespace == n);
            let q_match = q.is_empty()
                || g.name.to_lowercase().contains(&q)
                || g.namespace.to_lowercase().contains(&q)
                || g.class
                    .as_ref()
                    .is_some_and(|class| class.to_lowercase().contains(&q))
                || g.listeners
                    .iter()
                    .any(|listener| listener.to_lowercase().contains(&q));
            ns_match && q_match
        })
    }

    /// Filter HTTPRoutes by namespace and search query.
    pub fn filtered_http_routes(&self) -> impl Iterator<Item = &HttpRouteSummary> {
        let ns = self.selected_namespace.as_deref();
        let q = self.search_query.to_lowercase();
        self.http_routes.iter().filter(move |r| {
            let ns_match = ns.is_none_or(|n| r.namespace == n);
            let q_match = q.is_empty()
                || r.name.to_lowercase().contains(&q)
                || r.namespace.to_lowercase().contains(&q)
                || r.hostnames
                    .iter()
                    .any(|host| host.to_lowercase().contains(&q))
                || r.parents
                    .iter()
                    .any(|parent| parent.to_lowercase().contains(&q))
                || r.backends
                    .iter()
                    .any(|backend| backend.to_lowercase().contains(&q));
            ns_match && q_match
        })
    }

    /// The NetworkPolicy open in the detail panel.
    pub fn selected_network_policy_summary(&self) -> Option<&NetworkPolicySummary> {
        let (ns, name) = self.selected_network_policy.as_ref()?;
        self.network_policies
            .iter()
            .find(|p| &p.namespace == ns && &p.name == name)
    }

    /// Pods a policy applies to (same namespace, labels accepted by its selector).
    pub fn pods_selected_by_policy<'a>(
        &'a self,
        policy: &'a NetworkPolicySummary,
    ) -> impl Iterator<Item = &'a PodSummary> + 'a {
        self.pods
            .iter()
            .filter(move |pod| policy.selects(&pod.namespace, &pod.labels))
    }

    /// How many HTTPRoutes send traffic to a gateway, as `namespace/name`.
    pub fn route_count_for_gateway(&self, namespace: &str, name: &str) -> usize {
        let parent = format!("{namespace}/{name}");
        self.http_routes
            .iter()
            .filter(|route| route.parents.contains(&parent))
            .count()
    }

    /// Jump to the Services tab with the search box already set on `name`.
    ///
    /// Used by the Ingress detail: a backend is a Service, and the fastest way
    /// to inspect it is to land on its row.
    pub fn show_service(&mut self, name: &str) {
        self.selected_namespace = None;
        self.search_query = name.to_string();
        self.search_edit = TextEdit::new(name);
        self.active_tab = NavTab::Services;
    }

    /// Jump to the Ingresses tab filtered on the Service that backs them.
    pub fn show_ingresses_for_service(&mut self, name: &str) {
        self.selected_namespace = None;
        self.search_query = name.to_string();
        self.search_edit = TextEdit::new(name);
        self.active_tab = NavTab::Ingresses;
    }

    /// Ingress shown in the detail panel.
    pub fn selected_ingress_summary(&self) -> Option<&IngressSummary> {
        let (ns, name) = self.selected_ingress.as_ref()?;
        self.ingresses
            .iter()
            .find(|i| &i.namespace == ns && &i.name == name)
    }

    /// How many Ingresses route to this Service.
    ///
    /// This is the link that explains where public traffic comes from.
    pub fn ingress_count_for_service(&self, namespace: &str, name: &str) -> usize {
        self.ingresses
            .iter()
            .filter(|ingress| ingress.namespace == namespace)
            .filter(|ingress| {
                ingress
                    .backends()
                    .any(|backend| backend.service.as_deref() == Some(name))
            })
            .count()
    }

    /// Endpoints behind a Service, if the endpoint list has caught up.
    pub fn endpoints_for_service(&self, namespace: &str, name: &str) -> Option<&EndpointSummary> {
        self.endpoints
            .iter()
            .find(|e| e.namespace == namespace && e.service == name)
    }

    /// Whether an Ingress backend resolves to a Service and a port it exposes.
    ///
    /// The two usual causes of a 503 are a renamed Service and a port the
    /// Service does not publish; both show up here.
    pub fn backend_is_dangling(&self, namespace: &str, backend: &IngressBackend) -> bool {
        let Some(service_name) = backend.service.as_deref() else {
            return false;
        };
        let Some(service) = self
            .services
            .iter()
            .find(|s| s.namespace == namespace && s.name == service_name)
        else {
            return true;
        };
        if backend.port.is_empty() {
            return false;
        }
        !service.ports.iter().any(|port| match &port.name {
            Some(name) if !name.is_empty() => name == &backend.port,
            _ => port.port.to_string() == backend.port,
        })
    }

    /// Filter nodes by search query (name, roles, version, OS, IP).
    ///
    /// Nodes are cluster-scoped, so the namespace filter does not apply.
    pub fn filtered_nodes(&self) -> impl Iterator<Item = &NodeSummary> {
        let q = self.search_query.to_lowercase();
        self.nodes.iter().filter(move |n| {
            q.is_empty()
                || n.name.to_lowercase().contains(&q)
                || n.roles.iter().any(|role| role.to_lowercase().contains(&q))
                || n.version.to_lowercase().contains(&q)
                || n.os.to_lowercase().contains(&q)
                || n.arch.to_lowercase().contains(&q)
                || n.internal_ip.as_ref().is_some_and(|ip| ip.contains(&q))
        })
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
    use crate::kube_client::networkpolicies::{LabelSelectorSummary, NetworkPolicyRuleSummary};
    use crate::kube_client::pods::PodPhase;

    fn pod_detail(name: &str) -> PodDetail {
        PodDetail {
            namespace: "prod".to_string(),
            name: name.to_string(),
            uid: "uid-1".to_string(),
            phase: PodPhase::Running,
            age_secs: 10,
            node: None,
            pod_ip: None,
            host_ip: None,
            qos_class: None,
            service_account: None,
            priority_class: None,
            start_time: None,
            owner: None,
            conditions: Vec::new(),
            containers: Vec::new(),
            init_containers: Vec::new(),
            volumes: Vec::new(),
            labels: Default::default(),
            annotations: Default::default(),
            yaml: "kind: Pod".to_string(),
        }
    }

    #[test]
    fn pod_detail_ignores_a_response_for_another_pod() {
        let mut state = test_state();
        // Nothing selected yet: a late response must not open the panel.
        state.apply(Update::PodDetail(Box::new(pod_detail("web-0"))));
        assert!(state.pod_detail.is_none());

        state.open_pod_detail("prod", "web-0");
        state.apply(Update::PodDetail(Box::new(pod_detail("web-0"))));
        assert_eq!(
            state.pod_detail.as_ref().map(|d| d.name.as_str()),
            Some("web-0")
        );

        // A pod that leaves the list closes the panel with it.
        state.apply(Update::Pods(Vec::new()));
        assert!(state.selected_pod_detail.is_none());
        assert!(state.pod_detail.is_none());
    }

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
    fn selecting_a_namespace_persists_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ui-state.toml");
        let mut state = test_state();
        state.theme_state_path = Some(path.clone());

        state.select_namespace(Some("staging".to_string()));
        assert_eq!(
            crate::config::load_namespace_preference_from(&path),
            Some("staging".to_string())
        );

        // Clearing the filter must be stored too, not just leave the old value.
        state.select_namespace(None);
        assert_eq!(crate::config::load_namespace_preference_from(&path), None);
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

    #[test]
    fn create_namespace_dispatches_and_closes_the_form() {
        let (mut state, mut commands) = test_state_with_commands();
        state.open_namespace_form();
        state.ns_name_edit = TextEdit::new("  staging  ");

        state.create_namespace();

        assert!(!state.ns_create_open);
        assert!(state.ns_name_edit.text.is_empty());
        match commands.try_recv() {
            Ok(UiEvent::CreateNamespace { name }) => assert_eq!(name, "staging"),
            other => panic!("expected CreateNamespace, got {other:?}"),
        }
    }

    #[test]
    fn create_namespace_rejects_an_empty_name() {
        let (mut state, _commands) = test_state_with_commands();
        state.open_namespace_form();
        state.ns_name_edit = TextEdit::new("   ");

        state.create_namespace();

        assert!(state.ns_create_open);
        assert_eq!(
            state.error_message.as_deref(),
            Some("Namespace name cannot be empty.")
        );
    }

    #[test]
    fn action_results_push_toasts_and_keep_the_newest() {
        let mut state = test_state();

        state.apply(Update::ActionDone("created namespace staging".into()));
        assert_eq!(state.toasts.len(), 1);
        assert!(state.toasts[0].ok);
        assert!(state.error_message.is_none());

        state.apply(Update::ActionFailed("namespace is terminating".into()));
        assert_eq!(state.toasts.len(), 2);
        assert!(!state.toasts[1].ok);
        assert_eq!(
            state.error_message.as_deref(),
            Some("namespace is terminating")
        );

        // Only the newest few survive a burst of actions.
        for _ in 0..10 {
            state.push_toast(true, "applied");
        }
        assert_eq!(state.toasts.len(), 4);
    }

    #[test]
    fn deleting_the_selected_namespace_clears_the_filter() {
        let (mut state, _commands) = test_state_with_commands();
        state.selected_namespace = Some("staging".to_string());

        state.apply(Update::Namespaces(vec![NamespaceSummary {
            name: "default".to_string(),
            status: "Active".to_string(),
            age_secs: 1,
        }]));

        assert_eq!(state.selected_namespace, None);
    }

    fn service(name: &str, namespace: &str, port: i32) -> ServiceSummary {
        ServiceSummary {
            name: name.to_string(),
            namespace: namespace.to_string(),
            service_type: "ClusterIP".to_string(),
            cluster_ip: Some("10.0.0.1".to_string()),
            external_ip: None,
            ports: vec![crate::kube_client::services::ServicePort {
                name: None,
                port,
                target_port: None,
                node_port: None,
                protocol: "TCP".to_string(),
            }],
            selector: Default::default(),
            age_secs: 10,
        }
    }

    fn ingress(name: &str, namespace: &str, service_name: &str, port: &str) -> IngressSummary {
        let backend = IngressBackend {
            service: Some(service_name.to_string()),
            port: port.to_string(),
        };
        IngressSummary {
            name: name.to_string(),
            namespace: namespace.to_string(),
            class: Some("nginx".to_string()),
            hosts: vec!["app.example.com".to_string()],
            rules: vec![crate::kube_client::networking::IngressRuleSummary {
                host: "app.example.com".to_string(),
                path: "/".to_string(),
                path_type: "Prefix".to_string(),
                backend: backend.clone(),
            }],
            default_backend: None,
            tls_hosts: Vec::new(),
            address: None,
            age_secs: 10,
            annotations: Default::default(),
        }
    }

    #[test]
    fn a_backend_is_dangling_when_the_service_or_port_is_missing() {
        let mut state = test_state();
        state.services = vec![service("api", "prod", 80)];

        assert!(!state.backend_is_dangling(
            "prod",
            &IngressBackend {
                service: Some("api".to_string()),
                port: "80".to_string(),
            }
        ));
        // Same Service, a port it does not publish.
        assert!(state.backend_is_dangling(
            "prod",
            &IngressBackend {
                service: Some("api".to_string()),
                port: "8080".to_string(),
            }
        ));
        // Renamed or deleted Service.
        assert!(state.backend_is_dangling(
            "prod",
            &IngressBackend {
                service: Some("gone".to_string()),
                port: "80".to_string(),
            }
        ));
        // A Service in another namespace does not count.
        assert!(state.backend_is_dangling(
            "staging",
            &IngressBackend {
                service: Some("api".to_string()),
                port: "80".to_string(),
            }
        ));
    }

    #[test]
    fn ingresses_are_counted_per_service_and_searchable() {
        let mut state = test_state();
        state.services = vec![service("api", "prod", 80)];
        state.ingresses = vec![
            ingress("public", "prod", "api", "80"),
            ingress("internal", "prod", "web", "80"),
        ];

        assert_eq!(state.ingress_count_for_service("prod", "api"), 1);
        assert_eq!(state.ingress_count_for_service("prod", "web"), 1);
        assert_eq!(state.ingress_count_for_service("prod", "absent"), 0);

        // Search reaches hosts and backend Service names.
        state.search_query = "app.example.com".to_string();
        assert_eq!(state.filtered_ingresses().count(), 2);
        state.search_query = "public".to_string();
        assert_eq!(state.filtered_ingresses().count(), 1);
        state.search_query = "web".to_string();
        assert_eq!(state.filtered_ingresses().count(), 1);
    }

    #[test]
    fn endpoints_are_filtered_by_namespace_and_query() {
        let mut state = test_state();
        state.endpoints = vec![
            EndpointSummary {
                service: "api".to_string(),
                namespace: "prod".to_string(),
                ready: 2,
                not_ready: 0,
                ports: vec!["http:8080".to_string()],
                age_secs: 10,
            },
            EndpointSummary {
                service: "web".to_string(),
                namespace: "staging".to_string(),
                ready: 0,
                not_ready: 1,
                ports: Vec::new(),
                age_secs: 10,
            },
        ];

        assert_eq!(state.filtered_endpoints().count(), 2);
        state.selected_namespace = Some("prod".to_string());
        assert_eq!(state.filtered_endpoints().count(), 1);
        state.selected_namespace = None;
        state.search_query = "web".to_string();
        assert_eq!(state.filtered_endpoints().count(), 1);
        assert_eq!(
            state.endpoints_for_service("staging", "web"),
            Some(&state.endpoints[1])
        );
        assert!(state.endpoints_for_service("prod", "web").is_none());
    }

    #[test]
    fn network_policies_select_matching_pods() {
        let mut state = test_state();
        let mut web = pod("web-0", "prod");
        web.labels = [("app".to_string(), "web".to_string())].into();
        let db = pod("db-0", "prod");
        let mut elsewhere = pod("web-1", "staging");
        elsewhere.labels = web.labels.clone();
        state.pods = vec![web, db, elsewhere];

        state.network_policies = vec![NetworkPolicySummary {
            name: "allow-web".to_string(),
            namespace: "prod".to_string(),
            pod_selector: LabelSelectorSummary {
                match_labels: [("app".to_string(), "web".to_string())].into(),
                expressions: Vec::new(),
            },
            policy_types: vec!["Ingress".to_string(), "Egress".to_string()],
            ingress: vec![NetworkPolicyRuleSummary {
                peers: Vec::new(),
                ports: vec!["TCP/80".to_string()],
            }],
            egress: Vec::new(),
            age_secs: 5,
        }];

        // The selector is scoped to the policy's namespace.
        let policy = &state.network_policies[0];
        let selected: Vec<&str> = state
            .pods_selected_by_policy(policy)
            .map(|pod| pod.name.as_str())
            .collect();
        assert_eq!(selected, vec!["web-0"]);

        state.selected_network_policy = Some(("prod".to_string(), "allow-web".to_string()));
        assert_eq!(
            state
                .selected_network_policy_summary()
                .map(|p| p.name.as_str()),
            Some("allow-web")
        );

        // Search reaches the selector text and the policy directions.
        state.search_query = "app=web".to_string();
        assert_eq!(state.filtered_network_policies().count(), 1);
        state.search_query = "egress".to_string();
        assert_eq!(state.filtered_network_policies().count(), 1);
        state.selected_namespace = Some("staging".to_string());
        assert_eq!(state.filtered_network_policies().count(), 0);
    }

    #[test]
    fn gateway_tabs_follow_the_api_and_routes_link_to_gateways() {
        let mut state = test_state();
        state.gateways = vec![GatewaySummary {
            name: "public".to_string(),
            namespace: "prod".to_string(),
            class: Some("cilium".to_string()),
            listeners: vec!["HTTP:80".to_string()],
            addresses: vec!["203.0.113.10".to_string()],
            age_secs: 10,
        }];
        state.http_routes = vec![HttpRouteSummary {
            name: "shop".to_string(),
            namespace: "prod".to_string(),
            hostnames: vec!["shop.example.com".to_string()],
            parents: vec!["prod/public".to_string()],
            backends: vec!["web:80".to_string()],
            rule_count: 1,
            age_secs: 10,
        }];

        assert_eq!(state.route_count_for_gateway("prod", "public"), 1);
        assert_eq!(state.route_count_for_gateway("prod", "internal"), 0);

        state.search_query = "example.com".to_string();
        assert_eq!(state.filtered_http_routes().count(), 1);
        state.search_query = "cili".to_string();
        assert_eq!(state.filtered_gateways().count(), 1);

        // A cluster without the CRDs hides the tabs; an open one falls back.
        state.active_tab = NavTab::Gateways;
        state.apply(Update::GatewayApiSupported(false));
        assert!(!state.gateway_api);
        assert_eq!(state.active_tab, NavTab::Overview);
    }
}
