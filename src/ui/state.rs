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
        calico::{
            CalicoBgpConfig, CalicoBgpPeer, CalicoInstallation, CalicoIpPool, CalicoIpamBlock,
            CalicoPolicy, CalicoResourceSummary, CalicoSnapshot,
        },
        cilium::{CiliumPolicySummary, CiliumSnapshot},
        deployments::{DeploymentDetail, DeploymentSummary},
        events::{EventSummary, EventType},
        gateway::{GatewaySummary, HttpRouteSummary},
        logs::LogLine,
        manifest::{
            EditableKind, ManifestDeletePreview, ManifestEditPreview, Snapshot, create_template,
        },
        namespaces::{NamespaceDetail, NamespaceSummary},
        networking::{EndpointSummary, IngressBackend, IngressSummary},
        networkpolicies::NetworkPolicySummary,
        nodes::{NodeDetail, NodeSummary},
        pods::{ContainerState, ContainerSummary, PodDetail, PodPhase, PodSummary},
        resources::{
            ConfigMapSummary, CronJobSummary, DaemonSetSummary, JobSummary, SecretSummary,
            StatefulSetSummary,
        },
        services::{ServiceDetail, ServiceSummary},
        volumes::{PvSummary, PvcSummary},
    },
    metrics::{MetricsCollector, MetricsSnapshot},
};

use super::bridge::Update;

/// Severity of a Calico diagnostic derived from the current snapshot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CalicoDiagnosticSeverity {
    Critical,
    Warning,
    Info,
}

impl CalicoDiagnosticSeverity {
    pub fn label(self) -> &'static str {
        match self {
            Self::Critical => "critical",
            Self::Warning => "warning",
            Self::Info => "info",
        }
    }
}

/// One actionable or informational Calico finding shown in the diagnostics panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CalicoDiagnostic {
    pub severity: CalicoDiagnosticSeverity,
    pub category: &'static str,
    pub message: String,
}

/// Severity of a Cilium diagnostic derived from the current snapshot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CiliumDiagnosticSeverity {
    Critical,
    Warning,
    Info,
}

impl CiliumDiagnosticSeverity {
    pub fn label(self) -> &'static str {
        match self {
            Self::Critical => "critical",
            Self::Warning => "warning",
            Self::Info => "info",
        }
    }
}

/// One actionable or informational Cilium finding shown in the diagnostics panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CiliumDiagnostic {
    pub severity: CiliumDiagnosticSeverity,
    pub category: &'static str,
    pub message: String,
}

/// Lines kept per log buffer; old lines drop so a noisy pod cannot grow memory forever.
const LOG_LINE_LIMIT: usize = 5_000;

fn append_log_lines(target: &mut Vec<LogLine>, lines: impl IntoIterator<Item = LogLine>) {
    target.extend(lines);
    let excess = target.len().saturating_sub(LOG_LINE_LIMIT);
    if excess > 0 {
        target.drain(..excess);
    }
}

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
    Calico,
    Cilium,
    Volumes,
    Metrics,
    Connections,
    ConfigMaps,
    Secrets,
    StatefulSets,
    DaemonSets,
    Jobs,
    CronJobs,
    Logs,
    AppLogs,
    Events,
    Alerts,
    Gateways,
    HttpRoutes,
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum InspectorTab {
    #[default]
    Describe,
    Manifest,
    Events,
}

#[derive(Default)]
pub(crate) struct ListStatus {
    pub loaded: bool,
    pub error: Option<crate::error::Error>,
}

impl ListStatus {
    pub fn error_message(&self, resource: &str) -> Option<String> {
        let error = self.error.as_ref()?;
        let forbidden = match error {
            crate::error::Error::KubeClient(error) => {
                matches!(error.as_ref(), kube::Error::Api(api) if api.code == 403)
            }
            crate::error::Error::NotPermitted(_) => true,
            _ => false,
        };
        Some(if forbidden {
            format!("No permission to list {resource}.")
        } else {
            format!("Could not load {resource}: {error}")
        })
    }
}

impl NavTab {
    /// Tabs in sidebar order.
    ///
    /// `Gateways` and `HttpRoutes` only render when the cluster exposes the
    /// Gateway API; see [`NavTab::needs_gateway_api`]. `Calico` and `Cilium`
    /// only render when their CRDs are detected; see [`NavTab::needs_calico`]
    /// and [`NavTab::needs_cilium`].
    pub const ALL: [NavTab; 26] = [
        NavTab::Overview,
        NavTab::Nodes,
        NavTab::Namespaces,
        NavTab::Pods,
        NavTab::Deployments,
        NavTab::StatefulSets,
        NavTab::DaemonSets,
        NavTab::Jobs,
        NavTab::CronJobs,
        NavTab::Services,
        NavTab::Ingresses,
        NavTab::Endpoints,
        NavTab::NetworkPolicies,
        NavTab::Calico,
        NavTab::Cilium,
        NavTab::Volumes,
        NavTab::Metrics,
        NavTab::Connections,
        NavTab::ConfigMaps,
        NavTab::Secrets,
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
            NavTab::StatefulSets => "StatefulSets",
            NavTab::DaemonSets => "DaemonSets",
            NavTab::Jobs => "Jobs",
            NavTab::CronJobs => "CronJobs",
            NavTab::Services => "Services",
            NavTab::Ingresses => "Ingresses",
            NavTab::Endpoints => "Endpoints",
            NavTab::NetworkPolicies => "Network Policies",
            NavTab::Calico => "Calico",
            NavTab::Cilium => "Cilium",
            NavTab::Volumes => "Volumes",
            NavTab::Metrics => "Metrics",
            NavTab::Connections => "Connections",
            NavTab::ConfigMaps => "Config Maps",
            NavTab::Secrets => "Secrets",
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

    /// Tabs that only make sense when Calico CRDs are installed.
    pub fn needs_calico(self) -> bool {
        matches!(self, NavTab::Calico)
    }

    /// Tabs that only make sense when Cilium CRDs are installed.
    pub fn needs_cilium(self) -> bool {
        matches!(self, NavTab::Cilium)
    }
}

/// Global app state (passed to all Rune views).
pub struct AppState {
    pub(crate) tools: super::views::connections::Tools,
    pub(crate) chart: super::views::metrics::Chart,
    pub context_menu: bool,
    pub switching_to: Option<String>,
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
    pub config_maps: Vec<ConfigMapSummary>,
    pub secrets: Vec<SecretSummary>,
    pub stateful_sets: Vec<StatefulSetSummary>,
    pub daemon_sets: Vec<DaemonSetSummary>,
    pub jobs: Vec<JobSummary>,
    pub cron_jobs: Vec<CronJobSummary>,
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

    // --- Calico (optional; None when the CRDs are absent) ---
    pub calico: Option<CalicoSnapshot>,
    pub selected_calico_policy: Option<String>,

    // --- Cilium (optional; None when the CRDs are absent) ---
    pub cilium: Option<CiliumSnapshot>,
    pub selected_cilium_policy: Option<String>,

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
    pub(crate) pod_inspector_tab: InspectorTab,
    pub(crate) pod_detail_error: Option<String>,
    pub(crate) inspector_width: f32,
    pub(crate) deployment_inspector: Option<DeploymentInspector>,
    deployment_request: u64,
    pub(crate) node_inspector: Option<NodeInspector>,
    pub(crate) service_inspector: Option<ServiceInspector>,
    pub(crate) namespace_inspector: Option<NamespaceInspector>,
    /// Command palette overlay and keyboard selection.
    pub(crate) palette_open: bool,
    pub(crate) palette_query: TextEdit,
    pub(crate) palette_index: usize,
    pub(crate) pod_menu: Option<(String, String, f32, f32)>,
    pub(crate) pod_list_status: ListStatus,
    pub(crate) event_list_status: ListStatus,
    pub log_lines: Vec<LogLine>,
    pub log_streaming: bool,
    /// Container followed in the Logs tab; `None` means the pod default.
    pub log_container: Option<String>,
    /// Read the previous instance's logs (the one before the last restart).
    pub log_previous: bool,
    /// Substring filtered into the Logs view; the full buffer is kept.
    pub log_search_query: String,
    pub log_search_edit: TextEdit,
    /// While paused, new lines collect in `log_paused_lines` instead of the view.
    pub log_paused: bool,
    pub log_paused_lines: Vec<LogLine>,
    pub log_export_open: bool,
    pub log_export_path: TextEdit,
    pub log_export_error: Option<String>,

    // --- alerts ---
    pub active_alerts: Vec<Alert>,

    // --- UI state ---
    pub app_title: String,
    pub(crate) window_width: f32,
    pub(crate) ns_menu_anchor: (f32, f32),
    pub(crate) sidebar_collapsed: bool,
    pub(crate) last_refresh: Option<chrono::DateTime<chrono::Utc>>,
    pub(crate) refresh_failed: bool,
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
    /// Open manifest editor for an existing manifest or a new resource.
    pub manifest_editor: Option<ManifestEditorState>,
    manifest_request: u64,
    /// Open delete dry-run preview for a Calico resource.
    pub delete_preview: Option<DeletePreviewState>,
    delete_preview_request: u64,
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

pub(crate) struct NodeInspector {
    pub name: String,
    pub tab: InspectorTab,
    pub detail: Option<crate::error::Result<NodeDetail>>,
    request: u64,
}
pub(crate) struct ServiceInspector {
    pub namespace: String,
    pub name: String,
    pub tab: InspectorTab,
    pub detail: Option<crate::error::Result<ServiceDetail>>,
    request: u64,
}
pub(crate) struct NamespaceInspector {
    pub name: String,
    pub tab: InspectorTab,
    pub detail: Option<crate::error::Result<NamespaceDetail>>,
    request: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PaletteAction {
    Navigate(NavTab),
    Refresh,
    ToggleTheme,
    NewNamespace,
}

pub(crate) struct PaletteEntry {
    pub label: String,
    pub hint: String,
    pub action: PaletteAction,
}

pub(crate) struct DeploymentInspector {
    pub namespace: String,
    pub name: String,
    pub tab: InspectorTab,
    pub detail: Option<crate::error::Result<DeploymentDetail>>,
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

/// Maximum size of a Deployment manifest loaded from disk.
const DEPLOY_FILE_LIMIT: u64 = 2 * 1024 * 1024;

/// State for the deploy-manifest dialog.
#[derive(Debug, Clone)]
pub struct DeployDialogState {
    pub busy: bool,
    pub preview: Option<crate::kube_client::deployments::ManifestPreview>,
    pub yaml_text: TextEdit,
    pub manifest_path: TextEdit,
    /// Name of the last file loaded successfully, shown beside the path field.
    pub file_note: Option<String>,
    pub target_namespace: String,
    pub error: Option<String>,
}

impl DeployDialogState {
    /// Open an empty YAML editor targeting `namespace`.
    pub fn new(namespace: impl Into<String>) -> Self {
        Self {
            busy: false,
            preview: None,
            yaml_text: TextEdit::default(),
            manifest_path: TextEdit::default(),
            file_note: None,
            target_namespace: namespace.into(),
            error: None,
        }
    }

    /// Replace the editor draft with the contents of a local YAML file.
    ///
    /// The current draft survives failed reads so a typo in the path cannot
    /// destroy unsaved edits. A successful load clears any previous preview
    /// and error so the new file must go through dry-run before it can apply.
    pub fn load_manifest_file(&mut self) -> bool {
        let raw = self.manifest_path.text.trim();
        if raw.is_empty() {
            self.error = Some("Enter the path of a Deployment YAML file.".into());
            return false;
        }
        let path = std::path::Path::new(raw);
        let metadata = match std::fs::metadata(path) {
            Ok(metadata) => metadata,
            Err(error) => {
                self.error = Some(format!("Cannot open {raw}: {error}"));
                return false;
            }
        };
        if metadata.is_dir() {
            self.error = Some(format!("{raw} is a directory, not a manifest file."));
            return false;
        }
        if metadata.len() > DEPLOY_FILE_LIMIT {
            self.error = Some(format!(
                "{raw} is larger than {} MiB.",
                DEPLOY_FILE_LIMIT / (1024 * 1024)
            ));
            return false;
        }
        let content = match std::fs::read_to_string(path) {
            Ok(content) => content,
            Err(error) => {
                self.error = Some(format!("Cannot read {raw}: {error}"));
                return false;
            }
        };
        let content = content.strip_prefix('\u{feff}').unwrap_or(&content);
        if content.trim().is_empty() {
            self.error = Some(format!("{raw} is empty."));
            return false;
        }
        let bytes = content.len();
        let label = path
            .file_name()
            .and_then(|name| name.to_str())
            .filter(|name| !name.is_empty())
            .unwrap_or(raw);
        self.yaml_text = TextEdit::new(content.to_owned());
        self.preview = None;
        self.error = None;
        self.file_note = Some(format!("Loaded {label} · {bytes} bytes"));
        true
    }
}

/// State for the "edit live manifest" dialog.
#[derive(Debug, Clone)]
pub struct ManifestEditorState {
    pub kind: EditableKind,
    pub namespace: String,
    pub name: String,
    pub request: u64,
    pub loading: bool,
    /// True when the editor is creating a new object rather than editing a live one.
    pub creating: bool,
    pub original: Option<Snapshot>,
    pub busy: bool,
    pub yaml_text: TextEdit,
    pub preview: Option<ManifestEditPreview>,
    /// True once the operator acknowledged preview warnings.
    pub acknowledged: bool,
    pub error: Option<String>,
}

/// State for the provider delete dry-run review overlay (Calico and Cilium).
#[derive(Debug, Clone)]
pub struct DeletePreviewState {
    pub kind: EditableKind,
    pub namespace: String,
    pub name: String,
    pub request: u64,
    pub loading: bool,
    pub preview: Option<ManifestDeletePreview>,
    pub error: Option<String>,
}

impl ManifestEditorState {
    fn new(
        kind: EditableKind,
        namespace: impl Into<String>,
        name: impl Into<String>,
        request: u64,
    ) -> Self {
        Self {
            kind,
            namespace: namespace.into(),
            name: name.into(),
            request,
            loading: true,
            creating: false,
            original: None,
            busy: false,
            yaml_text: TextEdit::default(),
            preview: None,
            acknowledged: false,
            error: None,
        }
    }

    fn new_create(kind: EditableKind, namespace: impl Into<String>, request: u64) -> Self {
        let namespace = namespace.into();
        let yaml = create_template(kind, &namespace);
        Self {
            kind,
            name: String::new(),
            namespace,
            request,
            loading: false,
            creating: true,
            original: None,
            busy: false,
            yaml_text: TextEdit::new(yaml),
            preview: None,
            acknowledged: false,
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
    DeletePod {
        namespace: String,
        name: String,
    },
    DeleteDeployment {
        namespace: String,
        name: String,
    },
    RestartDeployment {
        namespace: String,
        name: String,
    },
    CordonNode {
        name: String,
    },
    UncordonNode {
        name: String,
    },
    DeleteNamespace {
        name: String,
    },
    DeleteResource {
        kind: EditableKind,
        namespace: String,
        name: String,
    },
}

/// Commands dispatched by event handlers that require async Kubernetes calls.
/// The background refresh task processes these.
#[derive(Debug)]
pub enum UiEvent {
    StartSession(super::sessions::Job),
    SwitchContext(String),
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
    LoadNodeDetail {
        request: u64,
        name: String,
    },
    LoadServiceDetail {
        request: u64,
        namespace: String,
        name: String,
    },
    LoadNamespaceDetail {
        request: u64,
        name: String,
    },
    LoadDeploymentDetail {
        request: u64,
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
    DeleteResource {
        kind: EditableKind,
        namespace: String,
        name: String,
    },
    PreviewManifest {
        namespace: String,
        yaml: String,
    },
    ApplyManifest(crate::kube_client::deployments::ManifestPreview),
    LoadManifestForEdit {
        request: u64,
        kind: EditableKind,
        namespace: String,
        name: String,
    },
    PreviewManifestEdit {
        request: u64,
        kind: EditableKind,
        namespace: String,
        name: String,
        original: Snapshot,
        yaml: String,
    },
    PreviewManifestCreate {
        request: u64,
        kind: EditableKind,
        namespace: String,
        yaml: String,
    },
    ApplyManifestEdit {
        request: u64,
        preview: ManifestEditPreview,
    },
    PreviewDeleteResource {
        request: u64,
        kind: EditableKind,
        namespace: String,
        name: String,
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
            context_menu: false,
            tools: Default::default(),
            chart: Default::default(),
            switching_to: None,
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
            config_maps: Vec::new(),
            secrets: Vec::new(),
            stateful_sets: Vec::new(),
            daemon_sets: Vec::new(),
            jobs: Vec::new(),
            cron_jobs: Vec::new(),
            ingresses: Vec::new(),
            endpoints: Vec::new(),
            network_policies: Vec::new(),
            gateways: Vec::new(),
            http_routes: Vec::new(),
            gateway_api: false,
            calico: None,
            selected_calico_policy: None,
            cilium: None,
            selected_cilium_policy: None,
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
            pod_inspector_tab: InspectorTab::default(),
            pod_detail_error: None,
            inspector_width: 395.0,
            deployment_inspector: None,
            deployment_request: 0,
            node_inspector: None,
            service_inspector: None,
            namespace_inspector: None,
            palette_open: false,
            palette_query: TextEdit::default(),
            palette_index: 0,
            pod_menu: None,
            pod_list_status: ListStatus::default(),
            event_list_status: ListStatus::default(),
            log_lines: Vec::new(),
            log_streaming: false,
            log_container: None,
            log_previous: false,
            log_search_query: String::new(),
            log_search_edit: TextEdit::default(),
            log_paused: false,
            log_paused_lines: Vec::new(),
            log_export_open: false,
            log_export_path: TextEdit::default(),
            log_export_error: None,
            active_alerts: Vec::new(),
            app_title: crate::config::default_window_title(),
            window_width: 1400.0,
            ns_menu_anchor: (0.0, 0.0),
            sidebar_collapsed: false,
            last_refresh: None,
            refresh_failed: false,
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
            manifest_editor: None,
            manifest_request: 0,
            delete_preview: None,
            delete_preview_request: 0,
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
            Update::Connected(connection) => {
                let backend = connection.backend;
                let mut next = Self::new(
                    backend.kube.clone(),
                    backend.metrics.clone(),
                    backend.alerts.clone(),
                    connection.updates,
                    connection.commands,
                    self.dark,
                );
                next.app_title = std::mem::take(&mut self.app_title);
                next.theme_state_path = self.theme_state_path.take();
                next.window_width = self.window_width;
                next.sidebar_collapsed = self.sidebar_collapsed;
                next.inspector_width = self.inspector_width;
                next.loading = true;
                *self = next;
            }
            Update::SwitchFailed(message) => {
                self.switching_to = None;
                self.push_toast(false, format!("Could not switch to {message}"));
            }
            Update::Loading(loading) => {
                self.loading = loading;
                if loading {
                    self.refresh_failed = false;
                } else {
                    self.last_refresh = Some(chrono::Utc::now());
                }
            }
            Update::ListFailed(tab, message) => {
                self.refresh_failed = true;
                match tab {
                    NavTab::Pods => self.pod_list_status.error = Some(message),
                    NavTab::Events => self.event_list_status.error = Some(message),
                    _ => self.error_message = Some(message.to_string()),
                }
            }
            Update::Error(message) => {
                self.error_message = Some(message);
                self.refresh_failed |= self.loading;
            }
            Update::Namespaces(namespaces) => {
                self.available_namespaces = namespaces.iter().map(|n| n.name.clone()).collect();
                if self
                    .namespace_inspector
                    .as_ref()
                    .is_some_and(|i| !self.available_namespaces.contains(&i.name))
                {
                    self.namespace_inspector = None;
                }
                self.namespaces = namespaces;
                // A deleted namespace must not stay selected: its pods are gone.
                if let Some(selected) = &self.selected_namespace
                    && !self.available_namespaces.contains(selected)
                {
                    self.selected_namespace = None;
                }
            }
            Update::Pods(pods) => {
                self.pod_list_status = ListStatus {
                    loaded: true,
                    error: None,
                };
                self.pods = pods;
                // A pod that left the list must not keep the panel open.
                if let Some((ns, name)) = &self.selected_pod_detail
                    && !self
                        .pods
                        .iter()
                        .any(|p| &p.namespace == ns && &p.name == name)
                {
                    self.close_pod_detail();
                }
            }
            Update::Deployments(deployments) => {
                if self.deployment_inspector.as_ref().is_some_and(|inspector| {
                    !deployments
                        .iter()
                        .any(|d| d.namespace == inspector.namespace && d.name == inspector.name)
                }) {
                    self.deployment_inspector = None;
                }
                self.deployments = deployments;
            }
            Update::Services(services) => {
                if self.service_inspector.as_ref().is_some_and(|i| {
                    !services
                        .iter()
                        .any(|s| s.namespace == i.namespace && s.name == i.name)
                }) {
                    self.service_inspector = None;
                }
                self.services = services;
            }
            Update::Nodes(nodes) => {
                if self
                    .node_inspector
                    .as_ref()
                    .is_some_and(|i| !nodes.iter().any(|n| n.name == i.name))
                {
                    self.node_inspector = None;
                }
                self.nodes = nodes;
            }
            Update::ConfigMaps(items) => self.config_maps = items,
            Update::Secrets(items) => self.secrets = items,
            Update::StatefulSets(items) => self.stateful_sets = items,
            Update::DaemonSets(items) => self.daemon_sets = items,
            Update::Jobs(items) => self.jobs = items,
            Update::CronJobs(items) => self.cron_jobs = items,
            Update::NodeDetail { request, detail } => {
                if let Some(i) = &mut self.node_inspector
                    && i.request == request
                {
                    i.detail = Some(detail.map(|d| *d));
                }
            }
            Update::ServiceDetail { request, detail } => {
                if let Some(i) = &mut self.service_inspector
                    && i.request == request
                {
                    i.detail = Some(detail.map(|d| *d));
                }
            }
            Update::NamespaceDetail { request, detail } => {
                if let Some(i) = &mut self.namespace_inspector
                    && i.request == request
                {
                    i.detail = Some(detail.map(|d| *d));
                }
            }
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
            Update::Calico(snapshot) => {
                let supported = snapshot.is_some();
                self.calico = snapshot;
                if !supported && self.active_tab.needs_calico() {
                    self.active_tab = NavTab::Overview;
                }
                let selection_exists =
                    self.selected_calico_policy
                        .as_ref()
                        .is_some_and(|selected| {
                            self.calico.as_ref().is_some_and(|snapshot| {
                                snapshot
                                    .policies
                                    .iter()
                                    .any(|policy| &policy.id() == selected)
                            })
                        });
                if !selection_exists {
                    self.selected_calico_policy = None;
                }
            }
            Update::Cilium(snapshot) => {
                let supported = snapshot.is_some();
                self.cilium = snapshot;
                if self.selected_cilium_policy_summary().is_none() {
                    self.selected_cilium_policy = None;
                }
                if !supported && self.active_tab.needs_cilium() {
                    self.active_tab = NavTab::Overview;
                }
            }
            Update::PersistentVolumes(pvs) => self.pvs = pvs,
            Update::Claims(pvcs) => self.pvcs = pvcs,
            Update::Events(events) => {
                self.event_list_status = ListStatus {
                    loaded: true,
                    error: None,
                };
                self.events = events;
            }
            Update::Alerts(alerts) => self.active_alerts = alerts,
            Update::Metrics(snapshot) => self.metrics_snapshot = snapshot,
            Update::ManifestApplied => self.deploy_dialog = None,
            Update::ManifestResult(result) => {
                if let Some(dialog) = &mut self.deploy_dialog {
                    dialog.busy = false;
                    match result {
                        Ok(preview) => dialog.preview = Some(preview),
                        Err(message) => dialog.error = Some(message),
                    }
                }
            }
            Update::ManifestForEdit { request, result } => {
                if let Some(editor) = &mut self.manifest_editor
                    && editor.request == request
                {
                    editor.loading = false;
                    match result {
                        Ok(snapshot) => {
                            editor.yaml_text = TextEdit::new(snapshot.yaml.clone());
                            editor.original = Some(snapshot);
                            editor.error = None;
                        }
                        Err(message) => editor.error = Some(message),
                    }
                }
            }
            Update::ManifestEditResult { request, result } => {
                let result = result.map(|mut preview| {
                    self.enrich_cilium_edit_preview(&mut preview);
                    preview
                });
                if let Some(editor) = &mut self.manifest_editor
                    && editor.request == request
                {
                    editor.busy = false;
                    editor.acknowledged = false;
                    match result {
                        Ok(preview) => {
                            editor.preview = Some(preview);
                            editor.error = None;
                        }
                        Err(message) => {
                            editor.preview = None;
                            editor.error = Some(message);
                        }
                    }
                }
            }
            Update::DeletePreviewResult { request, result } => {
                if let Some(dialog) = &mut self.delete_preview
                    && dialog.request == request
                {
                    dialog.loading = false;
                    match result {
                        Ok(mut preview) => {
                            if preview.kind == EditableKind::IpPool
                                && let Some(snapshot) = &self.calico
                            {
                                let pool_cidr = snapshot
                                    .pools
                                    .iter()
                                    .find(|pool| pool.name == preview.name)
                                    .map(|pool| pool.cidr.clone());
                                if let Some(pool_cidr) = pool_cidr {
                                    let blocks: Vec<_> = snapshot
                                        .ipam_blocks
                                        .iter()
                                        .filter(|block| {
                                            crate::kube_client::manifest::cidr_overlaps(
                                                &block.cidr,
                                                &pool_cidr,
                                            )
                                        })
                                        .collect();
                                    if !blocks.is_empty() {
                                        let allocated: usize =
                                            blocks.iter().map(|block| block.allocated).sum();
                                        preview.warnings.push(format!(
                                            "Pool has {} IPAM block(s) with {} allocated address(es); deleting it may strand pod IPs.",
                                            blocks.len(),
                                            allocated
                                        ));
                                    }
                                }
                            }
                            if preview.kind.is_cilium()
                                && let Some(snapshot) = &self.cilium
                            {
                                enrich_cilium_delete_preview(&mut preview, snapshot);
                            }
                            dialog.preview = Some(preview);
                            dialog.error = None;
                        }
                        Err(message) => {
                            dialog.preview = None;
                            dialog.error = Some(message);
                        }
                    }
                }
            }
            Update::ManifestEditApplied { request } => {
                if self
                    .manifest_editor
                    .as_ref()
                    .is_some_and(|e| e.request == request)
                {
                    let editor = self.manifest_editor.take().unwrap();
                    match editor.kind {
                        EditableKind::Pod
                            if self.selected_pod_detail.as_ref().is_some_and(|(ns, n)| {
                                ns == &editor.namespace && n == &editor.name
                            }) =>
                        {
                            self.open_pod_detail(&editor.namespace, &editor.name);
                            self.pod_inspector_tab = InspectorTab::Manifest;
                        }
                        EditableKind::Service => self.reload_service_detail(),
                        _ => {}
                    }
                }
            }
            Update::LogLines(lines) => {
                if self.log_paused {
                    append_log_lines(&mut self.log_paused_lines, lines);
                } else {
                    append_log_lines(&mut self.log_lines, lines);
                }
            }
            Update::PodDetail(detail) => {
                // A response for a pod the user already navigated away from is
                // stale: the panel must not show the previous pod's data.
                if self.selected_pod_detail.as_ref()
                    == Some(&(detail.namespace.clone(), detail.name.clone()))
                {
                    self.pod_detail_loading = false;
                    self.pod_detail = Some(*detail);
                }
            }
            Update::PodDetailFailed {
                namespace,
                name,
                message,
            } => {
                if self.selected_pod_detail.as_ref() == Some(&(namespace, name)) {
                    self.pod_detail_loading = false;
                    self.pod_detail_error = Some(message);
                }
            }
            Update::LogStreamEnded => self.log_streaming = false,
            Update::DeploymentDetail { request, detail } => {
                if request == self.deployment_request
                    && let Some(inspector) = &mut self.deployment_inspector
                {
                    inspector.detail = Some(detail.map(|detail| *detail));
                }
            }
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

    pub fn switch_context(&mut self, context: &str) {
        self.context_menu = false;
        if self.switching_to.is_some()
            || self.kube.context.as_deref() == Some(context)
            || self.confirm_dialog.is_some()
            || self.deploy_dialog.is_some()
            || self.manifest_editor.is_some()
            || self.delete_preview.is_some()
            || self.file_dialog.is_some()
            || self.ns_create_open
        {
            return;
        }
        if self
            .cmd_tx
            .send(UiEvent::SwitchContext(context.into()))
            .is_ok()
        {
            self.switching_to = Some(context.into());
        } else {
            self.push_toast(false, "Cluster worker unavailable");
        }
    }

    /// Queue a command for the background worker.
    pub fn dispatch(&self, event: UiEvent) {
        if self.switching_to.is_some() {
            return;
        }
        let _ = self.cmd_tx.send(event);
    }

    /// Validate the YAML buffer and provider-specific constraints.
    pub(crate) fn validate_manifest_editor_input(&mut self) -> bool {
        let Some((kind, namespace, name, yaml)) = self.manifest_editor.as_ref().map(|e| {
            (
                e.kind,
                e.namespace.clone(),
                e.name.clone(),
                e.yaml_text.text.clone(),
            )
        }) else {
            return false;
        };
        if !kind.is_calico() && !kind.is_cilium() {
            return true;
        }
        let validation =
            crate::kube_client::manifest::validate_manifest_yaml(kind, &namespace, &yaml);
        if let Err(error) = validation {
            if let Some(editor) = &mut self.manifest_editor {
                editor.error = Some(error.to_string());
            }
            return false;
        }
        let Ok(object) = serde_yaml::from_str::<serde_json::Value>(&yaml) else {
            return true;
        };
        if kind == EditableKind::IpPool
            && let Some(cidr) = object.pointer("/spec/cidr").and_then(|v| v.as_str())
            && let Some(snapshot) = &self.calico
            && let Some(conflict) = snapshot.pools.iter().find(|pool| {
                pool.name != name && crate::kube_client::manifest::cidr_overlaps(cidr, &pool.cidr)
            })
        {
            if let Some(editor) = &mut self.manifest_editor {
                editor.error = Some(format!(
                    "IPPool CIDR {cidr} overlaps existing pool {} ({})",
                    conflict.name, conflict.cidr
                ));
            }
            return false;
        }
        if kind.is_cilium()
            && let Some(error) = self.cilium_manifest_overlap_error(kind, &name, &object)
        {
            if let Some(editor) = &mut self.manifest_editor {
                editor.error = Some(error);
            }
            return false;
        }
        true
    }

    fn enrich_cilium_edit_preview(&self, preview: &mut ManifestEditPreview) {
        if preview.kind != EditableKind::CiliumCIDRGroup || preview.creating {
            return;
        }
        let Some(snapshot) = &self.cilium else {
            return;
        };
        let refs = cilium_cidr_group_references(snapshot, &preview.name);
        if !refs.is_empty() {
            preview.warnings.push(format!(
                "CIDR group is referenced by {} Cilium policy/policies: {}. Changes can affect their rules.",
                refs.len(),
                refs.join(", ")
            ));
        }
    }

    fn cilium_manifest_overlap_error(
        &self,
        kind: EditableKind,
        editor_name: &str,
        object: &serde_json::Value,
    ) -> Option<String> {
        let Some(snapshot) = &self.cilium else {
            return None;
        };
        let name = object
            .pointer("/metadata/name")
            .and_then(|value| value.as_str())
            .unwrap_or(editor_name);
        let (cidrs, existing): (Vec<&str>, &[crate::kube_client::cilium::CiliumPoolSummary]) =
            match kind {
                EditableKind::CiliumLoadBalancerIPPool => {
                    let cidrs = object
                        .pointer("/spec/blocks")
                        .and_then(|value| value.as_array())
                        .into_iter()
                        .flatten()
                        .filter_map(|block| block.get("cidr").and_then(|value| value.as_str()))
                        .collect();
                    (cidrs, &snapshot.lb_ip_pools)
                }
                EditableKind::CiliumPodIPPool => {
                    let mut cidrs = Vec::new();
                    for family in ["ipv4", "ipv6"] {
                        if let Some(list) = object
                            .pointer(&format!("/spec/{family}/cidrs"))
                            .and_then(|value| value.as_array())
                        {
                            cidrs.extend(list.iter().filter_map(|cidr| cidr.as_str()));
                        }
                    }
                    (cidrs, &snapshot.pod_ip_pools)
                }
                _ => return None,
            };
        for (index, cidr) in cidrs.iter().enumerate() {
            if let Some((pool, conflict)) = existing.iter().find_map(|pool| {
                if pool.name == name {
                    return None;
                }
                pool.cidrs
                    .iter()
                    .find(|existing| crate::kube_client::manifest::cidr_overlaps(cidr, existing))
                    .map(|existing| (pool, existing))
            }) {
                return Some(format!(
                    "{} CIDR {cidr} overlaps existing pool {} ({conflict})",
                    kind.label(),
                    pool.name
                ));
            }
            if cidrs.iter().enumerate().any(|(other_index, other)| {
                other_index != index && crate::kube_client::manifest::cidr_overlaps(cidr, other)
            }) {
                return Some(format!(
                    "{} CIDR {cidr} overlaps against another CIDR in this manifest",
                    kind.label()
                ));
            }
        }
        None
    }

    pub(crate) fn edit_manifest(&mut self, kind: EditableKind, namespace: &str, name: &str) {
        if !self.calico_write_allowed(kind) || !self.cilium_write_allowed(kind) {
            return;
        }
        self.manifest_request += 1;
        let request = self.manifest_request;
        self.manifest_editor = Some(ManifestEditorState::new(kind, namespace, name, request));
        self.dispatch(UiEvent::LoadManifestForEdit {
            request,
            kind,
            namespace: namespace.into(),
            name: name.into(),
        });
    }

    /// Open an empty template editor for a new supported resource.
    pub(crate) fn create_manifest(&mut self, kind: EditableKind, namespace: &str) {
        if !self.calico_write_allowed(kind) || !self.cilium_write_allowed(kind) {
            return;
        }
        if !kind.supports_create() {
            self.push_toast(false, format!("Creating {} is not supported", kind.label()));
            return;
        }
        self.manifest_request += 1;
        let request = self.manifest_request;
        self.manifest_editor = Some(ManifestEditorState::new_create(kind, namespace, request));
    }

    /// Ask for confirmation before deleting a supported resource.
    pub(crate) fn confirm_delete_resource(
        &mut self,
        kind: EditableKind,
        namespace: &str,
        name: &str,
    ) {
        if !self.calico_write_allowed(kind) || !self.cilium_write_allowed(kind) {
            return;
        }
        if !kind.supports_delete() {
            self.push_toast(false, format!("Deleting {} is not supported", kind.label()));
            return;
        }
        if kind.is_calico() || kind.is_cilium() {
            self.delete_preview_request += 1;
            let request = self.delete_preview_request;
            self.delete_preview = Some(DeletePreviewState {
                kind,
                namespace: namespace.into(),
                name: name.into(),
                request,
                loading: true,
                preview: None,
                error: None,
            });
            self.dispatch(UiEvent::PreviewDeleteResource {
                request,
                kind,
                namespace: namespace.into(),
                name: name.into(),
            });
            return;
        }
        self.confirm_dialog = Some(ConfirmDialogState {
            title: format!("Delete {}", kind.label()),
            message: format!(
                "Delete {} {}? Kubernetes will clean up owned resources using the default propagation policy. This cannot be undone.",
                kind.label(),
                crate::kube_client::manifest::resource_ref(kind, namespace, name)
            ),
            confirm_label: "Delete".into(),
            cancel_label: "Cancel".into(),
            action: ConfirmAction::DeleteResource {
                kind,
                namespace: namespace.into(),
                name: name.into(),
            },
        });
    }

    /// Open the detail panel for a pod and fetch its manifest.
    pub fn open_pod_detail(&mut self, namespace: &str, name: &str) {
        self.pod_inspector_tab = InspectorTab::Describe;
        self.pod_detail_error = None;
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
        self.pod_detail_error = None;
        self.selected_pod_detail = None;
        self.pod_detail = None;
        self.pod_detail_loading = false;
    }

    pub(crate) fn open_deployment_detail(&mut self, namespace: &str, name: &str) {
        self.active_tab = NavTab::Deployments;
        self.deployment_inspector = Some(DeploymentInspector {
            namespace: namespace.into(),
            name: name.into(),
            tab: InspectorTab::Describe,
            detail: None,
        });
        self.reload_deployment_detail();
    }

    pub(crate) fn reload_deployment_detail(&mut self) {
        if let Some(inspector) = &mut self.deployment_inspector {
            self.deployment_request += 1;
            inspector.detail = None;
            let event = UiEvent::LoadDeploymentDetail {
                request: self.deployment_request,
                namespace: inspector.namespace.clone(),
                name: inspector.name.clone(),
            };
            self.dispatch(event);
        }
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
            self.deployment_inspector = None;
            self.service_inspector = None;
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
        self.log_paused = false;
        self.log_paused_lines.clear();
        self.log_export_open = false;
        self.log_export_error = None;
        self.log_streaming = true;
        self.dispatch(UiEvent::StreamLogs {
            namespace: namespace.to_string(),
            pod: pod.to_string(),
            container,
            previous: self.log_previous,
        });
    }

    /// Pause freezes what the Logs tab shows while the worker keeps following.
    pub fn toggle_log_pause(&mut self) {
        if self.log_paused {
            self.resume_logs();
        } else {
            self.log_paused = true;
        }
    }

    /// Resume the live tail and fold in every line buffered while paused.
    pub fn resume_logs(&mut self) {
        if !self.log_paused {
            return;
        }
        self.log_paused = false;
        let buffered = std::mem::take(&mut self.log_paused_lines);
        append_log_lines(&mut self.log_lines, buffered);
    }

    /// Drop the displayed lines and any paused buffer.
    pub fn clear_logs(&mut self) {
        self.log_lines.clear();
        self.log_paused_lines.clear();
        self.log_paused = false;
        self.log_export_error = None;
    }

    /// Lines matching the current Logs search, in arrival order.
    pub fn visible_log_lines(&self) -> impl Iterator<Item = &LogLine> {
        let query = self.log_search_query.trim().to_lowercase();
        self.log_lines
            .iter()
            .filter(move |line| query.is_empty() || line.line.to_lowercase().contains(&query))
    }

    pub fn log_match_count(&self) -> usize {
        self.visible_log_lines().count()
    }

    /// Visible lines as plain text, used for clipboard copy and file export.
    pub fn log_text(&self) -> String {
        self.visible_log_lines()
            .map(|line| line.line.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Open the inline export form with a timestamped path suggestion.
    pub fn open_log_export(&mut self) {
        let subject = self.selected_pod.as_deref().unwrap_or("pod");
        let container = self.log_container.as_deref().unwrap_or("container");
        let safe = |value: &str| {
            value
                .chars()
                .map(|c| {
                    if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') {
                        c
                    } else {
                        '-'
                    }
                })
                .collect::<String>()
        };
        let dir = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let file = format!(
            "kmy-rune-{}-{}-{}.log",
            safe(subject),
            safe(container),
            chrono::Local::now().format("%Y%m%d-%H%M%S")
        );
        let path = dir.join(file);
        self.log_export_path = TextEdit::new(path.to_string_lossy().into_owned());
        self.log_export_open = true;
        self.log_export_error = None;
    }

    /// Write the currently visible lines to the path in the export form.
    pub fn save_log_export(&mut self) -> bool {
        let path = self.log_export_path.text.trim().to_string();
        if path.is_empty() {
            self.log_export_error = Some("Enter a file path first.".to_string());
            return false;
        }
        if self.log_lines.is_empty() {
            self.log_export_error = Some("No log lines to export.".to_string());
            return false;
        }
        let text = self.log_text();
        let content = if text.is_empty() {
            text
        } else {
            format!("{text}\n")
        };
        match std::fs::write(&path, content) {
            Ok(()) => {
                self.log_export_open = false;
                self.log_export_error = None;
                self.push_toast(true, format!("Exported logs to {path}"));
                true
            }
            Err(error) => {
                self.log_export_error = Some(format!("Export failed: {error}"));
                false
            }
        }
    }

    /// Open one of the three live detail inspectors. Closing the others keeps
    /// one cache/request slot visible per tab.
    pub(crate) fn open_node_detail(&mut self, name: &str) {
        self.node_inspector = Some(NodeInspector {
            name: name.into(),
            tab: InspectorTab::Describe,
            detail: None,
            request: 0,
        });
        self.reload_node_detail();
    }
    pub(crate) fn reload_node_detail(&mut self) {
        if let Some(i) = &mut self.node_inspector {
            i.request += 1;
            i.detail = None;
            let (request, name) = (i.request, i.name.clone());
            self.dispatch(UiEvent::LoadNodeDetail { request, name });
        }
    }
    pub(crate) fn open_service_detail(&mut self, namespace: &str, name: &str) {
        self.service_inspector = Some(ServiceInspector {
            namespace: namespace.into(),
            name: name.into(),
            tab: InspectorTab::Describe,
            detail: None,
            request: 0,
        });
        self.reload_service_detail();
    }
    pub(crate) fn reload_service_detail(&mut self) {
        if let Some(i) = &mut self.service_inspector {
            i.request += 1;
            i.detail = None;
            let (request, namespace, name) = (i.request, i.namespace.clone(), i.name.clone());
            self.dispatch(UiEvent::LoadServiceDetail {
                request,
                namespace,
                name,
            });
        }
    }
    pub(crate) fn open_namespace_detail(&mut self, name: &str) {
        self.namespace_inspector = Some(NamespaceInspector {
            name: name.into(),
            tab: InspectorTab::Describe,
            detail: None,
            request: 0,
        });
        self.reload_namespace_detail();
    }
    pub(crate) fn reload_namespace_detail(&mut self) {
        if let Some(i) = &mut self.namespace_inspector {
            i.request += 1;
            i.detail = None;
            let (request, name) = (i.request, i.name.clone());
            self.dispatch(UiEvent::LoadNamespaceDetail { request, name });
        }
    }

    pub(crate) fn open_palette(&mut self) {
        self.palette_open = true;
        self.palette_query = TextEdit::default();
        self.palette_index = 0;
        self.ns_menu_open = false;
        self.context_menu = false;
        self.pod_menu = None;
    }
    pub(crate) fn close_palette(&mut self) {
        self.palette_open = false;
        self.palette_query = TextEdit::default();
        self.palette_index = 0;
    }
    /// Every navigation target plus the handful of actions that aren't a tab.
    pub(crate) fn palette_entries(&self) -> Vec<PaletteEntry> {
        let query = self.palette_query.text.trim().to_lowercase();
        let mut entries: Vec<PaletteEntry> = NavTab::ALL
            .into_iter()
            .filter(|tab| {
                (!tab.needs_gateway_api() || self.gateway_api)
                    && (!tab.needs_calico() || self.calico.is_some())
                    && (!tab.needs_cilium() || self.cilium.is_some())
            })
            .map(|tab| PaletteEntry {
                label: format!("Go to {}", tab.label()),
                hint: "Navigate".into(),
                action: PaletteAction::Navigate(tab),
            })
            .collect();
        entries.extend([
            PaletteEntry {
                label: "Refresh cluster data".into(),
                hint: "Action".into(),
                action: PaletteAction::Refresh,
            },
            PaletteEntry {
                label: "Toggle dark / light theme".into(),
                hint: "Action".into(),
                action: PaletteAction::ToggleTheme,
            },
            PaletteEntry {
                label: "Create namespace".into(),
                hint: "Action".into(),
                action: PaletteAction::NewNamespace,
            },
        ]);
        if !query.is_empty() {
            entries.retain(|entry| {
                format!("{} {}", entry.label, entry.hint)
                    .to_lowercase()
                    .contains(&query)
            });
        }
        entries
    }
    pub(crate) fn move_palette(&mut self, delta: i32) {
        let len = self.palette_entries().len();
        if len == 0 {
            self.palette_index = 0;
            return;
        }
        self.palette_index = (self.palette_index as i32 + delta).rem_euclid(len as i32) as usize;
    }
    pub(crate) fn run_palette(&mut self) {
        let Some(entry) = self
            .palette_entries()
            .get(self.palette_index)
            .map(|e| e.action)
        else {
            self.close_palette();
            return;
        };
        self.close_palette();
        match entry {
            PaletteAction::Navigate(tab) => {
                self.active_tab = tab;
                self.ns_menu_open = false;
                self.pod_menu = None;
            }
            PaletteAction::Refresh => {
                self.error_message = None;
                self.dispatch(UiEvent::RefreshAll);
            }
            PaletteAction::ToggleTheme => self.toggle_theme(),
            PaletteAction::NewNamespace => {
                self.active_tab = NavTab::Namespaces;
                self.open_namespace_form();
            }
        }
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

    /// The operator Installation summary, when Calico is installed via operator.
    pub fn calico_installation(&self) -> Option<&CalicoInstallation> {
        self.calico.as_ref()?.installation.as_ref()
    }

    /// Calico system pods from the watched pod list.
    pub fn calico_component_pods(&self) -> impl Iterator<Item = &PodSummary> {
        self.pods.iter().filter(|pod| {
            pod.namespace == "calico-system"
                || pod.namespace == "tigera-system"
                || pod.name.starts_with("calico-")
        })
    }

    /// Cilium system pods (agent, operator, envoy, relay, UI) from the watched pod list.
    pub fn cilium_component_pods(&self) -> impl Iterator<Item = &PodSummary> {
        self.pods.iter().filter(|pod| {
            pod.namespace == "cilium-system"
                || pod.name.starts_with("cilium-")
                || pod.name.starts_with("hubble-")
                || matches!(
                    pod.labels.get("k8s-app").map(String::as_str),
                    Some(
                        "cilium"
                            | "cilium-operator"
                            | "cilium-envoy"
                            | "hubble-relay"
                            | "hubble-ui"
                    )
                )
        })
    }

    /// Optional Hubble Relay pods in the current pod snapshot.
    pub fn cilium_hubble_relay_pods(&self) -> impl Iterator<Item = &PodSummary> {
        self.pods.iter().filter(|pod| {
            pod.name.starts_with("hubble-relay")
                || pod
                    .labels
                    .get("k8s-app")
                    .is_some_and(|v| v == "hubble-relay")
                || pod
                    .labels
                    .get("app.kubernetes.io/name")
                    .is_some_and(|v| v == "hubble-relay")
        })
    }

    /// Optional Hubble UI pods in the current pod snapshot.
    pub fn cilium_hubble_ui_pods(&self) -> impl Iterator<Item = &PodSummary> {
        self.pods.iter().filter(|pod| {
            pod.name.starts_with("hubble-ui")
                || pod.labels.get("k8s-app").is_some_and(|v| v == "hubble-ui")
                || pod
                    .labels
                    .get("app.kubernetes.io/name")
                    .is_some_and(|v| v == "hubble-ui")
        })
    }

    pub fn selected_cilium_policy_summary(&self) -> Option<&CiliumPolicySummary> {
        let id = self.selected_cilium_policy.as_deref()?;
        self.cilium.as_ref()?.policies.iter().find(|p| p.id() == id)
    }

    pub fn filtered_cilium_policies(&self) -> impl Iterator<Item = &CiliumPolicySummary> {
        let q = self.search_query.trim().to_lowercase();
        let ns = self.selected_namespace.as_deref();
        self.cilium
            .iter()
            .flat_map(|c| &c.policies)
            .filter(move |p| {
                if let (Some(filter), Some(scope)) = (ns, p.namespace.as_deref())
                    && filter != scope
                {
                    return false;
                }
                let matches = |s: &str| s.to_lowercase().contains(&q);
                q.is_empty()
                    || matches(&p.name)
                    || matches(&p.kind)
                    || matches(p.namespace.as_deref().unwrap_or("cluster"))
                    || p.specs.iter().any(|spec| {
                        spec.endpoint_selector.as_deref().is_some_and(matches)
                            || spec.node_selector.as_deref().is_some_and(matches)
                            || spec.description.as_deref().is_some_and(matches)
                            || [("ingress", &spec.ingress), ("egress", &spec.egress)]
                                .iter()
                                .any(|(name, d)| {
                                    (!d.allow.is_empty() && matches(name))
                                        || (!d.deny.is_empty() && matches(&format!("{name}Deny")))
                                        || (d.default_deny() && matches("default-deny"))
                                        || d.allow.iter().chain(&d.deny).any(|rule| matches(rule))
                                })
                    })
            })
    }

    /// Filter Calico policies by namespace and search query.
    pub fn filtered_calico_policies(&self) -> impl Iterator<Item = &CalicoPolicy> {
        let ns = self.selected_namespace.as_deref();
        let q = self.search_query.to_lowercase();
        self.calico
            .iter()
            .flat_map(|snapshot| snapshot.policies.iter())
            .filter(move |policy| {
                let ns_match = ns.is_none_or(|n| {
                    policy.namespace.as_deref() == Some(n) || policy.namespace.is_none()
                });
                let q_match = q.is_empty()
                    || policy.name.to_lowercase().contains(&q)
                    || policy.kind.to_lowercase().contains(&q)
                    || policy
                        .namespace
                        .as_deref()
                        .unwrap_or("global")
                        .to_lowercase()
                        .contains(&q)
                    || policy.tier.to_lowercase().contains(&q)
                    || policy
                        .selector
                        .as_ref()
                        .is_some_and(|selector| selector.to_lowercase().contains(&q))
                    || policy
                        .namespace_selector
                        .as_ref()
                        .is_some_and(|selector| selector.to_lowercase().contains(&q))
                    || policy
                        .policy_types
                        .iter()
                        .any(|policy_type| policy_type.to_lowercase().contains(&q))
                    || policy
                        .ingress
                        .iter()
                        .chain(policy.egress.iter())
                        .any(|rule| rule.to_lowercase().contains(&q));
                ns_match && q_match
            })
    }

    /// The Calico policy open in the detail panel.
    pub fn selected_calico_policy_summary(&self) -> Option<&CalicoPolicy> {
        let selected = self.selected_calico_policy.as_deref()?;
        self.calico
            .as_ref()?
            .policies
            .iter()
            .find(|policy| policy.id() == selected)
    }

    /// Filter Calico IP pools by search query.
    pub fn filtered_calico_pools(&self) -> impl Iterator<Item = &CalicoIpPool> {
        let q = self.search_query.to_lowercase();
        self.calico
            .iter()
            .flat_map(|snapshot| snapshot.pools.iter())
            .filter(move |pool| {
                q.is_empty()
                    || pool.name.to_lowercase().contains(&q)
                    || pool.cidr.to_lowercase().contains(&q)
                    || pool
                        .assignment_mode
                        .as_ref()
                        .is_some_and(|mode| mode.to_lowercase().contains(&q))
                    || pool
                        .node_selector
                        .as_ref()
                        .is_some_and(|selector| selector.to_lowercase().contains(&q))
                    || pool
                        .encapsulation
                        .as_ref()
                        .is_some_and(|encapsulation| encapsulation.to_lowercase().contains(&q))
                    || pool
                        .allowed_uses
                        .iter()
                        .any(|usage| usage.to_lowercase().contains(&q))
            })
    }

    /// Filter Calico IPAM blocks by search query.
    pub fn filtered_calico_ipam_blocks(&self) -> impl Iterator<Item = &CalicoIpamBlock> {
        let q = self.search_query.to_lowercase();
        self.calico
            .iter()
            .flat_map(|snapshot| snapshot.ipam_blocks.iter())
            .filter(move |block| {
                q.is_empty()
                    || block.cidr.to_lowercase().contains(&q)
                    || block
                        .node
                        .as_ref()
                        .is_some_and(|node| node.to_lowercase().contains(&q))
                    || block
                        .state
                        .as_ref()
                        .is_some_and(|state| state.to_lowercase().contains(&q))
            })
    }

    /// Whether Calico writes through projectcalico.org/v3 are available.
    pub fn calico_editing_available(&self) -> bool {
        self.calico
            .as_ref()
            .is_some_and(|snapshot| snapshot.v3.is_available())
    }

    fn calico_write_allowed(&mut self, kind: EditableKind) -> bool {
        if !kind.is_calico() || self.calico_editing_available() {
            return true;
        }
        let message = self
            .calico
            .as_ref()
            .and_then(|snapshot| snapshot.v3.notice())
            .unwrap_or_else(|| "Calico editing is disabled".into());
        self.push_toast(false, message);
        false
    }

    /// Whether any editable Cilium CRD was listed successfully.
    pub fn cilium_editing_available(&self) -> bool {
        self.cilium.as_ref().is_some_and(|snapshot| {
            [
                EditableKind::CiliumNetworkPolicy,
                EditableKind::CiliumClusterwideNetworkPolicy,
                EditableKind::CiliumCIDRGroup,
                EditableKind::CiliumLoadBalancerIPPool,
                EditableKind::CiliumPodIPPool,
                EditableKind::CiliumL2AnnouncementPolicy,
            ]
            .iter()
            .any(|kind| snapshot.kind_available(kind.label()))
        })
    }

    /// Whether edits for this Cilium kind are enabled by the current snapshot.
    pub fn cilium_kind_editable(&self, kind: EditableKind) -> bool {
        kind.is_cilium()
            && self
                .cilium
                .as_ref()
                .is_some_and(|snapshot| snapshot.kind_available(kind.label()))
    }

    fn cilium_write_allowed(&mut self, kind: EditableKind) -> bool {
        if !kind.is_cilium() || self.cilium_kind_editable(kind) {
            return true;
        }
        let message = match self.cilium.as_ref() {
            Some(snapshot) if !snapshot.access_warnings.is_empty() => format!(
                "Cilium editing is disabled for {}: the CRD or API version is unavailable, or list access was denied. See the partial Cilium view warnings.",
                kind.label()
            ),
            Some(_) => format!(
                "Cilium editing is disabled for {}: the CRD or API version is not available.",
                kind.label()
            ),
            None => "Cilium editing is disabled: no Cilium CRDs were detected.".into(),
        };
        self.push_toast(false, message);
        false
    }

    /// Filter the remaining Calico resources by namespace and search query.
    pub fn filtered_calico_resources(&self) -> impl Iterator<Item = &CalicoResourceSummary> {
        let ns = self.selected_namespace.as_deref();
        let q = self.search_query.to_lowercase();
        self.calico
            .iter()
            .flat_map(|snapshot| snapshot.resources.iter())
            .filter(move |resource| {
                let ns_match = ns.is_none_or(|n| {
                    resource.namespace.as_deref() == Some(n) || resource.namespace.is_none()
                });
                let q_match = q.is_empty()
                    || resource.kind.to_lowercase().contains(&q)
                    || resource.name.to_lowercase().contains(&q)
                    || resource
                        .namespace
                        .as_deref()
                        .unwrap_or("cluster")
                        .to_lowercase()
                        .contains(&q)
                    || resource
                        .detail
                        .as_deref()
                        .is_some_and(|detail| detail.to_lowercase().contains(&q));
                ns_match && q_match
            })
    }

    /// Filter Calico BGP configurations by search query.
    pub fn filtered_calico_bgp_configs(&self) -> impl Iterator<Item = &CalicoBgpConfig> {
        let q = self.search_query.to_lowercase();
        self.calico
            .iter()
            .flat_map(|snapshot| snapshot.bgp_configs.iter())
            .filter(move |config| {
                q.is_empty()
                    || config.name.to_lowercase().contains(&q)
                    || config
                        .log_level
                        .as_ref()
                        .is_some_and(|level| level.to_lowercase().contains(&q))
                    || config
                        .as_number
                        .is_some_and(|asn| asn.to_string().contains(&q))
            })
    }

    /// Filter Calico BGP peers by search query.
    pub fn filtered_calico_bgp_peers(&self) -> impl Iterator<Item = &CalicoBgpPeer> {
        let q = self.search_query.to_lowercase();
        self.calico
            .iter()
            .flat_map(|snapshot| snapshot.bgp_peers.iter())
            .filter(move |peer| {
                q.is_empty()
                    || peer.name.to_lowercase().contains(&q)
                    || peer
                        .node
                        .as_ref()
                        .is_some_and(|node| node.to_lowercase().contains(&q))
                    || peer
                        .peer_ip
                        .as_ref()
                        .is_some_and(|ip| ip.to_lowercase().contains(&q))
                    || peer
                        .as_number
                        .is_some_and(|asn| asn.to_string().contains(&q))
                    || peer
                        .node_selector
                        .as_ref()
                        .is_some_and(|selector| selector.to_lowercase().contains(&q))
                    || peer
                        .peer_selector
                        .as_ref()
                        .is_some_and(|selector| selector.to_lowercase().contains(&q))
            })
    }

    /// Kubernetes events relevant to Calico components or resources.
    pub fn calico_events(&self) -> impl Iterator<Item = &EventSummary> {
        self.events.iter().filter(|event| {
            matches!(
                event.namespace.as_str(),
                "calico-system" | "tigera-system" | "calico-apiserver"
            ) || ["calico", "tigera", "felix", "typha"].iter().any(|needle| {
                event.object.to_lowercase().contains(needle)
                    || event.source.to_lowercase().contains(needle)
            })
        })
    }

    /// Diagnostics derived from the Calico snapshot, component pods and events.
    pub fn calico_diagnostics(&self) -> Vec<CalicoDiagnostic> {
        let Some(snapshot) = &self.calico else {
            return Vec::new();
        };
        let mut diagnostics = Vec::new();
        let mut push =
            |severity: CalicoDiagnosticSeverity, category: &'static str, message: String| {
                diagnostics.push(CalicoDiagnostic {
                    severity,
                    category,
                    message,
                });
            };

        // Optional resources skipped because of RBAC/API failures.
        for warning in &snapshot.access_warnings {
            push(CalicoDiagnosticSeverity::Warning, "Access", warning.clone());
        }

        // Component pod health, readiness, restarts and container states.
        for pod in self.calico_component_pods() {
            let unhealthy = !matches!(
                pod.status,
                PodPhase::Running | PodPhase::Completed | PodPhase::Succeeded
            );
            if unhealthy {
                let severity = match pod.status {
                    PodPhase::CrashLoopBackOff
                    | PodPhase::ImagePullBackOff
                    | PodPhase::Failed
                    | PodPhase::Error => CalicoDiagnosticSeverity::Critical,
                    _ => CalicoDiagnosticSeverity::Warning,
                };
                push(
                    severity,
                    "Pod",
                    format!(
                        "Pod {}/{} is {} (ready {})",
                        pod.namespace, pod.name, pod.status, pod.ready
                    ),
                );
            } else if let Some((ready, total)) = pod.ready.split_once('/')
                && let (Ok(ready), Ok(total)) =
                    (ready.trim().parse::<u32>(), total.trim().parse::<u32>())
                && total > 0
                && ready < total
            {
                push(
                    CalicoDiagnosticSeverity::Warning,
                    "Pod",
                    format!(
                        "Pod {}/{} is only {}/{} ready",
                        pod.namespace, pod.name, ready, total
                    ),
                );
            }
            if pod.restarts > 0 {
                push(
                    CalicoDiagnosticSeverity::Warning,
                    "Pod",
                    format!(
                        "Pod {}/{} has {} restart(s)",
                        pod.namespace, pod.name, pod.restarts
                    ),
                );
            }
            for container in pod.containers.iter().chain(pod.init_containers.iter()) {
                match &container.state {
                    ContainerState::Waiting { reason } => {
                        let reason = reason.as_deref().unwrap_or("Waiting");
                        let severity = if matches!(
                            reason,
                            "CrashLoopBackOff"
                                | "ImagePullBackOff"
                                | "ErrImagePull"
                                | "CreateContainerConfigError"
                        ) {
                            CalicoDiagnosticSeverity::Critical
                        } else {
                            CalicoDiagnosticSeverity::Warning
                        };
                        push(
                            severity,
                            "Pod",
                            format!(
                                "Container {}/{}/{} is waiting: {reason}",
                                pod.namespace, pod.name, container.name
                            ),
                        );
                    }
                    ContainerState::Terminated {
                        exit_code, reason, ..
                    } if *exit_code != 0 => {
                        let reason = reason
                            .as_deref()
                            .map(|reason| format!(" ({reason})"))
                            .unwrap_or_default();
                        push(
                            CalicoDiagnosticSeverity::Critical,
                            "Pod",
                            format!(
                                "Container {}/{}/{} terminated with exit code {exit_code}{reason}",
                                pod.namespace, pod.name, container.name
                            ),
                        );
                    }
                    _ => {}
                }
            }
        }

        // Operator Installation conditions.
        if let Some(installation) = &snapshot.installation {
            for condition in &installation.conditions {
                let condition_type = condition.condition_type.as_deref().unwrap_or("Condition");
                let status = condition.status.as_deref().unwrap_or("Unknown");
                let reason = condition
                    .reason
                    .as_deref()
                    .map(|reason| format!(" ({reason})"))
                    .unwrap_or_default();
                let message = condition
                    .message
                    .as_deref()
                    .map(|message| format!(": {message}"))
                    .unwrap_or_default();
                let severity = match (condition_type, status) {
                    ("Degraded", "True") => Some(CalicoDiagnosticSeverity::Critical),
                    ("Available", status) if status != "True" => {
                        Some(CalicoDiagnosticSeverity::Warning)
                    }
                    ("Degraded", status) if status != "False" => {
                        Some(CalicoDiagnosticSeverity::Warning)
                    }
                    ("Progressing", "True") => Some(CalicoDiagnosticSeverity::Info),
                    ("Available", _) | ("Degraded", _) | ("Progressing", _) => None,
                    (_, "False") | (_, "True") => None,
                    _ => Some(CalicoDiagnosticSeverity::Info),
                };
                if let Some(severity) = severity {
                    push(
                        severity,
                        "Condition",
                        format!(
                            "Installation condition {condition_type}={status}{reason}{message}"
                        ),
                    );
                }
            }
        }

        // IPAM utilization and exhausted blocks.
        for utilization in snapshot.pool_utilization() {
            if utilization.is_full() {
                push(
                    CalicoDiagnosticSeverity::Critical,
                    "IPAM",
                    format!(
                        "IP pool {} is fully allocated ({}/{})",
                        utilization.pool, utilization.allocated, utilization.total
                    ),
                );
            } else if utilization.is_high() {
                push(
                    CalicoDiagnosticSeverity::Warning,
                    "IPAM",
                    format!(
                        "IP pool {} is at {:.0}% allocation ({}/{})",
                        utilization.pool,
                        utilization.percent(),
                        utilization.allocated,
                        utilization.total
                    ),
                );
            }
        }
        let full_blocks = snapshot
            .ipam_blocks
            .iter()
            .filter(|block| block.total > 0 && block.allocated >= block.total)
            .count();
        if full_blocks > 0 {
            push(
                CalicoDiagnosticSeverity::Warning,
                "IPAM",
                format!("{full_blocks} IPAM block(s) are fully allocated"),
            );
        }

        // BGP session status reported by CalicoNodeStatus.
        if !snapshot.node_status_available {
            push(
                CalicoDiagnosticSeverity::Info,
                "BGP",
                "CalicoNodeStatus CRD is not available; BGP session status was not collected."
                    .into(),
            );
        } else if snapshot.node_statuses.is_empty() {
            if snapshot.bgp_peers.is_empty() {
                push(
                    CalicoDiagnosticSeverity::Info,
                    "BGP",
                    "No CalicoNodeStatus objects found; BGP session status is not reported.".into(),
                );
            } else {
                push(
                    CalicoDiagnosticSeverity::Warning,
                    "BGP",
                    "No CalicoNodeStatus objects found; BGP session status is not reported.".into(),
                );
            }
        }
        for node in &snapshot.node_statuses {
            let label = node.node.as_deref().unwrap_or(&node.name);
            let mut flagged = false;
            for peer in &node.peers {
                if !peer.state.eq_ignore_ascii_case("Established") {
                    flagged = true;
                    push(
                        CalicoDiagnosticSeverity::Warning,
                        "BGP",
                        format!(
                            "BGP peer {} ({}) on node {label} is {}",
                            peer.peer_ip, peer.family, peer.state
                        ),
                    );
                }
            }
            let not_established =
                node.not_established_v4.unwrap_or(0) + node.not_established_v6.unwrap_or(0);
            if not_established > 0 && !flagged {
                push(
                    CalicoDiagnosticSeverity::Warning,
                    "BGP",
                    format!(
                        "Node {label} reports {not_established} BGP session(s) not established"
                    ),
                );
            }
        }

        // Recent Calico warning events.
        for event in self
            .calico_events()
            .filter(|event| event.event_type == EventType::Warning)
            .take(5)
        {
            push(
                CalicoDiagnosticSeverity::Warning,
                "Event",
                format!(
                    "Calico warning event {} on {}: {}",
                    event.reason, event.object, event.message
                ),
            );
        }

        diagnostics.sort_by_key(|diagnostic| match diagnostic.severity {
            CalicoDiagnosticSeverity::Critical => 0,
            CalicoDiagnosticSeverity::Warning => 1,
            CalicoDiagnosticSeverity::Info => 2,
        });
        diagnostics
    }

    /// Kubernetes events relevant to Cilium or Hubble components and resources.
    pub fn cilium_events(&self) -> impl Iterator<Item = &EventSummary> {
        self.events.iter().filter(|event| {
            event.namespace == "cilium-system"
                || ["cilium", "hubble"].iter().any(|needle| {
                    event.object.to_lowercase().contains(needle)
                        || event.source.to_lowercase().contains(needle)
                        || event.name.to_lowercase().contains(needle)
                })
        })
    }

    /// Diagnostics derived from the Cilium snapshot, component pods and events.
    pub fn cilium_diagnostics(&self) -> Vec<CiliumDiagnostic> {
        let Some(snapshot) = &self.cilium else {
            return Vec::new();
        };
        let mut diagnostics = Vec::new();
        let mut push =
            |severity: CiliumDiagnosticSeverity, category: &'static str, message: String| {
                diagnostics.push(CiliumDiagnostic {
                    severity,
                    category,
                    message,
                });
            };

        for warning in &snapshot.access_warnings {
            push(CiliumDiagnosticSeverity::Warning, "Access", warning.clone());
        }

        // Configuration anomalies and optional Hubble state.
        if let Some(config) = &snapshot.config {
            if let Some(mode) = config
                .cni_chaining_mode
                .as_deref()
                .filter(|mode| !mode.is_empty() && !matches!(*mode, "none" | "disabled" | "false"))
            {
                push(
                    CiliumDiagnosticSeverity::Info,
                    "Config",
                    format!(
                        "Cilium is running in CNI chaining mode {mode}; some features depend on the chained CNI."
                    ),
                );
            }
            if config
                .ipam
                .as_deref()
                .is_none_or(|ipam| ipam.trim().is_empty())
            {
                push(
                    CiliumDiagnosticSeverity::Warning,
                    "Config",
                    "Cilium IPAM mode is not configured in cilium-config.".into(),
                );
            }
            if let Some(value) = config
                .kube_proxy_replacement
                .as_deref()
                .filter(|value| !value.is_empty())
            {
                let normalized = value.to_ascii_lowercase();
                if !matches!(
                    normalized.as_str(),
                    "true" | "false" | "disabled" | "strict" | "probe" | "partial" | "auto"
                ) {
                    push(
                        CiliumDiagnosticSeverity::Warning,
                        "Config",
                        format!(
                            "Unrecognized kube-proxy-replacement value '{value}' in cilium-config."
                        ),
                    );
                } else if !matches!(normalized.as_str(), "false" | "disabled")
                    && self
                        .pods
                        .iter()
                        .any(|pod| pod.name.starts_with("kube-proxy"))
                {
                    push(
                        CiliumDiagnosticSeverity::Warning,
                        "Config",
                        format!(
                            "kube-proxy replacement is '{value}' while kube-proxy pods are present in the current snapshot."
                        ),
                    );
                }
            }
            let hubble_enabled = config.hubble_enabled.as_deref().is_some_and(|value| {
                matches!(value.to_ascii_lowercase().as_str(), "true" | "1" | "yes")
            });
            if hubble_enabled && self.cilium_hubble_relay_pods().next().is_none() {
                push(
                    CiliumDiagnosticSeverity::Info,
                    "Config",
                    "Hubble is enabled but no Hubble Relay pod is present in the current pod snapshot.".into(),
                );
            }
        }

        // Component pod health, readiness, restarts and container states.
        for pod in self.cilium_component_pods() {
            let unhealthy = !matches!(
                pod.status,
                PodPhase::Running | PodPhase::Completed | PodPhase::Succeeded
            );
            if unhealthy {
                let severity = match pod.status {
                    PodPhase::CrashLoopBackOff
                    | PodPhase::ImagePullBackOff
                    | PodPhase::Failed
                    | PodPhase::Error => CiliumDiagnosticSeverity::Critical,
                    _ => CiliumDiagnosticSeverity::Warning,
                };
                push(
                    severity,
                    "Pod",
                    format!(
                        "Pod {}/{} is {} (ready {})",
                        pod.namespace, pod.name, pod.status, pod.ready
                    ),
                );
            } else if let Some((ready, total)) = pod.ready.split_once('/')
                && let (Ok(ready), Ok(total)) =
                    (ready.trim().parse::<u32>(), total.trim().parse::<u32>())
                && total > 0
                && ready < total
            {
                push(
                    CiliumDiagnosticSeverity::Warning,
                    "Pod",
                    format!(
                        "Pod {}/{} is only {}/{} ready",
                        pod.namespace, pod.name, ready, total
                    ),
                );
            }
            if pod.restarts > 0 {
                push(
                    CiliumDiagnosticSeverity::Warning,
                    "Pod",
                    format!(
                        "Pod {}/{} has {} restart(s)",
                        pod.namespace, pod.name, pod.restarts
                    ),
                );
            }
            for container in pod.containers.iter().chain(pod.init_containers.iter()) {
                match &container.state {
                    ContainerState::Waiting { reason } => {
                        let reason = reason.as_deref().unwrap_or("Waiting");
                        let severity = if matches!(
                            reason,
                            "CrashLoopBackOff"
                                | "ImagePullBackOff"
                                | "ErrImagePull"
                                | "CreateContainerConfigError"
                        ) {
                            CiliumDiagnosticSeverity::Critical
                        } else {
                            CiliumDiagnosticSeverity::Warning
                        };
                        push(
                            severity,
                            "Pod",
                            format!(
                                "Container {}/{}/{} is waiting: {reason}",
                                pod.namespace, pod.name, container.name
                            ),
                        );
                    }
                    ContainerState::Terminated {
                        exit_code, reason, ..
                    } if *exit_code != 0 => {
                        let reason = reason
                            .as_deref()
                            .map(|reason| format!(" ({reason})"))
                            .unwrap_or_default();
                        push(
                            CiliumDiagnosticSeverity::Critical,
                            "Pod",
                            format!(
                                "Container {}/{}/{} terminated with exit code {exit_code}{reason}",
                                pod.namespace, pod.name, container.name
                            ),
                        );
                    }
                    _ => {}
                }
            }
        }

        // Endpoint state and identity completeness.
        for endpoint in &snapshot.endpoints {
            let label = format!("{}/{}", endpoint.namespace, endpoint.name);
            match endpoint.state.as_deref() {
                Some(state) if state.eq_ignore_ascii_case("ready") => {}
                Some(state) => push(
                    CiliumDiagnosticSeverity::Warning,
                    "Endpoint",
                    format!("CiliumEndpoint {label} is {state}"),
                ),
                None => push(
                    CiliumDiagnosticSeverity::Warning,
                    "Endpoint",
                    format!("CiliumEndpoint {label} has no reported state"),
                ),
            }
            if endpoint.identity_id.is_none() {
                push(
                    CiliumDiagnosticSeverity::Warning,
                    "Endpoint",
                    format!("CiliumEndpoint {label} has no Cilium identity"),
                );
            } else if endpoint.identity_labels == 0 {
                push(
                    CiliumDiagnosticSeverity::Warning,
                    "Endpoint",
                    format!("CiliumEndpoint {label} identity has no labels"),
                );
            }
        }

        // Node IPAM status reported by cilium-operator.
        for node in &snapshot.nodes {
            if let Some(error) = &node.operator_error {
                push(
                    CiliumDiagnosticSeverity::Critical,
                    "IPAM",
                    format!(
                        "CiliumNode {} reports an IPAM operator error: {error}",
                        node.name
                    ),
                );
            }
            if !node.depleted_pod_cidrs.is_empty() {
                push(
                    CiliumDiagnosticSeverity::Warning,
                    "IPAM",
                    format!(
                        "CiliumNode {} has {} depleted pod CIDR(s): {}",
                        node.name,
                        node.depleted_pod_cidrs.len(),
                        node.depleted_pod_cidrs.join(", ")
                    ),
                );
            }
            if node.pod_cidrs.is_empty() && node.ipam_pools == 0 {
                push(
                    CiliumDiagnosticSeverity::Warning,
                    "IPAM",
                    format!("CiliumNode {} has no pod CIDRs or IPAM pools.", node.name),
                );
            }
        }

        // Pool and CIDR group completeness.
        for group in &snapshot.cidr_groups {
            if group.cidrs.is_empty() {
                push(
                    CiliumDiagnosticSeverity::Warning,
                    "CIDR",
                    format!("CiliumCIDRGroup {} has no externalCIDRs.", group.name),
                );
            }
        }
        for pool in &snapshot.lb_ip_pools {
            if pool.cidrs.is_empty() {
                push(
                    CiliumDiagnosticSeverity::Warning,
                    "IPAM",
                    format!("Load balancer IP pool {} defines no CIDRs.", pool.name),
                );
            }
            if pool.detail.as_deref() == Some("disabled") {
                push(
                    CiliumDiagnosticSeverity::Warning,
                    "IPAM",
                    format!("Load balancer IP pool {} is disabled.", pool.name),
                );
            }
        }
        for pool in &snapshot.pod_ip_pools {
            if pool.cidrs.is_empty() {
                push(
                    CiliumDiagnosticSeverity::Warning,
                    "IPAM",
                    format!("Pod IP pool {} defines no CIDRs.", pool.name),
                );
            }
        }

        // Runtime policy shapes that broaden or disable enforcement.
        for policy in &snapshot.policies {
            let id = policy.id();
            for (index, spec) in policy.specs.iter().enumerate() {
                let suffix = if policy.specs.len() > 1 {
                    format!(" spec {}", index + 1)
                } else {
                    String::new()
                };
                if spec.endpoint_selector.as_deref() == Some("{} (all endpoints)")
                    && spec.node_selector.is_none()
                {
                    push(
                        CiliumDiagnosticSeverity::Warning,
                        "Policy",
                        format!(
                            "Policy {id}{suffix} has an empty endpointSelector and selects every endpoint in scope."
                        ),
                    );
                }
                let mut disabled = Vec::new();
                if spec.ingress.enable_default_deny == Some(false) {
                    disabled.push("ingress");
                }
                if spec.egress.enable_default_deny == Some(false) {
                    disabled.push("egress");
                }
                if !disabled.is_empty() {
                    push(
                        CiliumDiagnosticSeverity::Warning,
                        "Policy",
                        format!(
                            "Policy {id}{suffix} explicitly disables default-deny for {}.",
                            disabled.join(" and ")
                        ),
                    );
                }
            }
        }

        // Recent Cilium warning events.
        for event in self
            .cilium_events()
            .filter(|event| event.event_type == EventType::Warning)
            .take(5)
        {
            push(
                CiliumDiagnosticSeverity::Warning,
                "Event",
                format!(
                    "Cilium warning event {} on {}: {}",
                    event.reason, event.object, event.message
                ),
            );
        }

        diagnostics.sort_by_key(|diagnostic| match diagnostic.severity {
            CiliumDiagnosticSeverity::Critical => 0,
            CiliumDiagnosticSeverity::Warning => 1,
            CiliumDiagnosticSeverity::Info => 2,
        });
        diagnostics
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

    pub fn filtered_config_maps(&self) -> impl Iterator<Item = &ConfigMapSummary> {
        let ns = self.selected_namespace.as_deref();
        let q = self.search_query.to_lowercase();
        self.config_maps.iter().filter(move |item| {
            ns.is_none_or(|n| item.namespace == n)
                && (q.is_empty()
                    || item.name.to_lowercase().contains(&q)
                    || item.namespace.to_lowercase().contains(&q)
                    || item.keys.iter().any(|k| k.to_lowercase().contains(&q)))
        })
    }
    pub fn filtered_secrets(&self) -> impl Iterator<Item = &SecretSummary> {
        let ns = self.selected_namespace.as_deref();
        let q = self.search_query.to_lowercase();
        self.secrets.iter().filter(move |item| {
            ns.is_none_or(|n| item.namespace == n)
                && (q.is_empty()
                    || item.name.to_lowercase().contains(&q)
                    || item.namespace.to_lowercase().contains(&q)
                    || item.secret_type.to_lowercase().contains(&q))
        })
    }
    pub fn filtered_stateful_sets(&self) -> impl Iterator<Item = &StatefulSetSummary> {
        let ns = self.selected_namespace.as_deref();
        let q = self.search_query.to_lowercase();
        self.stateful_sets.iter().filter(move |item| {
            ns.is_none_or(|n| item.namespace == n)
                && (q.is_empty()
                    || item.name.to_lowercase().contains(&q)
                    || item.namespace.to_lowercase().contains(&q)
                    || item.image.to_lowercase().contains(&q))
        })
    }
    pub fn filtered_daemon_sets(&self) -> impl Iterator<Item = &DaemonSetSummary> {
        let ns = self.selected_namespace.as_deref();
        let q = self.search_query.to_lowercase();
        self.daemon_sets.iter().filter(move |item| {
            ns.is_none_or(|n| item.namespace == n)
                && (q.is_empty()
                    || item.name.to_lowercase().contains(&q)
                    || item.namespace.to_lowercase().contains(&q)
                    || item.image.to_lowercase().contains(&q))
        })
    }
    pub fn filtered_jobs(&self) -> impl Iterator<Item = &JobSummary> {
        let ns = self.selected_namespace.as_deref();
        let q = self.search_query.to_lowercase();
        self.jobs.iter().filter(move |item| {
            ns.is_none_or(|n| item.namespace == n)
                && (q.is_empty()
                    || item.name.to_lowercase().contains(&q)
                    || item.namespace.to_lowercase().contains(&q)
                    || item.image.to_lowercase().contains(&q)
                    || item
                        .condition
                        .as_ref()
                        .is_some_and(|c| c.to_lowercase().contains(&q)))
        })
    }
    pub fn filtered_cron_jobs(&self) -> impl Iterator<Item = &CronJobSummary> {
        let ns = self.selected_namespace.as_deref();
        let q = self.search_query.to_lowercase();
        self.cron_jobs.iter().filter(move |item| {
            ns.is_none_or(|n| item.namespace == n)
                && (q.is_empty()
                    || item.name.to_lowercase().contains(&q)
                    || item.namespace.to_lowercase().contains(&q)
                    || item.schedule.to_lowercase().contains(&q)
                    || item.image.to_lowercase().contains(&q))
        })
    }
    pub fn filtered_namespaces(&self) -> impl Iterator<Item = &NamespaceSummary> {
        let q = self.search_query.to_lowercase();
        self.namespaces
            .iter()
            .filter(move |item| q.is_empty() || item.name.to_lowercase().contains(&q))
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

/// Open the command palette with Ctrl+K (Cmd+K on macOS) and drive its
/// keyboard selection. Attached both to the root preview and AppSpec fallback.
pub(crate) fn global_key(st: &mut AppState, ev: &rune::KeyEvent, _tx: &mut rune::Tx) -> bool {
    use rune::Key;
    if st.palette_open {
        match &ev.key {
            Key::Escape => {
                st.close_palette();
                return true;
            }
            Key::Enter => {
                st.run_palette();
                return true;
            }
            Key::Up => {
                st.move_palette(-1);
                return true;
            }
            Key::Down => {
                st.move_palette(1);
                return true;
            }
            _ => return false,
        }
    }
    if ev.is_command('k')
        || (ev.mods.ctrl
            && match &ev.key {
                Key::Command(c) => c.eq_ignore_ascii_case(&'k'),
                Key::Text(t) => t.eq_ignore_ascii_case("k"),
                _ => false,
            })
    {
        if st.deploy_dialog.is_some()
            || st.manifest_editor.is_some()
            || st.delete_preview.is_some()
            || st.file_dialog.is_some()
            || st.confirm_dialog.is_some()
        {
            return false;
        }
        st.open_palette();
        return true;
    }
    false
}

fn policy_references_cidr_group(
    specs: &[crate::kube_client::cilium::CiliumPolicySpec],
    group: &str,
) -> bool {
    let mut found = false;
    let mut check = |text: &str| {
        if found {
            return;
        }
        let mut rest = text;
        while let Some(index) = rest.find("cidrGroupRef=") {
            rest = &rest[index + "cidrGroupRef=".len()..];
            let end = rest
                .find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_')))
                .unwrap_or(rest.len());
            if &rest[..end] == group {
                found = true;
                return;
            }
            rest = &rest[end..];
        }
    };
    for spec in specs {
        for direction in [&spec.ingress, &spec.egress] {
            for text in direction.allow.iter().chain(direction.deny.iter()) {
                check(text);
            }
        }
    }
    found
}

fn cilium_cidr_group_references(snapshot: &CiliumSnapshot, group: &str) -> Vec<String> {
    let mut ids: Vec<String> = snapshot
        .policies
        .iter()
        .filter(|policy| policy_references_cidr_group(&policy.specs, group))
        .map(CiliumPolicySummary::id)
        .collect();
    ids.sort();
    ids.dedup();
    ids
}

fn enrich_cilium_delete_preview(
    preview: &mut crate::kube_client::manifest::ManifestDeletePreview,
    snapshot: &CiliumSnapshot,
) {
    match preview.kind {
        EditableKind::CiliumCIDRGroup => {
            let refs = cilium_cidr_group_references(snapshot, &preview.name);
            if !refs.is_empty() {
                preview.warnings.push(format!(
                    "CIDR group is referenced by {} Cilium policy/policies: {}. Deleting it can leave those policies without their intended CIDRs.",
                    refs.len(),
                    refs.join(", ")
                ));
            }
        }
        EditableKind::CiliumPodIPPool if snapshot.pod_ip_pools.len() <= 1 => {
            preview.warnings.push(
                "This is the only Cilium pod IP pool in the snapshot; deleting it can stop new pod IP allocation."
                    .into(),
            );
        }
        EditableKind::CiliumLoadBalancerIPPool if snapshot.lb_ip_pools.len() <= 1 => {
            preview.warnings.push(
                "This is the only Cilium load balancer IP pool in the snapshot; deleting it can stop new Service IP allocation."
                    .into(),
            );
        }
        _ => {}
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
        state.apply(Update::PodDetail(Box::new(pod_detail("older"))));
        state.apply(Update::PodDetailFailed {
            namespace: "prod".into(),
            name: "older".into(),
            message: "old error".into(),
        });
        assert!(state.pod_detail_loading);
        assert!(state.pod_detail_error.is_none());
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

    #[test]
    fn terminal_screen_accepts_keyboard_input() {
        use crate::ui::sessions::{Job, Target};
        let mut state = test_state();
        state.active_tab = NavTab::Connections;
        let (_job, mut session) = Job::terminal(
            Target {
                namespace: "test".into(),
                pod: "web".into(),
            },
            "app".into(),
            "sh",
        );
        let (tx, mut rx) = tokio_mpsc::channel(10);
        session.input = Some(tx);
        state.tools.terminal = Some(session);
        let mut rt = rune::Runtime::new(
            state,
            crate::ui::views::root_view,
            (1200.0, 850.0),
            rune::Env::new(true, 1.0),
        );
        rt.frame(0.0);
        let (x, y) = rt.find("terminal-screen").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.1);
        for key in [rune::Key::Text("pwd".into()), rune::Key::Enter] {
            rt.key(rune::KeyEvent {
                key,
                mods: Default::default(),
            });
            rt.frame(0.1);
        }
        assert_eq!(rx.try_recv().unwrap(), "pwd");
        assert_eq!(rx.try_recv().unwrap(), "\r");
    }

    #[test]
    fn pod_row_opens_inspector_and_narrow_view_keeps_it_accessible() {
        let (mut state, mut commands) = test_state_with_commands();
        state.active_tab = NavTab::Pods;
        state.apply(Update::Pods(vec![pod("web-0", "prod")]));
        let mut rt = rune::Runtime::new(
            state,
            crate::ui::views::root_view,
            (1400.0, 900.0),
            rune::Env::new(true, 1.0),
        );
        rt.frame(0.0);
        let (x, y) = rt
            .find("pod-actions:prod:web-0")
            .expect("visible row actions");
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.0);
        assert!(rt.state.pod_menu.is_some());
        assert!(rt.state.selected_pod_detail.is_none());
        assert!(commands.try_recv().is_err());
        rt.update(|st, _| st.pod_menu = None);
        rt.frame(0.3);
        let (x, y) = rt.find("pod-name:prod:web-0").expect("visible pod");
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.0);
        assert!(matches!(
            commands.try_recv().unwrap(),
            UiEvent::LoadPodDetail { namespace, name } if namespace == "prod" && name == "web-0"
        ));
        assert!(rt.find("pod-inspector").is_some());

        rt.set_viewport((730.0, 700.0), 1.0);
        rt.frame(0.0);
        rt.frame(0.3);
        assert!(rt.find("pod-inspector").is_some());
        assert!(rt.find("pod-name:prod:web-0").is_none());
    }

    #[test]
    fn stalled_rollout_opens_the_exact_deployment_and_ignores_old_responses() {
        let (mut state, mut commands) = test_state_with_commands();
        state.deployments.push(DeploymentSummary {
            namespace: "prod".into(),
            name: "web".into(),
            replicas: 1,
            ready_replicas: 0,
            available_replicas: 0,
            updated_replicas: 1,
            strategy: "RollingUpdate".into(),
            image: "web:latest".into(),
            age_secs: 30,
            conditions: vec![crate::kube_client::deployments::DeploymentCondition {
                condition_type: "Progressing".into(),
                status: "False".into(),
                reason: Some("ProgressDeadlineExceeded".into()),
                message: None,
            }],
            labels: Default::default(),
        });
        let mut rt = rune::Runtime::new(
            state,
            crate::ui::views::root_view,
            (1400.0, 900.0),
            rune::Env::new(true, 1.0),
        );
        rt.frame(0.0);
        let (x, y) = rt.find("stalled:prod:web").expect("Overview rollout link");
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.0);
        assert_eq!(rt.state.active_tab, NavTab::Deployments);
        let UiEvent::LoadDeploymentDetail {
            request,
            namespace,
            name,
        } = commands.try_recv().unwrap()
        else {
            panic!("expected a request for the stalled deployment");
        };
        assert_eq!((namespace.as_str(), name.as_str()), ("prod", "web"));
        assert!(rt.find("deployment-inspector").is_some());

        rt.update(|st, _| {
            st.reload_deployment_detail();
            st.apply(Update::DeploymentDetail {
                request,
                detail: Err(crate::error::Error::InvalidResource("old response".into())),
            });
        });
        assert!(
            rt.state
                .deployment_inspector
                .as_ref()
                .unwrap()
                .detail
                .is_none()
        );
    }

    #[test]
    fn context_picker_isolates_commands_and_resets_cluster_data() {
        let (mut state, mut commands) = test_state_with_commands();
        let kube = Arc::make_mut(&mut state.kube);
        kube.context = Some("dev".into());
        kube.contexts = vec!["dev".into(), "test".into()];
        state.pods.push(pod("web", "prod"));
        state.selected_namespace = Some("prod".into());
        let mut rt = rune::Runtime::new(
            state,
            crate::ui::views::root_view,
            (1000.0, 720.0),
            rune::Env::new(true, 1.0),
        );
        rt.frame(0.0);
        for key in ["context-picker", "context:test"] {
            let (x, y) = rt.find(key).expect("context control visible");
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.0);
            rt.frame(0.5);
        }
        assert!(
            matches!(commands.try_recv().unwrap(),UiEvent::SwitchContext(name) if name=="test")
        );
        rt.state.dispatch(UiEvent::RefreshAll);
        assert!(commands.try_recv().is_err());
        rt.state.apply(Update::SwitchFailed("offline".into()));
        assert_eq!(rt.state.pods.len(), 1);
        assert!(rt.state.switching_to.is_none());
        rt.state.switch_context("test");
        let (mut next, mut next_commands) = test_state_with_commands();
        Arc::make_mut(&mut next.kube).context = Some("test".into());
        rt.state.apply(Update::Connected(Box::new(
            super::super::bridge::Connection {
                backend: Arc::new(super::super::bridge::Backend {
                    kube: next.kube,
                    metrics: next.metrics,
                    alerts: next.alerts,
                    config: AppConfig::default(),
                }),
                commands: next.cmd_tx,
                updates: next.updates,
            },
        )));
        assert!(commands.is_closed());
        assert!(rt.state.pods.is_empty());
        assert!(rt.state.selected_namespace.is_none());
        assert_eq!(rt.state.kube.context.as_deref(), Some("test"));
        rt.state.dispatch(UiEvent::RefreshAll);
        assert!(matches!(next_commands.try_recv(), Ok(UiEvent::RefreshAll)));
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
    fn editor_only_requests_preview_before_confirmation() {
        let (mut state, mut commands) = test_state_with_commands();
        let mut dialog = DeployDialogState::new("prod");
        let draft = "kind: Deployment\n# città\nspec:\n  replicas: 2";
        dialog.yaml_text = TextEdit::new(draft);
        state.deploy_dialog = Some(dialog);
        let mut rt = rune::Runtime::new(
            state,
            crate::ui::views::root_view,
            (800.0, 600.0),
            rune::Env::new(true, 1.0),
        );
        rt.frame(0.0);
        rt.frame(0.3);
        assert!(rt.find("confirm-apply").is_none());
        let (x, y) = rt.find("dry-run").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.0);
        assert!(
            matches!(commands.try_recv().unwrap(), UiEvent::PreviewManifest{namespace,yaml} if namespace=="prod" && yaml==draft)
        );
        assert!(commands.try_recv().is_err());
        rt.update(|st, _| st.apply(Update::ManifestResult(Err("invalid".into()))));
        rt.frame(0.3);
        assert!(rt.find("confirm-apply").is_none());
        assert_eq!(
            rt.state.deploy_dialog.as_ref().unwrap().yaml_text.text,
            draft
        );
    }

    #[test]
    fn long_manifest_scrolls_without_moving_actions() {
        let mut state = test_state();
        state.edit_manifest(EditableKind::ConfigMap, "prod", "app");
        state.apply(Update::ManifestForEdit {
            request: state.manifest_request,
            result: Ok(Snapshot {
                yaml: "# long manifest\n".repeat(150),
                version: "42".into(),
            }),
        });
        let mut rt = rune::Runtime::new(
            state,
            crate::ui::views::root_view,
            (800.0, 600.0),
            rune::Env::new(true, 1.0),
        );
        rt.frame(0.0);
        // Let the editor's opening transition settle before measuring the controls.
        for _ in 0..60 {
            rt.frame(1.0 / 60.0);
        }
        let (x, y) = rt.find("yaml-viewport").unwrap();
        let action = rt.find("dry-run").unwrap();
        let (before, _) = rt.presented("manifest-yaml").unwrap();
        rt.wheel(x, y, -150.0);
        for _ in 0..20 {
            rt.frame(1.0 / 60.0);
        }
        let (after, _) = rt.presented("manifest-yaml").unwrap();
        assert!(after[1] < before[1], "{before:?} -> {after:?}");
        assert_eq!(rt.find("dry-run").unwrap(), action);
    }

    #[test]
    fn create_manifest_editor_previews_and_applies_after_confirmation() {
        let (mut state, mut commands) = test_state_with_commands();
        state.create_manifest(EditableKind::ConfigMap, "prod");
        let editor = state.manifest_editor.as_ref().expect("create editor");
        assert!(editor.creating && !editor.loading && editor.original.is_none());
        assert!(editor.yaml_text.text.contains("kind: ConfigMap"));
        let request = state.manifest_request;
        assert!(commands.try_recv().is_err());

        let mut rt = rune::Runtime::new(
            state,
            crate::ui::views::root_view,
            (800.0, 600.0),
            rune::Env::new(true, 1.0),
        );
        rt.frame(0.0);
        rt.frame(0.3);
        assert!(rt.find("manifest-yaml").is_some());
        assert!(rt.find("confirm-apply").is_none());

        let (x, y) = rt.find("dry-run").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.0);
        assert!(matches!(
            commands.try_recv().unwrap(),
            UiEvent::PreviewManifestCreate { request: r, kind: EditableKind::ConfigMap, namespace, yaml }
                if r == request && namespace == "prod" && yaml.contains("kind: ConfigMap")
        ));

        rt.update(|st, _| {
            st.apply(Update::ManifestEditResult {
                request,
                result: Ok(ManifestEditPreview::for_create_test(
                    EditableKind::ConfigMap,
                    "prod",
                    "app",
                    "--- new\n+++ dry-run\n+kind: ConfigMap\n",
                )),
            })
        });
        rt.frame(0.3);
        let (x, y) = rt.find("confirm-apply").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.0);
        assert!(matches!(
            commands.try_recv().unwrap(),
            UiEvent::ApplyManifestEdit { request: r, preview }
                if r == request && preview.creating && preview.name == "app"
        ));

        rt.update(|st, _| st.apply(Update::ManifestEditApplied { request }));
        rt.frame(0.3);
        assert!(rt.state.manifest_editor.is_none());
    }

    #[test]
    fn resource_tables_create_edit_and_confirm_delete() {
        let (mut state, mut commands) = test_state_with_commands();
        state.active_tab = NavTab::ConfigMaps;
        state.selected_namespace = Some("prod".into());
        state.config_maps = vec![cmap("app", "prod", &["A"])];
        let mut rt = rune::Runtime::new(
            state,
            crate::ui::views::root_view,
            (1400.0, 900.0),
            rune::Env::new(true, 1.0),
        );
        rt.frame(0.0);
        rt.frame(0.3);
        assert!(rt.find("edit-ConfigMap:prod/app").is_some());
        assert!(rt.find("delete-ConfigMap:prod/app").is_some());

        let (x, y) = rt.find("create-ConfigMap").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.3);
        let editor = rt.state.manifest_editor.as_ref().expect("create editor");
        assert!(editor.creating && editor.kind == EditableKind::ConfigMap);
        assert_eq!(editor.namespace, "prod");
        rt.update(|st, _| st.manifest_editor = None);
        rt.frame(0.3);

        let (x, y) = rt.find("delete-ConfigMap:prod/app").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.3);
        assert!(matches!(
            rt.state.confirm_dialog.as_ref().map(|d| &d.action),
            Some(ConfirmAction::DeleteResource {
                kind: EditableKind::ConfigMap,
                namespace,
                name
            }) if namespace == "prod" && name == "app"
        ));
        let (x, y) = rt.find("confirm-action").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.0);
        assert!(matches!(
            commands.try_recv().unwrap(),
            UiEvent::DeleteResource { kind: EditableKind::ConfigMap, namespace, name }
                if namespace == "prod" && name == "app"
        ));
        assert!(rt.state.confirm_dialog.is_none());
    }

    #[test]
    fn existing_manifest_requires_review_and_ignores_stale_loads() {
        let (mut state, mut commands) = test_state_with_commands();
        state.edit_manifest(EditableKind::Pod, "prod", "old");
        let UiEvent::LoadManifestForEdit { request: old, .. } = commands.try_recv().unwrap() else {
            panic!()
        };
        state.manifest_editor = None;
        state.edit_manifest(EditableKind::Service, "prod", "web");
        let UiEvent::LoadManifestForEdit { request, .. } = commands.try_recv().unwrap() else {
            panic!()
        };
        state.apply(Update::ManifestForEdit {
            request: old,
            result: Err("stale".into()),
        });
        assert!(state.manifest_editor.as_ref().unwrap().loading);
        let draft = "kind: Service\n# keep this comment";
        state.apply(Update::ManifestForEdit {
            request,
            result: Ok(Snapshot {
                yaml: draft.into(),
                version: "42".into(),
            }),
        });
        let mut rt = rune::Runtime::new(
            state,
            crate::ui::views::root_view,
            (800.0, 600.0),
            rune::Env::new(true, 1.0),
        );
        rt.frame(0.0);
        rt.frame(0.3);
        assert!(rt.find("confirm-apply").is_none());
        let click = |rt: &mut rune::Runtime<AppState>, key: &str| {
            let (x, y) = rt.find(key).unwrap();
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.0);
        };
        click(&mut rt, "dry-run");
        assert!(
            matches!(commands.try_recv(),Ok(UiEvent::PreviewManifestEdit { original, yaml, .. }) if original.version == "42" && yaml == draft)
        );
        assert!(commands.try_recv().is_err());
        rt.update(|st, _| {
            st.apply(Update::ManifestEditResult {
                request,
                result: Ok(ManifestEditPreview::for_test(
                    EditableKind::Service,
                    "prod",
                    "web",
                    "+  port: 80",
                )),
            })
        });
        rt.frame(0.3);
        click(&mut rt, "confirm-apply");
        assert!(
            matches!(commands.try_recv(),Ok(UiEvent::ApplyManifestEdit{request:r,..}) if r == request)
        );
        rt.update(|st, _| {
            st.apply(Update::ManifestEditResult {
                request,
                result: Err("conflict".into()),
            })
        });
        rt.frame(0.3);
        let editor = rt.state.manifest_editor.as_ref().unwrap();
        assert_eq!(editor.yaml_text.text, draft);
        assert_eq!(editor.error.as_deref(), Some("conflict"));
        assert!(rt.find("confirm-apply").is_none());
        assert!(rt.find("dry-run").is_some());
    }

    #[test]
    fn manifest_error_keeps_draft_for_correction() {
        let mut state = test_state();
        let mut dialog = DeployDialogState::new("prod");
        dialog.yaml_text = TextEdit::new("kind: Deployment");
        dialog.busy = true;
        state.deploy_dialog = Some(dialog);
        state.apply(Update::ManifestResult(Err("invalid manifest".into())));

        let dialog = state.deploy_dialog.expect("editor reopens on failure");
        assert!(!dialog.busy && dialog.preview.is_none());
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
                object_uid: None,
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
                object_uid: None,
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
                object_uid: None,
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
    fn logs_search_pause_resume_and_caps_the_buffer() {
        use crate::kube_client::logs::LogLevel;

        let line = |text: &str| LogLine {
            container: "app".into(),
            line: text.into(),
            level: LogLevel::Info,
        };
        let mut state = test_state();
        state.apply(Update::LogLines(vec![
            line("starting server"),
            line("db error: timeout"),
            line("retrying"),
        ]));

        state.log_search_query = "ERROR".into();
        assert_eq!(state.log_match_count(), 1);
        assert_eq!(state.log_text(), "db error: timeout");
        state.log_search_query.clear();

        state.toggle_log_pause();
        assert!(state.log_paused);
        state.apply(Update::LogLines(vec![
            line("paused one"),
            line("paused two"),
        ]));
        assert_eq!(state.log_lines.len(), 3);
        assert_eq!(state.log_paused_lines.len(), 2);
        assert!(!state.log_text().contains("paused"));

        state.toggle_log_pause();
        assert!(!state.log_paused);
        assert!(state.log_paused_lines.is_empty());
        assert_eq!(state.log_lines.len(), 5);
        assert_eq!(state.log_lines[3].line, "paused one");

        // Both the visible buffer and the paused buffer stay bounded.
        state.toggle_log_pause();
        state.apply(Update::LogLines(
            (0..5_010).map(|i| line(&format!("line {i}"))).collect(),
        ));
        assert_eq!(state.log_paused_lines.len(), 5_000);
        assert_eq!(state.log_paused_lines[0].line, "line 10");
        state.resume_logs();
        assert_eq!(state.log_lines.len(), 5_000);
        assert_eq!(state.log_lines.last().unwrap().line, "line 5009");

        state.clear_logs();
        assert!(state.log_lines.is_empty());
        assert!(!state.log_paused);
    }

    #[test]
    fn logs_export_writes_filtered_text_and_validates_path() {
        use crate::kube_client::logs::LogLevel;

        let line = |text: &str| LogLine {
            container: "app".into(),
            line: text.into(),
            level: LogLevel::Info,
        };
        let mut state = test_state();
        state.selected_pod = Some("prod/web-0".into());
        state.log_container = Some("app".into());
        assert!(!state.save_log_export() || state.log_export_error.is_some());

        state.log_lines = vec![line("ok"), line("error one"), line("error two")];
        state.log_search_query = "error".into();
        state.open_log_export();
        assert!(state.log_export_open);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("pod.log");
        state.log_export_path = TextEdit::new("   ");
        assert!(!state.save_log_export());
        assert!(state.log_export_error.is_some());

        state.log_export_path = TextEdit::new(path.to_string_lossy().into_owned());
        assert!(state.save_log_export());
        assert!(!state.log_export_open);
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "error one\nerror two\n"
        );

        // Exporting when the current filter hides everything writes an empty file.
        state.log_search_query = "missing".into();
        state.open_log_export();
        state.log_export_path = TextEdit::new(path.to_string_lossy().into_owned());
        assert!(state.save_log_export());
        assert!(std::fs::read_to_string(&path).unwrap().is_empty());
    }

    #[test]
    fn logs_view_filters_and_opens_export_form() {
        use crate::kube_client::logs::LogLevel;

        let mut state = test_state();
        state.active_tab = NavTab::Logs;
        state.selected_pod = Some("prod/web-0".into());
        state.log_streaming = true;
        state.log_lines = vec![
            LogLine {
                container: "app".into(),
                line: "server started".into(),
                level: LogLevel::Info,
            },
            LogLine {
                container: "app".into(),
                line: "database error".into(),
                level: LogLevel::Error,
            },
        ];
        let mut rt = rune::Runtime::new(
            state,
            crate::ui::views::root_view,
            (1400.0, 900.0),
            rune::Env::new(true, 1.0),
        );
        rt.frame(0.0);
        for key in [
            "logs-pause",
            "logs-copy",
            "logs-export",
            "logs-stop",
            "logs-search",
        ] {
            assert!(rt.find(key).is_some(), "missing {key}");
        }
        let (x, y) = rt.find("logs-search").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.0);
        for ch in "error".chars() {
            rt.key(rune::KeyEvent {
                key: rune::Key::Text(ch.to_string()),
                mods: Default::default(),
            });
        }
        rt.frame(0.0);
        assert_eq!(rt.state.log_search_query, "error");
        assert_eq!(rt.state.log_match_count(), 1);

        let (x, y) = rt.find("logs-pause").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.0);
        assert!(rt.state.log_paused);
        assert!(rt.find("logs-export").is_some());
        let (x, y) = rt.find("logs-export").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.0);
        assert!(rt.state.log_export_open);
        assert!(rt.find("logs-export-save").is_some());
        let (x, y) = rt.find("logs-export-cancel").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.0);
        assert!(!rt.state.log_export_open);
    }

    #[test]
    fn overview_renders_workload_distribution_cards() {
        let mut state = test_state();
        state.active_tab = NavTab::Overview;
        state.pods = vec![pod("web-0", "prod"), pod("api-0", "prod")];
        let mut rt = rune::Runtime::new(
            state,
            crate::ui::views::root_view,
            (1400.0, 900.0),
            rune::Env::new(true, 1.0),
        );
        rt.frame(0.0);
        assert!(rt.find("overview-pod-distribution").is_some());
        assert!(rt.find("overview-workload-readiness").is_some());
        // Cards stack their children vertically instead of overflowing sideways.
        let (distribution, _) = rt.presented("overview-pod-distribution").unwrap();
        assert!(
            distribution[3] > 100.0,
            "pod distribution card should be taller than one row: {distribution:?}"
        );
        let (readiness, _) = rt.presented("overview-workload-readiness").unwrap();
        assert!(
            readiness[3] > 80.0,
            "workload readiness card should be taller than one row: {readiness:?}"
        );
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

    fn calico_snapshot() -> CalicoSnapshot {
        CalicoSnapshot {
            installation: Some(CalicoInstallation {
                name: "default".into(),
                variant: Some("Calico".into()),
                bgp: Some("Disabled".into()),
                encapsulation: None,
                conditions: vec![crate::kube_client::calico::CalicoInstallationCondition {
                    condition_type: Some("Available".into()),
                    status: Some("True".into()),
                    reason: Some("Ready".into()),
                    message: Some("Calico is available".into()),
                    last_transition_time: None,
                }],
            }),
            pools: vec![CalicoIpPool {
                name: "default-ipv4-ippool".into(),
                cidr: "10.244.0.0/16".into(),
                block_size: Some(26),
                nat_outgoing: Some(true),
                assignment_mode: Some("Automatic".into()),
                allowed_uses: vec!["Workload".into(), "Tunnel".into()],
                node_selector: Some("all()".into()),
                encapsulation: None,
                disabled: false,
                age_secs: 60,
            }],
            ipam_blocks: vec![CalicoIpamBlock {
                cidr: "10.244.0.0/26".into(),
                node: Some("worker-1".into()),
                state: Some("confirmed".into()),
                allocated: 2,
                total: 16,
                age_secs: 30,
            }],
            policies: vec![
                CalicoPolicy {
                    kind: "GlobalNetworkPolicy".into(),
                    namespace: None,
                    name: "allow-web".into(),
                    tier: "default".into(),
                    order: Some(10.0),
                    selector: Some("app == 'web'".into()),
                    namespace_selector: None,
                    policy_types: vec!["Ingress".into(), "Egress".into()],
                    ingress: vec!["Allow from selector=app == 'client'".into()],
                    egress: vec!["Deny to nets=10.0.0.0/8".into()],
                    age_secs: 120,
                },
                CalicoPolicy {
                    kind: "NetworkPolicy".into(),
                    namespace: Some("prod".into()),
                    name: "web".into(),
                    tier: "security".into(),
                    order: None,
                    selector: Some("app == 'web'".into()),
                    namespace_selector: Some("projectcalico.org/name == 'prod'".into()),
                    policy_types: vec!["Ingress".into()],
                    ingress: Vec::new(),
                    egress: Vec::new(),
                    age_secs: 120,
                },
            ],
            bgp_configs: vec![CalicoBgpConfig {
                name: "default".into(),
                as_number: Some(64512),
                node_to_node_mesh_enabled: Some(false),
                log_level: Some("Info".into()),
                age_secs: 120,
            }],
            bgp_peers: vec![CalicoBgpPeer {
                name: "rack-1".into(),
                node: Some("worker-1".into()),
                peer_ip: Some("192.0.2.10".into()),
                as_number: Some(65001),
                source_address: None,
                node_selector: Some("rack == '1'".into()),
                peer_selector: None,
                age_secs: 120,
            }],
            resources: vec![CalicoResourceSummary {
                kind: "Tier".into(),
                name: "security".into(),
                namespace: None,
                detail: Some("order=500".into()),
                age_secs: 120,
            }],
            v3: crate::kube_client::calico::CalicoV3Status::Available,
            access_warnings: Vec::new(),
            node_status_available: true,
            node_statuses: vec![crate::kube_client::calico::CalicoNodeStatus {
                name: "node-1".into(),
                node: Some("node-1".into()),
                bird_v4: Some(crate::kube_client::calico::CalicoBgpAgent {
                    state: Some("Ready".into()),
                    router_id: Some("10.0.0.1".into()),
                    version: Some("2.0.12".into()),
                }),
                bird_v6: None,
                established_v4: Some(1),
                not_established_v4: Some(0),
                established_v6: Some(0),
                not_established_v6: Some(0),
                peers: vec![crate::kube_client::calico::CalicoBgpPeerStatus {
                    family: "IPv4".into(),
                    peer_ip: "192.0.2.10".into(),
                    state: "Established".into(),
                    since: None,
                    peer_type: Some("Node".into()),
                }],
                routes_v4: 2,
                routes_v6: 0,
                last_updated: Some("2026-01-01T00:00:00Z".into()),
                age_secs: 120,
            }],
        }
    }

    #[test]
    fn calico_state_filters_policies_and_clears_stale_selection() {
        let mut state = test_state();
        let snapshot = calico_snapshot();
        assert!(
            !state
                .palette_entries()
                .iter()
                .any(|entry| entry.action == PaletteAction::Navigate(NavTab::Calico))
        );
        state.apply(Update::Calico(Some(snapshot.clone())));
        assert!(
            state
                .palette_entries()
                .iter()
                .any(|entry| entry.action == PaletteAction::Navigate(NavTab::Calico))
        );

        state.search_query = "egress".into();
        assert_eq!(state.filtered_calico_policies().count(), 1);
        state.search_query = "app == 'web'".into();
        assert_eq!(state.filtered_calico_policies().count(), 2);
        state.search_query.clear();
        state.selected_namespace = Some("prod".into());
        assert_eq!(state.filtered_calico_policies().count(), 2);
        state.selected_namespace = Some("staging".into());
        assert_eq!(state.filtered_calico_policies().count(), 1);

        let global_id = snapshot.policies[0].id();
        state.selected_calico_policy = Some(global_id.clone());
        assert_eq!(
            state
                .selected_calico_policy_summary()
                .map(|p| p.name.as_str()),
            Some("allow-web")
        );
        let mut without_global = snapshot.clone();
        without_global
            .policies
            .retain(|policy| policy.id() != global_id);
        state.apply(Update::Calico(Some(without_global)));
        assert!(state.selected_calico_policy.is_none());

        state.pods = vec![
            pod("calico-node-abc", "calico-system"),
            pod("web-0", "prod"),
        ];
        assert_eq!(state.calico_component_pods().count(), 1);
        assert_eq!(
            state
                .calico_installation()
                .and_then(|installation| installation.bgp.as_deref()),
            Some("Disabled")
        );

        state.search_query = "tunnel".into();
        assert_eq!(state.filtered_calico_pools().count(), 1);
        state.search_query = "worker".into();
        assert_eq!(state.filtered_calico_ipam_blocks().count(), 1);
        assert_eq!(state.filtered_calico_bgp_peers().count(), 1);
        state.search_query = "64512".into();
        assert_eq!(state.filtered_calico_bgp_configs().count(), 1);

        state.active_tab = NavTab::Calico;
        state.apply(Update::Calico(None));
        assert_eq!(state.active_tab, NavTab::Overview);
    }

    #[test]
    fn calico_view_renders_read_only_overview_and_policy_detail() {
        let (mut state, mut commands) = test_state_with_commands();
        state.pods = vec![
            pod("calico-node-abc", "calico-system"),
            pod("web-0", "prod"),
        ];
        let mut rt = rune::Runtime::new(
            state,
            crate::ui::views::root_view,
            (1400.0, 1600.0),
            rune::Env::new(true, 1.0),
        );
        rt.frame(0.0);
        assert!(rt.find("Calico").is_none());

        rt.update(|st, _| st.apply(Update::Calico(Some(calico_snapshot()))));
        rt.frame(0.0);
        rt.frame(0.3);
        let (x, y) = rt.find("Calico").expect("Calico sidebar entry");
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.0);
        rt.frame(0.3);
        assert_eq!(rt.state.active_tab, NavTab::Calico);
        assert!(rt.find("calico-pool-default-ipv4-ippool").is_some());
        assert!(rt.find("calico-block-10.244.0.0/26").is_some());
        assert!(
            rt.find("calico-pod-calico-system/calico-node-abc")
                .is_some()
        );

        let texts: Vec<String> = rt
            .elements()
            .into_iter()
            .filter_map(|element| element.text)
            .collect();
        for expected in [
            "safe edits · dry-run",
            "Disabled",
            "Encapsulation",
            "unset",
            "10.244.0.0/16",
            "IPAM blocks",
            "Policies",
            "BGP configurations",
        ] {
            assert!(
                texts.iter().any(|text| text == expected),
                "missing {expected:?} in {texts:?}"
            );
        }

        let key = "calico-policy-GlobalNetworkPolicy::allow-web";
        let (x, y) = rt.find(key).expect("policy row");
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.0);
        rt.frame(0.3);
        assert_eq!(
            rt.state.selected_calico_policy.as_deref(),
            Some("GlobalNetworkPolicy::allow-web")
        );
        assert!(rt.find("detail-panel").is_some());
        let texts: Vec<String> = rt
            .elements()
            .into_iter()
            .filter_map(|element| element.text)
            .collect();
        for expected in [
            "GlobalNetworkPolicy · allow-web",
            "Allow from selector=app == 'client'",
            "Deny to nets=10.0.0.0/8",
        ] {
            assert!(
                texts.iter().any(|text| text == expected),
                "missing {expected:?} in {texts:?}"
            );
        }

        let (x, y) = rt.find("create-IPPool").expect("create IPPool action");
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.0);
        let editor = rt.state.manifest_editor.as_ref().expect("IPPool editor");
        assert_eq!(editor.kind, EditableKind::IpPool);
        assert_eq!(editor.namespace, "");
        rt.update(|st, _| st.manifest_editor = None);
        rt.frame(0.0);

        let (x, y) = rt
            .find("edit-GlobalNetworkPolicy:allow-web")
            .expect("edit global policy action");
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.0);
        let editor = rt.state.manifest_editor.as_ref().expect("policy editor");
        assert_eq!(editor.kind, EditableKind::GlobalNetworkPolicy);
        assert_eq!(editor.namespace, "");
        assert!(matches!(
            commands.try_recv().unwrap(),
            UiEvent::LoadManifestForEdit { kind: EditableKind::GlobalNetworkPolicy, namespace, name, .. }
                if namespace.is_empty() && name == "allow-web"
        ));
        rt.update(|st, _| st.manifest_editor = None);
        rt.frame(0.0);

        let (x, y) = rt
            .find("delete-GlobalNetworkPolicy:allow-web")
            .expect("delete global policy action");
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.0);
        let dialog = rt.state.delete_preview.as_ref().expect("delete preview");
        assert!(dialog.loading);
        let request = dialog.request;
        assert!(matches!(
            commands.try_recv().unwrap(),
            UiEvent::PreviewDeleteResource { kind: EditableKind::GlobalNetworkPolicy, namespace, name, .. }
                if namespace.is_empty() && name == "allow-web"
        ));
        rt.update(|st, _| {
            st.apply(Update::DeletePreviewResult {
                request,
                result: Ok(ManifestDeletePreview {
                    kind: EditableKind::GlobalNetworkPolicy,
                    namespace: String::new(),
                    name: "allow-web".into(),
                    yaml: "apiVersion: projectcalico.org/v3\nkind: GlobalNetworkPolicy\nmetadata:\n  name: allow-web\n".into(),
                    warnings: vec!["Deleting a global policy removes enforcement.".into()],
                    impact: vec!["Deletes GlobalNetworkPolicy allow-web".into()],
                }),
            });
        });
        rt.frame(0.3);
        let (x, y) = rt.find("confirm-delete-preview").expect("confirm delete");
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.0);
        assert!(rt.state.delete_preview.is_none());
        assert!(matches!(
            commands.try_recv().unwrap(),
            UiEvent::DeleteResource { kind: EditableKind::GlobalNetworkPolicy, namespace, name }
                if namespace.is_empty() && name == "allow-web"
        ));

        assert!(rt.find("calico-resource-Tier:cluster/security").is_some());
        let (x, y) = rt.find("edit-Tier:security").expect("edit Tier action");
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.0);
        let editor = rt.state.manifest_editor.as_ref().expect("Tier editor");
        assert_eq!(editor.kind, EditableKind::Tier);
        assert_eq!(editor.namespace, "");
    }

    #[test]
    fn calico_view_disables_edits_when_projectcalico_v3_is_unavailable() {
        let mut state = test_state();
        let mut snapshot = calico_snapshot();
        snapshot.v3 = crate::kube_client::calico::CalicoV3Status::Unavailable;
        state.apply(Update::Calico(Some(snapshot)));
        state.active_tab = NavTab::Calico;
        let mut rt = rune::Runtime::new(
            state,
            crate::ui::views::root_view,
            (1400.0, 1600.0),
            rune::Env::new(true, 1.0),
        );
        rt.frame(0.0);
        rt.frame(0.3);

        let texts: Vec<String> = rt
            .elements()
            .into_iter()
            .filter_map(|element| element.text)
            .collect();
        assert!(
            texts
                .iter()
                .any(|text| text.contains("404") && text.contains("read-only")),
            "{texts:?}"
        );
        assert!(
            texts
                .iter()
                .any(|text| text == "read-only · v3 unavailable")
        );
        for key in [
            "create-IPPool",
            "create-NetworkPolicy",
            "edit-GlobalNetworkPolicy:allow-web",
            "edit-Tier:security",
        ] {
            assert!(rt.find(key).is_none(), "{key} should be hidden");
        }

        rt.update(|st, _| {
            st.create_manifest(EditableKind::IpPool, "");
            assert!(st.manifest_editor.is_none());
            assert!(st.toasts.iter().any(|toast| toast.title.contains("404")));
            st.edit_manifest(EditableKind::GlobalNetworkPolicy, "", "allow-web");
            assert!(st.manifest_editor.is_none());
            st.confirm_delete_resource(EditableKind::Tier, "", "security");
            assert!(st.confirm_dialog.is_none());
        });
    }

    #[test]
    fn calico_view_disables_edits_for_forbidden_and_error_v3() {
        for (status, needle) in [
            (crate::kube_client::calico::CalicoV3Status::Forbidden, "403"),
            (
                crate::kube_client::calico::CalicoV3Status::Error(
                    "projectcalico.org/v3 probe failed".into(),
                ),
                "probe failed",
            ),
        ] {
            let mut state = test_state();
            let mut snapshot = calico_snapshot();
            snapshot.v3 = status;
            state.apply(Update::Calico(Some(snapshot)));
            state.active_tab = NavTab::Calico;
            let mut rt = rune::Runtime::new(
                state,
                crate::ui::views::root_view,
                (1400.0, 1600.0),
                rune::Env::new(true, 1.0),
            );
            rt.frame(0.0);
            rt.frame(0.3);

            let texts: Vec<String> = rt
                .elements()
                .into_iter()
                .filter_map(|element| element.text)
                .collect();
            assert!(
                texts.iter().any(|text| text.contains(needle)
                    && (text.contains("read-only") || text.contains("disabled"))),
                "{texts:?}"
            );
            assert!(
                texts
                    .iter()
                    .any(|text| text == "read-only · v3 unavailable")
            );
            for key in [
                "create-IPPool",
                "create-NetworkPolicy",
                "edit-GlobalNetworkPolicy:allow-web",
                "edit-Tier:security",
            ] {
                assert!(rt.find(key).is_none(), "{key} should be hidden");
            }

            rt.update(|st, _| {
                st.create_manifest(EditableKind::IpPool, "");
                assert!(st.manifest_editor.is_none());
                assert!(st.toasts.iter().any(|toast| toast.title.contains(needle)));
                st.edit_manifest(EditableKind::GlobalNetworkPolicy, "", "allow-web");
                assert!(st.manifest_editor.is_none());
                assert!(st.toasts.iter().any(|toast| toast.title.contains(needle)));
                st.confirm_delete_resource(EditableKind::Tier, "", "security");
                assert!(st.confirm_dialog.is_none());
                assert!(st.delete_preview.is_none());
            });
        }
    }

    #[test]
    fn calico_pool_delete_preview_merges_ipam_usage_warning() {
        let mut state = test_state();
        state.apply(Update::Calico(Some(calico_snapshot())));
        state.confirm_delete_resource(EditableKind::IpPool, "", "default-ipv4-ippool");
        let dialog = state.delete_preview.as_ref().expect("delete preview");
        assert!(dialog.loading);
        let request = dialog.request;
        state.apply(Update::DeletePreviewResult {
            request,
            result: Ok(ManifestDeletePreview {
                kind: EditableKind::IpPool,
                namespace: String::new(),
                name: "default-ipv4-ippool".into(),
                yaml: "apiVersion: projectcalico.org/v3\nkind: IPPool\nmetadata:\n  name: default-ipv4-ippool\n".into(),
                warnings: vec!["Deleting an IP pool can break IPAM.".into()],
                impact: vec!["Deletes IPPool default-ipv4-ippool".into()],
            }),
        });
        let dialog = state.delete_preview.as_ref().expect("delete preview");
        assert!(!dialog.loading);
        let preview = dialog.preview.as_ref().expect("preview");
        assert!(
            preview
                .warnings
                .iter()
                .any(|warning| warning.contains("1 IPAM block(s)")
                    && warning.contains("2 allocated")),
            "{:?}",
            preview.warnings
        );
    }

    #[test]
    fn calico_risky_edit_requires_acknowledgment_before_apply() {
        let (mut state, mut commands) = test_state_with_commands();
        state.apply(Update::Calico(Some(calico_snapshot())));
        state.edit_manifest(EditableKind::IpPool, "", "default-ipv4-ippool");
        let request = state.manifest_request;
        let _ = commands.try_recv();
        let yaml = "apiVersion: projectcalico.org/v3\nkind: IPPool\nmetadata:\n  name: default-ipv4-ippool\n  resourceVersion: \"7\"\nspec:\n  cidr: 10.244.0.0/16\n  blockSize: 26\n";
        state.apply(Update::ManifestForEdit {
            request,
            result: Ok(Snapshot {
                yaml: yaml.into(),
                version: "7".into(),
            }),
        });
        let mut rt = rune::Runtime::new(
            state,
            crate::ui::views::root_view,
            (1400.0, 1200.0),
            rune::Env::new(true, 1.0),
        );
        rt.frame(0.0);
        rt.frame(0.3);
        let (x, y) = rt.find("dry-run").expect("dry-run button");
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.0);
        assert!(matches!(
            commands.try_recv().unwrap(),
            UiEvent::PreviewManifestEdit { request: r, .. } if r == request
        ));
        rt.update(|st, _| {
            let mut preview = ManifestEditPreview::for_test(
                EditableKind::IpPool,
                "",
                "default-ipv4-ippool",
                "--- live\n+++ dry-run\n@@\n-  blockSize: 26\n+  blockSize: 27\n",
            );
            preview
                .warnings
                .push("Default IP pool: changing it can affect routing.".into());
            preview
                .impact
                .push("Updates IPPool default-ipv4-ippool".into());
            st.apply(Update::ManifestEditResult {
                request,
                result: Ok(preview),
            });
        });
        rt.frame(0.3);
        assert!(rt.find("risk-warnings").is_some());
        assert!(rt.find("impact-summary").is_some());
        assert!(rt.find("confirm-apply").is_none());
        let (x, y) = rt.find("ack-risk").expect("ack button");
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.3);
        assert!(rt.find("confirm-apply").is_some());
        assert!(rt.find("ack-risk").is_none());
        let (x, y) = rt.find("confirm-apply").expect("confirm apply button");
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.0);
        assert!(
            rt.state
                .manifest_editor
                .as_ref()
                .is_some_and(|editor| editor.busy)
        );
        assert!(rt.find("confirm-apply").is_none());
        assert!(matches!(
            commands.try_recv().unwrap(),
            UiEvent::ApplyManifestEdit { request: r, preview }
                if r == request
                    && preview.warnings.len() == 1
                    && preview.warnings[0].contains("Default IP pool")
        ));
    }

    #[test]
    fn calico_editor_validates_fields_and_cross_pool_overlap() {
        let mut state = test_state();
        state.apply(Update::Calico(Some(calico_snapshot())));
        state.edit_manifest(EditableKind::IpPool, "", "other");
        let request = state.manifest_request;
        let bad_block = "apiVersion: projectcalico.org/v3\nkind: IPPool\nmetadata:\n  name: other\nspec:\n  cidr: 10.99.0.0/16\n  blockSize: 40\n";
        state.apply(Update::ManifestForEdit {
            request,
            result: Ok(Snapshot {
                yaml: bad_block.into(),
                version: "1".into(),
            }),
        });
        assert!(!state.validate_manifest_editor_input());
        assert!(
            state
                .manifest_editor
                .as_ref()
                .unwrap()
                .error
                .as_deref()
                .unwrap()
                .contains("blockSize")
        );
        let overlap = "apiVersion: projectcalico.org/v3\nkind: IPPool\nmetadata:\n  name: other\nspec:\n  cidr: 10.244.0.0/16\n  blockSize: 26\n";
        state.apply(Update::ManifestForEdit {
            request,
            result: Ok(Snapshot {
                yaml: overlap.into(),
                version: "1".into(),
            }),
        });
        assert!(!state.validate_manifest_editor_input());
        assert!(
            state
                .manifest_editor
                .as_ref()
                .unwrap()
                .error
                .as_deref()
                .unwrap()
                .contains("overlaps existing pool default-ipv4-ippool")
        );
    }

    #[test]
    fn calico_access_warnings_render_partial_view_and_diagnostics() {
        let warning = "Could not list IPAMBlock: 403 Forbidden";
        let mut state = test_state();
        let mut snapshot = calico_snapshot();
        snapshot.access_warnings = vec![warning.into()];
        state.apply(Update::Calico(Some(snapshot)));
        state.active_tab = NavTab::Calico;
        let mut rt = rune::Runtime::new(
            state,
            crate::ui::views::root_view,
            (1400.0, 1700.0),
            rune::Env::new(true, 1.0),
        );
        rt.frame(0.0);
        rt.frame(0.3);

        assert!(rt.find("calico-access-warnings").is_some());
        let texts: Vec<String> = rt
            .elements()
            .into_iter()
            .filter_map(|element| element.text)
            .collect();
        for expected in ["Partial Calico view", warning] {
            assert!(
                texts.iter().any(|text| text == expected),
                "missing {expected:?} in {texts:?}"
            );
        }
        let diagnostics = rt.state.calico_diagnostics();
        assert!(diagnostics.iter().any(|diagnostic| {
            diagnostic.severity == CalicoDiagnosticSeverity::Warning
                && diagnostic.category == "Access"
                && diagnostic.message == warning
        }));
    }

    #[test]
    fn calico_delete_preview_error_is_shown_and_can_be_closed() {
        let mut state = test_state();
        state.apply(Update::Calico(Some(calico_snapshot())));
        state.active_tab = NavTab::Calico;
        state.confirm_delete_resource(EditableKind::IpPool, "", "default-ipv4-ippool");
        let request = state
            .delete_preview
            .as_ref()
            .expect("delete preview")
            .request;
        let mut rt = rune::Runtime::new(
            state,
            crate::ui::views::root_view,
            (1400.0, 1400.0),
            rune::Env::new(true, 1.0),
        );
        rt.frame(0.0);
        rt.frame(0.3);
        assert!(rt.find("confirm-delete-preview").is_none());
        assert!(rt.find("cancel-delete-preview").is_some());

        rt.update(|st, _| {
            st.apply(Update::DeletePreviewResult {
                request,
                result: Err(
                    "projectcalico.org/v3 IPPool delete dry-run failed: 403 Forbidden".into(),
                ),
            });
        });
        rt.frame(0.3);
        let texts: Vec<String> = rt
            .elements()
            .into_iter()
            .filter_map(|element| element.text)
            .collect();
        assert!(texts.iter().any(|text| {
            text.contains("projectcalico.org/v3 IPPool delete dry-run failed")
                && text.contains("403")
        }));
        assert!(rt.find("confirm-delete-preview").is_none());
        let (x, y) = rt
            .find("cancel-delete-preview")
            .expect("close delete preview");
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.3);
        assert!(rt.state.delete_preview.is_none());
    }

    #[test]
    fn calico_diagnostics_flag_pod_ipam_bgp_and_event_issues() {
        let mut state = test_state();
        let mut snapshot = calico_snapshot();
        snapshot.ipam_blocks[0].allocated = 16;
        snapshot.ipam_blocks[0].total = 16;
        snapshot.node_statuses[0]
            .peers
            .push(crate::kube_client::calico::CalicoBgpPeerStatus {
                family: "IPv4".into(),
                peer_ip: "192.0.2.11".into(),
                state: "Active".into(),
                since: Some("2026-01-01T00:00:00Z".into()),
                peer_type: Some("Node".into()),
            });
        state.apply(Update::Calico(Some(snapshot)));
        let mut bad_pod = pod("calico-node-bad", "calico-system");
        bad_pod.status = PodPhase::CrashLoopBackOff;
        bad_pod.ready = "0/2".into();
        bad_pod.restarts = 4;
        bad_pod.containers = vec![ContainerSummary {
            name: "calico-node".into(),
            image: "calico/node:v3".into(),
            ready: false,
            restarts: 4,
            state: ContainerState::Waiting {
                reason: Some("CrashLoopBackOff".into()),
            },
            cpu_request: None,
            memory_request: None,
            cpu_limit: None,
            memory_limit: None,
        }];
        state.pods = vec![bad_pod, pod("web-0", "prod")];
        state.events = vec![
            EventSummary {
                name: "ev-calico".into(),
                namespace: "calico-system".into(),
                event_type: EventType::Warning,
                reason: "BackOff".into(),
                object: "Pod/calico-node-bad".into(),
                object_uid: None,
                message: "Back-off restarting failed container".into(),
                source: "calico-node".into(),
                count: 3,
                age_secs: 5,
            },
            EventSummary {
                name: "ev-other".into(),
                namespace: "prod".into(),
                event_type: EventType::Normal,
                reason: "Scheduled".into(),
                object: "Pod/web-0".into(),
                object_uid: None,
                message: "Assigned".into(),
                source: "scheduler".into(),
                count: 1,
                age_secs: 10,
            },
        ];
        assert_eq!(state.calico_events().count(), 1);
        let diagnostics = state.calico_diagnostics();
        let messages: Vec<&str> = diagnostics
            .iter()
            .map(|diagnostic| diagnostic.message.as_str())
            .collect();
        for expected in [
            "Pod calico-system/calico-node-bad is CrashLoopBackOff (ready 0/2)",
            "Pod calico-system/calico-node-bad has 4 restart(s)",
            "Container calico-system/calico-node-bad/calico-node is waiting: CrashLoopBackOff",
            "IP pool default-ipv4-ippool is fully allocated (16/16)",
            "1 IPAM block(s) are fully allocated",
            "BGP peer 192.0.2.11 (IPv4) on node node-1 is Active",
            "Calico warning event BackOff on Pod/calico-node-bad: Back-off restarting failed container",
        ] {
            assert!(
                messages.contains(&expected),
                "missing {expected:?} in {messages:?}"
            );
        }
        assert!(diagnostics.iter().any(|diagnostic| {
            diagnostic.severity == CalicoDiagnosticSeverity::Critical
                && diagnostic.message.contains("CrashLoopBackOff")
        }));
        assert!(diagnostics.iter().any(|diagnostic| {
            diagnostic.severity == CalicoDiagnosticSeverity::Warning && diagnostic.category == "BGP"
        }));

        let mut degraded = calico_snapshot();
        degraded.installation.as_mut().unwrap().conditions = vec![
            crate::kube_client::calico::CalicoInstallationCondition {
                condition_type: Some("Degraded".into()),
                status: Some("True".into()),
                reason: Some("ComponentsNotReady".into()),
                message: Some("calico-node is not ready".into()),
                last_transition_time: None,
            },
            crate::kube_client::calico::CalicoInstallationCondition {
                condition_type: Some("Available".into()),
                status: Some("False".into()),
                reason: None,
                message: None,
                last_transition_time: None,
            },
        ];
        state.apply(Update::Calico(Some(degraded)));
        state.pods.clear();
        state.events.clear();
        let diagnostics = state.calico_diagnostics();
        assert!(diagnostics.iter().any(|diagnostic| {
            diagnostic.severity == CalicoDiagnosticSeverity::Critical
                && diagnostic.category == "Condition"
                && diagnostic
                    .message
                    .contains("Degraded=True (ComponentsNotReady): calico-node is not ready")
        }));
        assert!(diagnostics.iter().any(|diagnostic| {
            diagnostic.severity == CalicoDiagnosticSeverity::Warning
                && diagnostic.message.contains("Available=False")
        }));

        let mut without_status = calico_snapshot();
        without_status.node_status_available = false;
        without_status.node_statuses.clear();
        state.apply(Update::Calico(Some(without_status)));
        state.pods.clear();
        state.events.clear();
        let diagnostics = state.calico_diagnostics();
        assert!(diagnostics.iter().any(|diagnostic| {
            diagnostic.severity == CalicoDiagnosticSeverity::Info
                && diagnostic
                    .message
                    .contains("CalicoNodeStatus CRD is not available")
        }));
    }

    #[test]
    fn calico_view_shows_diagnostics_bgp_status_utilization_and_events() {
        let mut state = test_state();
        state.pods = vec![pod("calico-node-abc", "calico-system")];
        state.events = vec![EventSummary {
            name: "ev-calico".into(),
            namespace: "calico-system".into(),
            event_type: EventType::Warning,
            reason: "BackOff".into(),
            object: "Pod/calico-node-abc".into(),
            object_uid: None,
            message: "Back-off restarting failed container".into(),
            source: "calico-node".into(),
            count: 2,
            age_secs: 5,
        }];
        state.apply(Update::Calico(Some(calico_snapshot())));
        state.active_tab = NavTab::Calico;
        let mut rt = rune::Runtime::new(
            state,
            crate::ui::views::root_view,
            (1400.0, 1800.0),
            rune::Env::new(true, 1.0),
        );
        rt.frame(0.0);
        rt.frame(0.3);

        for key in [
            "calico-diagnostics",
            "calico-node-status-node-1",
            "calico-bgp-status-peer-node-1-IPv4-192.0.2.10",
            "calico-pool-util-default-ipv4-ippool",
            "calico-event-calico-system/ev-calico",
        ] {
            assert!(rt.find(key).is_some(), "missing {key}");
        }
        let texts: Vec<String> = rt
            .elements()
            .into_iter()
            .filter_map(|element| element.text)
            .collect();
        for expected in [
            "Diagnostics",
            "BGP session status",
            "Reported BGP peers",
            "IPAM pool utilization",
            "Calico events",
            "Available=True",
            "Back-off restarting failed container",
        ] {
            assert!(
                texts.iter().any(|text| text == expected),
                "missing {expected:?} in {texts:?}"
            );
        }
    }

    fn cmap(name: &str, ns: &str, keys: &[&str]) -> ConfigMapSummary {
        ConfigMapSummary {
            name: name.into(),
            namespace: ns.into(),
            keys: keys.iter().map(|k| k.to_string()).collect(),
            data_count: keys.len(),
            binary_count: 0,
            immutable: false,
            age_secs: 30,
        }
    }
    fn secret(name: &str, ns: &str, kind: &str) -> SecretSummary {
        SecretSummary {
            name: name.into(),
            namespace: ns.into(),
            secret_type: kind.into(),
            keys: vec!["token".into()],
            size: 10,
            immutable: false,
            age_secs: 30,
        }
    }
    fn node(name: &str) -> NodeSummary {
        NodeSummary {
            name: name.into(),
            status: crate::kube_client::nodes::NodeStatus::Ready,
            roles: vec!["worker".into()],
            version: "v1.35.0".into(),
            os: "Linux".into(),
            arch: "amd64".into(),
            cpu_capacity: "4".into(),
            memory_capacity: "16777216Ki".into(),
            pod_capacity: "110".into(),
            conditions: Vec::new(),
            age_secs: 80,
            internal_ip: Some("10.0.0.2".into()),
            external_ip: None,
        }
    }
    fn svc(name: &str, ns: &str) -> ServiceSummary {
        ServiceSummary {
            name: name.into(),
            namespace: ns.into(),
            service_type: "ClusterIP".into(),
            cluster_ip: Some("10.96.0.10".into()),
            external_ip: None,
            ports: Vec::new(),
            selector: Default::default(),
            age_secs: 80,
        }
    }
    fn ns_summary(name: &str) -> NamespaceSummary {
        NamespaceSummary {
            name: name.into(),
            status: "Active".into(),
            age_secs: 80,
        }
    }

    #[test]
    fn new_resource_filters_respect_namespace_query_and_keys() {
        let mut state = test_state();
        state.config_maps = vec![
            cmap("web-config", "prod", &["APP_ENV"]),
            cmap("other", "dev", &["x"]),
        ];
        state.secrets = vec![
            secret("tls-cert", "prod", "kubernetes.io/tls"),
            secret("generic", "prod", "Opaque"),
        ];
        state.stateful_sets = vec![
            StatefulSetSummary {
                name: "db".into(),
                namespace: "prod".into(),
                replicas: 3,
                ready_replicas: 3,
                updated_replicas: 3,
                available_replicas: 3,
                image: "postgres:17".into(),
                service_name: Some("db".into()),
                age_secs: 10,
            },
            StatefulSetSummary {
                name: "cache".into(),
                namespace: "dev".into(),
                replicas: 1,
                ready_replicas: 1,
                updated_replicas: 1,
                available_replicas: 1,
                image: "redis:7".into(),
                service_name: None,
                age_secs: 10,
            },
        ];
        state.daemon_sets = vec![
            DaemonSetSummary {
                name: "node-agent".into(),
                namespace: "prod".into(),
                desired: 4,
                ready: 4,
                available: 4,
                updated: 4,
                misscheduled: 0,
                image: "agent:1".into(),
                age_secs: 10,
            },
            DaemonSetSummary {
                name: "proxy".into(),
                namespace: "dev".into(),
                desired: 1,
                ready: 1,
                available: 1,
                updated: 1,
                misscheduled: 0,
                image: "proxy:1".into(),
                age_secs: 10,
            },
        ];
        state.jobs = vec![
            JobSummary {
                name: "migrate".into(),
                namespace: "prod".into(),
                active: 0,
                succeeded: 1,
                failed: 0,
                completions: 1,
                parallelism: 1,
                image: "app:1".into(),
                condition: Some("Complete".into()),
                age_secs: 10,
            },
            JobSummary {
                name: "failed-job".into(),
                namespace: "prod".into(),
                active: 0,
                succeeded: 0,
                failed: 1,
                completions: 3,
                parallelism: 1,
                image: "app:1".into(),
                condition: Some("Failed".into()),
                age_secs: 10,
            },
        ];
        state.cron_jobs = vec![
            CronJobSummary {
                name: "backup".into(),
                namespace: "prod".into(),
                schedule: "0 2 * * *".into(),
                suspend: false,
                active: 0,
                last_schedule: Some("2026-01-01T02:00:00Z".into()),
                image: "backup:1".into(),
                age_secs: 10,
            },
            CronJobSummary {
                name: "report".into(),
                namespace: "dev".into(),
                schedule: "30 * * * *".into(),
                suspend: false,
                active: 1,
                last_schedule: None,
                image: "report:1".into(),
                age_secs: 10,
            },
        ];

        state.selected_namespace = Some("prod".into());
        assert_eq!(state.filtered_config_maps().count(), 1);
        assert_eq!(state.filtered_secrets().count(), 2);
        assert_eq!(state.filtered_stateful_sets().count(), 1);
        assert_eq!(state.filtered_daemon_sets().count(), 1);
        assert_eq!(state.filtered_jobs().count(), 2);
        assert_eq!(state.filtered_cron_jobs().count(), 1);

        state.selected_namespace = None;
        state.search_query = "APP_ENV".into();
        assert_eq!(
            state
                .filtered_config_maps()
                .map(|c| c.name.as_str())
                .collect::<Vec<_>>(),
            ["web-config"]
        );
        state.search_query = "TLS".into();
        assert_eq!(
            state
                .filtered_secrets()
                .map(|s| s.name.as_str())
                .collect::<Vec<_>>(),
            ["tls-cert"]
        );
        state.search_query = "redis".into();
        assert_eq!(
            state
                .filtered_stateful_sets()
                .map(|s| s.name.as_str())
                .collect::<Vec<_>>(),
            ["cache"]
        );
        state.search_query = "agent".into();
        assert_eq!(
            state
                .filtered_daemon_sets()
                .map(|d| d.name.as_str())
                .collect::<Vec<_>>(),
            ["node-agent"]
        );
        state.search_query = "failed".into();
        assert_eq!(
            state
                .filtered_jobs()
                .map(|j| j.name.as_str())
                .collect::<Vec<_>>(),
            ["failed-job"]
        );
        state.search_query = "30 *".into();
        assert_eq!(
            state
                .filtered_cron_jobs()
                .map(|j| j.name.as_str())
                .collect::<Vec<_>>(),
            ["report"]
        );

        state.search_query = String::new();
        state.namespaces = vec![ns_summary("prod"), ns_summary("dev")];
        state.search_query = "pro".into();
        assert_eq!(
            state
                .filtered_namespaces()
                .map(|n| n.name.as_str())
                .collect::<Vec<_>>(),
            ["prod"]
        );
    }

    #[test]
    fn node_service_and_namespace_inspectors_ignore_stale_responses() {
        let (mut state, mut commands) = test_state_with_commands();
        state.apply(Update::Nodes(vec![node("worker-1")]));
        state.apply(Update::Services(vec![svc("api", "prod")]));
        state.apply(Update::Namespaces(vec![ns_summary("prod")]));

        let ns_detail = NamespaceDetail {
            summary: ns_summary("prod"),
            uid: Some("ns-uid".into()),
            labels: Default::default(),
            annotations: Default::default(),
            conditions: Vec::new(),
            yaml: "kind: Namespace".into(),
        };
        state.open_namespace_detail("prod");
        let UiEvent::LoadNamespaceDetail { request, name } = commands.try_recv().unwrap() else {
            panic!()
        };
        assert_eq!(name, "prod");
        state.reload_namespace_detail();
        let UiEvent::LoadNamespaceDetail { request: newer, .. } = commands.try_recv().unwrap()
        else {
            panic!()
        };
        state.apply(Update::NamespaceDetail {
            request,
            detail: Ok(Box::new(ns_detail.clone())),
        });
        assert!(state.namespace_inspector.as_ref().unwrap().detail.is_none());
        state.apply(Update::NamespaceDetail {
            request: newer,
            detail: Ok(Box::new(ns_detail)),
        });
        assert!(state.namespace_inspector.as_ref().unwrap().detail.is_some());
        state.apply(Update::Namespaces(vec![]));
        assert!(state.namespace_inspector.is_none());

        let svc_detail = ServiceDetail {
            summary: svc("api", "prod"),
            uid: Some("svc-uid".into()),
            labels: Default::default(),
            annotations: Default::default(),
            yaml: "kind: Service".into(),
        };
        state.open_service_detail("prod", "api");
        let UiEvent::LoadServiceDetail {
            request,
            namespace,
            name,
        } = commands.try_recv().unwrap()
        else {
            panic!()
        };
        assert_eq!((namespace.as_str(), name.as_str()), ("prod", "api"));
        state.apply(Update::ServiceDetail {
            request: request + 1,
            detail: Ok(Box::new(svc_detail.clone())),
        });
        assert!(state.service_inspector.as_ref().unwrap().detail.is_none());
        state.apply(Update::ServiceDetail {
            request,
            detail: Ok(Box::new(svc_detail)),
        });
        assert!(state.service_inspector.as_ref().unwrap().detail.is_some());
        // Changing namespace closes the service inspector with the old filter.
        state.select_namespace(Some("dev".into()));
        assert!(state.service_inspector.is_none());

        let node_detail = NodeDetail {
            summary: node("worker-1"),
            uid: Some("node-uid".into()),
            allocatable: vec![("memory".into(), "15360Mi".into())],
            taints: Vec::new(),
            labels: Default::default(),
            annotations: Default::default(),
            yaml: "kind: Node".into(),
        };
        state.open_node_detail("worker-1");
        let UiEvent::LoadNodeDetail { request, name } = commands.try_recv().unwrap() else {
            panic!()
        };
        assert_eq!(name, "worker-1");
        state.apply(Update::NodeDetail {
            request,
            detail: Ok(Box::new(node_detail)),
        });
        assert!(state.node_inspector.as_ref().unwrap().detail.is_some());
        state.apply(Update::Nodes(vec![]));
        assert!(state.node_inspector.is_none());
    }

    #[test]
    fn ctrl_k_palette_filters_navigates_and_runs_actions() {
        let mut state = test_state();
        state.active_tab = NavTab::Overview;
        let mut rt = rune::Runtime::new(
            state,
            crate::ui::views::root_view,
            (1400.0, 900.0),
            rune::Env::new(true, 1.0),
        );
        rt.on_key = Some(global_key);
        rt.frame(0.0);
        let ctrl = rune::Mods {
            ctrl: true,
            ..Default::default()
        };
        rt.key(rune::KeyEvent {
            key: rune::Key::Command('k'),
            mods: ctrl,
        });
        rt.frame(0.0);
        assert!(rt.state.palette_open);
        assert!(rt.find("palette-query").is_some());
        for ch in "nodes".chars() {
            rt.key(rune::KeyEvent {
                key: rune::Key::Text(ch.to_string()),
                mods: Default::default(),
            });
        }
        rt.frame(0.0);
        assert_eq!(rt.state.palette_query.text, "nodes");
        let entries = rt.state.palette_entries();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].action, PaletteAction::Navigate(NavTab::Nodes));
        rt.key(rune::KeyEvent {
            key: rune::Key::Enter,
            mods: Default::default(),
        });
        rt.frame(0.0);
        assert!(!rt.state.palette_open);
        assert_eq!(rt.state.active_tab, NavTab::Nodes);

        // Reopen, filter an action and run it from the keyboard.
        let initial_dark = rt.state.dark;
        rt.key(rune::KeyEvent {
            key: rune::Key::Command('k'),
            mods: ctrl,
        });
        rt.frame(0.0);
        for ch in "toggle".chars() {
            rt.key(rune::KeyEvent {
                key: rune::Key::Text(ch.to_string()),
                mods: Default::default(),
            });
        }
        rt.key(rune::KeyEvent {
            key: rune::Key::Enter,
            mods: Default::default(),
        });
        rt.frame(0.0);
        assert_eq!(rt.state.dark, !initial_dark);
        assert!(!rt.state.palette_open);

        // Escape cancels without changing the active tab.
        rt.key(rune::KeyEvent {
            key: rune::Key::Command('k'),
            mods: ctrl,
        });
        rt.frame(0.0);
        rt.key(rune::KeyEvent {
            key: rune::Key::Escape,
            mods: Default::default(),
        });
        rt.frame(0.0);
        assert!(!rt.state.palette_open);
        assert_eq!(rt.state.active_tab, NavTab::Nodes);
    }

    #[test]
    fn resource_tabs_and_inspector_rows_are_rendered() {
        let (mut state, mut commands) = test_state_with_commands();
        state.active_tab = NavTab::StatefulSets;
        state.stateful_sets = vec![StatefulSetSummary {
            name: "db".into(),
            namespace: "prod".into(),
            replicas: 1,
            ready_replicas: 1,
            updated_replicas: 1,
            available_replicas: 1,
            image: "postgres:17".into(),
            service_name: Some("db".into()),
            age_secs: 10,
        }];
        let mut rt = rune::Runtime::new(
            state,
            crate::ui::views::root_view,
            (1400.0, 900.0),
            rune::Env::new(true, 1.0),
        );
        rt.frame(0.0);
        assert!(rt.find("configmap:prod:missing").is_none());
        rt.update(|st, _| {
            st.active_tab = NavTab::Nodes;
            st.apply(Update::Nodes(vec![node("worker-1")]));
        });
        rt.frame(0.0);
        let (x, y) = rt.find("node:worker-1").expect("node name is a link");
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.0);
        assert!(
            matches!(commands.try_recv().unwrap(), UiEvent::LoadNodeDetail { name, .. } if name == "worker-1")
        );
        assert!(rt.find("node-inspector").is_some());

        rt.set_viewport((730.0, 700.0), 1.0);
        rt.frame(0.0);
        rt.frame(0.3);
        assert!(rt.find("node-inspector").is_some());
        assert!(rt.find("node:worker-1").is_none());

        rt.update(|st, _| {
            st.node_inspector = None;
            st.active_tab = NavTab::Namespaces;
            st.apply(Update::Namespaces(vec![ns_summary("prod")]));
            st.apply(Update::Pods(Vec::new()));
        });
        rt.set_viewport((1400.0, 900.0), 1.0);
        rt.frame(0.0);
        let (x, y) = rt.find("namespace:prod").expect("namespace is a link");
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.0);
        assert!(
            matches!(commands.try_recv().unwrap(), UiEvent::LoadNamespaceDetail { name, .. } if name == "prod")
        );
        assert!(rt.find("namespace-inspector").is_some());
    }

    #[test]
    fn deploy_editor_previews_and_applies_multiple_resources_after_confirmation() {
        use crate::kube_client::deployments::{ManifestPreview, ManifestResourcePreview};

        let (mut state, mut commands) = test_state_with_commands();
        let mut dialog = DeployDialogState::new("prod");
        dialog.yaml_text = TextEdit::new(
            "apiVersion: apps/v1\nkind: Deployment\nmetadata:\n  name: web\n---\napiVersion: v1\nkind: Service\nmetadata:\n  name: web-svc\n",
        );
        dialog.preview = Some(ManifestPreview::for_test(vec![
            ManifestResourcePreview::for_test(
                "Deployment",
                "prod",
                "web",
                "-  replicas: 1\n+  replicas: 2\n",
                false,
            ),
            ManifestResourcePreview::for_test(
                "Service",
                "prod",
                "web-svc",
                "+kind: Service\n",
                true,
            ),
        ]));
        state.deploy_dialog = Some(dialog);
        let mut rt = rune::Runtime::new(
            state,
            crate::ui::views::root_view,
            (900.0, 700.0),
            rune::Env::new(true, 1.0),
        );
        rt.frame(0.0);
        rt.frame(0.3);
        let texts: Vec<String> = rt
            .elements()
            .into_iter()
            .filter_map(|element| element.text)
            .collect();
        for expected in [
            "Dry-run · 2 resources in prod",
            "Update · Deployment prod/web",
            "Create · Service prod/web-svc",
            "-  replicas: 1",
            "+  replicas: 2",
            "+kind: Service",
            "Confirm apply (2 resources)",
        ] {
            assert!(
                texts.iter().any(|text| text == expected),
                "missing {expected:?} in {texts:?}"
            );
        }

        let (x, y) = rt.find("confirm-apply").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.0);
        let UiEvent::ApplyManifest(preview) = commands.try_recv().unwrap() else {
            panic!("expected ApplyManifest");
        };
        assert_eq!(preview.resources.len(), 2);
        assert_eq!(preview.resources[0].kind, "Deployment");
        assert_eq!(preview.resources[0].name, "web");
        assert!(!preview.resources[0].creating);
        assert_eq!(preview.resources[1].kind, "Service");
        assert_eq!(preview.resources[1].name, "web-svc");
        assert!(preview.resources[1].creating);
        assert!(commands.try_recv().is_err());
        let dialog = rt.state.deploy_dialog.as_ref().unwrap();
        assert!(dialog.busy);
        assert!(dialog.preview.is_none());
        rt.frame(0.3);
        assert!(rt.find("confirm-apply").is_none());
    }

    #[test]
    fn deploy_dialog_loads_manifest_file_and_keeps_draft_on_error() {
        let mut dialog = DeployDialogState::new("prod");
        dialog.yaml_text = TextEdit::new("kind: Deployment\n");
        assert!(!dialog.load_manifest_file());
        assert!(dialog.error.is_some());
        assert_eq!(dialog.yaml_text.text, "kind: Deployment\n");

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("deploy.yaml");
        let content = "\u{feff}apiVersion: apps/v1\nkind: Deployment\nmetadata:\n  name: web\n";
        std::fs::write(&path, content).unwrap();
        dialog.manifest_path = TextEdit::new(path.to_string_lossy());
        assert!(dialog.load_manifest_file());
        assert_eq!(
            dialog.yaml_text.text,
            content.trim_start_matches('\u{feff}')
        );
        assert!(dialog.file_note.as_deref().unwrap().contains("deploy.yaml"));
        assert!(dialog.error.is_none() && dialog.preview.is_none());

        let draft = dialog.yaml_text.text.clone();
        dialog.manifest_path = TextEdit::new(dir.path().join("missing.yaml").to_string_lossy());
        assert!(!dialog.load_manifest_file());
        assert_eq!(dialog.yaml_text.text, draft);
        assert!(dialog.error.is_some());

        let big = dir.path().join("big.yaml");
        std::fs::write(&big, vec![b'a'; (DEPLOY_FILE_LIMIT + 1) as usize]).unwrap();
        dialog.manifest_path = TextEdit::new(big.to_string_lossy());
        assert!(!dialog.load_manifest_file());
        assert_eq!(dialog.yaml_text.text, draft);
        assert!(
            dialog
                .error
                .as_deref()
                .unwrap()
                .contains("larger than 2 MiB")
        );
    }

    #[test]
    fn deploy_editor_loads_a_file_before_dry_run() {
        let (mut state, mut commands) = test_state_with_commands();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("deployment.yaml");
        let content = "apiVersion: apps/v1\nkind: Deployment\nmetadata:\n  name: web\n";
        std::fs::write(&path, content).unwrap();
        let mut dialog = DeployDialogState::new("prod");
        dialog.manifest_path = TextEdit::new(path.to_string_lossy());
        state.deploy_dialog = Some(dialog);
        let mut rt = rune::Runtime::new(
            state,
            crate::ui::views::root_view,
            (900.0, 700.0),
            rune::Env::new(true, 1.0),
        );
        rt.frame(0.0);
        rt.frame(0.3);
        assert!(rt.find("deploy-file-path").is_some());
        let (x, y) = rt.find("load-deploy-file").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.0);
        rt.frame(0.3);
        assert_eq!(
            rt.state.deploy_dialog.as_ref().unwrap().yaml_text.text,
            content
        );
        let (x, y) = rt.find("dry-run").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.0);
        assert!(matches!(
            commands.try_recv().unwrap(),
            UiEvent::PreviewManifest { namespace, yaml } if namespace == "prod" && yaml == content
        ));
    }
    #[test]
    fn deploy_editor_file_picker_loads_chosen_manifest() {
        let (mut state, _commands) = test_state_with_commands();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("picked.yaml");
        let content = "apiVersion: apps/v1\nkind: Deployment\nmetadata:\n  name: picked\n";
        std::fs::write(&path, content).unwrap();
        state.deploy_dialog = Some(DeployDialogState::new("prod"));
        let mut rt = rune::Runtime::new(
            state,
            crate::ui::views::root_view,
            (900.0, 700.0),
            rune::Env::new(true, 1.0),
        );
        rt.frame(0.0);
        rt.frame(0.3);
        let (x, y) = rt.find("browse-deploy-file").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.0);
        let (kind, options) = rt.file_dialog().expect("picker opens");
        assert_eq!(kind, rune::FileDialogKind::Open);
        assert_eq!(options.title, "Select Deployment manifest");
        assert_eq!(
            options.filters,
            vec![(
                "Kubernetes manifests".to_owned(),
                vec!["yaml".to_owned(), "yml".to_owned(), "json".to_owned()]
            )]
        );
        rt.resolve_file_dialog(None).unwrap();
        rt.frame(0.0);
        assert!(
            rt.state
                .deploy_dialog
                .as_ref()
                .unwrap()
                .yaml_text
                .text
                .is_empty()
        );

        rt.frame(0.3);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.0);
        assert!(rt.file_dialog().is_some());
        rt.resolve_file_dialog(Some(path.clone())).unwrap();
        rt.frame(0.0);
        let dialog = rt.state.deploy_dialog.as_ref().unwrap();
        assert_eq!(dialog.manifest_path.text, path.to_string_lossy());
        assert_eq!(dialog.yaml_text.text, content);
        assert!(dialog.file_note.as_deref().unwrap().contains("picked.yaml"));
        assert!(dialog.error.is_none());
    }

    fn cilium_snapshot() -> CiliumSnapshot {
        CiliumSnapshot {
            config: Some(crate::kube_client::cilium::CiliumConfig {
                cluster_name: Some("kind-kind".into()),
                cluster_id: Some("1".into()),
                cni_chaining_mode: Some("generic-veth".into()),
                routing_mode: Some("native".into()),
                ipam: Some("cluster-pool".into()),
                kube_proxy_replacement: Some("false".into()),
                tunnel_protocol: Some("vxlan".into()),
                hubble_enabled: Some("true".into()),
                ipv4_masquerade: Some("false".into()),
            }),
            nodes: vec![crate::kube_client::cilium::CiliumNodeSummary {
                name: "kind-control-plane".into(),
                addresses: vec![
                    "InternalIP=172.18.0.2".into(),
                    "CiliumInternalIP=10.245.0.35".into(),
                ],
                pod_cidrs: vec!["10.245.0.0/24".into()],
                ipam_pools: 0,
                ipam_used: 1,
                depleted_pod_cidrs: Vec::new(),
                operator_error: None,
                age_secs: 120,
            }],
            endpoints: vec![crate::kube_client::cilium::CiliumEndpointSummary {
                name: "coredns-abc".into(),
                namespace: "kube-system".into(),
                id: Some(41),
                identity_id: Some(51985),
                identity_labels: 4,
                state: Some("ready".into()),
                ipv4: Some("10.244.0.17".into()),
                node: Some("kind-control-plane".into()),
                age_secs: 60,
            }],
            identity_count: 1,
            policies: vec![crate::kube_client::cilium::cilium_policy_to_summary(
                "CiliumNetworkPolicy",
                serde_json::from_value(serde_json::json!({
                    "apiVersion":"cilium.io/v2", "kind":"CiliumNetworkPolicy",
                    "metadata":{"namespace":"prod","name":"allow-dns"},
                    "spec":{"endpointSelector":{"matchLabels":{"app":"web"}},
                        "ingress":[{}],
                        "egress":[{"toPorts":[{"ports":[{"port":"53"}],
                            "rules":{"dns":[{"matchPattern":"*.example.org"}]}}]}],
                        "egressDeny":[{"toEntities":["world"]}]}
                }))
                .unwrap(),
            )],
            cidr_groups: vec![crate::kube_client::cilium::CiliumCidrGroupSummary {
                name: "partners".into(),
                cidrs: vec!["10.0.0.0/24".into()],
                age_secs: 90,
            }],
            pod_ip_pools: vec![crate::kube_client::cilium::CiliumPoolSummary {
                kind: "CiliumPodIPPool".into(),
                name: "default".into(),
                cidrs: vec!["10.245.0.0/16".into()],
                detail: Some("maskSize=24".into()),
                age_secs: 90,
            }],
            lb_ip_pools: vec![crate::kube_client::cilium::CiliumPoolSummary {
                kind: "CiliumLoadBalancerIPPool".into(),
                name: "lb-pool".into(),
                cidrs: vec!["192.0.2.0/24".into()],
                detail: Some("disabled=false".into()),
                age_secs: 90,
            }],
            l2_announcement_policies: vec![
                crate::kube_client::cilium::CiliumL2AnnouncementSummary {
                    name: "l2-policy".into(),
                    interfaces: vec!["eth0".into()],
                    load_balancer_ips: true,
                    external_ips: false,
                    age_secs: 90,
                },
            ],
            available_kinds: vec![
                "CiliumNode".into(),
                "CiliumNetworkPolicy".into(),
                "CiliumClusterwideNetworkPolicy".into(),
                "CiliumEndpoint".into(),
                "CiliumIdentity".into(),
                "CiliumCIDRGroup".into(),
                "CiliumPodIPPool".into(),
                "CiliumLoadBalancerIPPool".into(),
                "CiliumL2AnnouncementPolicy".into(),
            ],
            access_warnings: Vec::new(),
        }
    }

    #[test]
    fn cilium_filter_keeps_cluster_policies_and_refresh_invalidates_selection() {
        let mut state = test_state();
        let mut snapshot = cilium_snapshot();
        let mut cluster = snapshot.policies[0].clone();
        cluster.kind = "CiliumClusterwideNetworkPolicy".into();
        cluster.namespace = None;
        let id = cluster.id();
        snapshot.policies.push(cluster);
        state.apply(Update::Cilium(Some(snapshot.clone())));
        state.selected_namespace = Some("dev".into());
        for query in ["APP=web", "*.EXAMPLE.org", "world", "53/ANY", "egressDeny"] {
            state.search_query = query.into();
            assert_eq!(
                state
                    .filtered_cilium_policies()
                    .map(|p| p.id())
                    .collect::<Vec<_>>(),
                std::slice::from_ref(&id)
            );
        }
        state.selected_cilium_policy = Some(id);
        state.apply(Update::Cilium(Some(snapshot)));
        assert!(state.selected_cilium_policy_summary().is_some());
        state.apply(Update::Cilium(Some(cilium_snapshot())));
        assert!(state.selected_cilium_policy.is_none());
    }

    #[test]
    fn cilium_explorer_opens_closes_and_filters_rules() {
        let mut state = test_state();
        state.apply(Update::Cilium(Some(cilium_snapshot())));
        state.active_tab = NavTab::Cilium;
        let mut rt = rune::Runtime::new(
            state,
            crate::ui::views::root_view,
            (1500.0, 2400.0),
            rune::Env::new(true, 1.0),
        );
        rt.frame(0.0);
        rt.frame(0.3);
        for key in [
            "cilium-policy-CiliumNetworkPolicy-prod/allow-dns",
            "cilium-policy-close",
        ] {
            let (x, y) = rt.find(key).unwrap();
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.0);
            rt.frame(0.3);
            if key != "cilium-policy-close" {
                for expected in [
                    "endpointSelector: app=web",
                    "ingress · default-deny: on",
                    "L7 DNS",
                    "egressDeny[0]",
                    "override all allows",
                ] {
                    assert!(
                        rt.elements()
                            .iter()
                            .any(|e| e.text.as_ref().is_some_and(|s| s.contains(expected))),
                        "missing {expected}"
                    );
                }
            }
        }
        assert!(rt.state.selected_cilium_policy.is_none());
        let mut state = test_state();
        state.apply(Update::Cilium(Some(cilium_snapshot())));
        state.active_tab = NavTab::Cilium;
        state.search_query = "no-such-policy".into();
        let mut rt = rune::Runtime::new(
            state,
            crate::ui::views::root_view,
            (1500.0, 2400.0),
            rune::Env::new(true, 1.0),
        );
        rt.frame(0.0);
        rt.frame(0.3);
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.text.as_deref() == Some("No Cilium policies match the current filter."))
        );
    }

    #[test]
    fn cilium_tab_follows_detection_and_resets_when_absent() {
        let mut state = test_state();
        assert!(
            !state
                .palette_entries()
                .iter()
                .any(|entry| entry.action == PaletteAction::Navigate(NavTab::Cilium))
        );
        state.active_tab = NavTab::Cilium;
        state.apply(Update::Cilium(None));
        assert_eq!(state.active_tab, NavTab::Overview);

        state.apply(Update::Cilium(Some(cilium_snapshot())));
        assert!(
            state
                .palette_entries()
                .iter()
                .any(|entry| entry.action == PaletteAction::Navigate(NavTab::Cilium))
        );
        state.active_tab = NavTab::Cilium;
        state.apply(Update::Cilium(None));
        assert_eq!(state.active_tab, NavTab::Overview);
    }

    #[test]
    fn cilium_view_renders_read_only_overview_and_warnings() {
        let warning = "Could not list CiliumEndpoint: 403 Forbidden";
        let mut state = test_state();
        let mut snapshot = cilium_snapshot();
        snapshot.access_warnings = vec![warning.into()];
        state.apply(Update::Cilium(Some(snapshot)));
        state.pods = vec![
            pod("cilium-nwflm", "kube-system"),
            pod("cilium-operator-abc", "kube-system"),
            pod("web-0", "prod"),
        ];
        state.active_tab = NavTab::Cilium;
        assert_eq!(state.cilium_component_pods().count(), 2);

        let mut rt = rune::Runtime::new(
            state,
            crate::ui::views::root_view,
            (1400.0, 2200.0),
            rune::Env::new(true, 1.0),
        );
        rt.frame(0.0);
        rt.frame(0.3);

        let texts: Vec<String> = rt
            .elements()
            .into_iter()
            .filter_map(|element| element.text)
            .collect();
        for expected in [
            "Cilium",
            "safe edits · dry-run",
            "Partial Cilium view",
            warning,
            "generic-veth",
            "kind-control-plane",
            "coredns-abc",
            "allow-dns",
            "partners",
            "lb-pool",
            "default",
            "l2-policy",
        ] {
            assert!(
                texts.iter().any(|text| text == expected),
                "missing {expected:?} in {texts:?}"
            );
        }
        for key in [
            "cilium-access-warnings",
            "cilium-pod-kube-system/cilium-nwflm",
            "cilium-pod-kube-system/cilium-operator-abc",
            "cilium-node-kind-control-plane",
            "cilium-endpoint-kube-system/coredns-abc",
            "cilium-policy-CiliumNetworkPolicy-prod/allow-dns",
            "cilium-cidr-group-partners",
            "cilium-pod-pool-default",
            "cilium-lb-pool-lb-pool",
            "cilium-l2-announcement-l2-policy",
        ] {
            assert!(rt.find(key).is_some(), "missing key {key}");
        }
        assert!(rt.find("cilium-pod-prod/web-0").is_none());
    }

    #[test]
    fn cilium_phase3_view_offers_editing_for_available_kinds() {
        let mut state = test_state();
        state.apply(Update::Cilium(Some(cilium_snapshot())));
        state.active_tab = NavTab::Cilium;
        let mut rt = rune::Runtime::new(
            state,
            crate::ui::views::root_view,
            (1700.0, 3200.0),
            rune::Env::new(true, 1.0),
        );
        rt.frame(0.0);
        rt.frame(0.3);
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.text.as_deref() == Some("safe edits · dry-run"))
        );
        for key in [
            "create-CiliumNetworkPolicy",
            "create-CiliumClusterwideNetworkPolicy",
            "create-CiliumCIDRGroup",
            "create-CiliumLoadBalancerIPPool",
            "create-CiliumPodIPPool",
            "create-CiliumL2AnnouncementPolicy",
            "edit-CiliumCIDRGroup:partners",
            "delete-CiliumCIDRGroup:partners",
            "edit-CiliumLoadBalancerIPPool:lb-pool",
            "delete-CiliumLoadBalancerIPPool:lb-pool",
            "edit-CiliumPodIPPool:default",
            "delete-CiliumPodIPPool:default",
            "edit-CiliumL2AnnouncementPolicy:l2-policy",
            "delete-CiliumL2AnnouncementPolicy:l2-policy",
        ] {
            assert!(rt.find(key).is_some(), "missing key {key}");
        }
        let (x, y) = rt
            .find("cilium-policy-CiliumNetworkPolicy-prod/allow-dns")
            .unwrap();
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.3);
        assert!(rt.find("edit-CiliumNetworkPolicy:prod/allow-dns").is_some());
        assert!(
            rt.find("delete-CiliumNetworkPolicy:prod/allow-dns")
                .is_some()
        );
    }

    #[test]
    fn cilium_phase3_unavailable_kinds_stay_read_only_and_reject_writes() {
        let mut state = test_state();
        let mut snapshot = cilium_snapshot();
        snapshot.available_kinds = vec!["CiliumNode".into()];
        state.apply(Update::Cilium(Some(snapshot)));
        state.active_tab = NavTab::Cilium;
        let mut rt = rune::Runtime::new(
            state,
            crate::ui::views::root_view,
            (1400.0, 2200.0),
            rune::Env::new(true, 1.0),
        );
        rt.frame(0.0);
        rt.frame(0.3);
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.text.as_deref() == Some("read-only overview"))
        );
        for key in [
            "create-CiliumCIDRGroup",
            "edit-CiliumCIDRGroup:partners",
            "delete-CiliumCIDRGroup:partners",
            "create-CiliumNetworkPolicy",
        ] {
            assert!(rt.find(key).is_none(), "unexpected key {key}");
        }

        let (mut state, mut commands) = test_state_with_commands();
        let mut snapshot = cilium_snapshot();
        snapshot.available_kinds = vec!["CiliumNode".into()];
        state.apply(Update::Cilium(Some(snapshot)));
        state.create_manifest(EditableKind::CiliumCIDRGroup, "");
        assert!(state.manifest_editor.is_none());
        assert!(state.toasts.iter().any(|toast| {
            !toast.ok
                && toast
                    .title
                    .contains("Cilium editing is disabled for CiliumCIDRGroup")
        }));
        state.edit_manifest(EditableKind::CiliumNetworkPolicy, "prod", "allow-dns");
        assert!(state.manifest_editor.is_none());
        state.confirm_delete_resource(EditableKind::CiliumCIDRGroup, "", "partners");
        assert!(state.confirm_dialog.is_none());
        assert!(state.delete_preview.is_none());
        assert!(commands.try_recv().is_err());
        assert!(!state.cilium_editing_available());
    }

    #[test]
    fn cilium_partial_access_feeds_diagnostics_and_write_guard() {
        let (mut state, _commands) = test_state_with_commands();
        let warning = "Could not list CiliumEndpoint: 403 Forbidden";
        let mut snapshot = cilium_snapshot();
        snapshot.available_kinds = vec!["CiliumNode".into(), "CiliumNetworkPolicy".into()];
        snapshot.access_warnings = vec![warning.into()];
        state.apply(Update::Cilium(Some(snapshot)));

        let diagnostics = state.cilium_diagnostics();
        let access = diagnostics
            .iter()
            .find(|diagnostic| diagnostic.category == "Access")
            .expect("partial access warning should be surfaced in diagnostics");
        assert_eq!(access.severity, CiliumDiagnosticSeverity::Warning);
        assert_eq!(access.message, warning);

        assert!(state.cilium_kind_editable(EditableKind::CiliumNetworkPolicy));
        assert!(!state.cilium_kind_editable(EditableKind::CiliumCIDRGroup));
        state.create_manifest(EditableKind::CiliumCIDRGroup, "");
        assert!(state.manifest_editor.is_none());
        assert!(state.toasts.iter().any(|toast| {
            !toast.ok
                && toast
                    .title
                    .contains("Cilium editing is disabled for CiliumCIDRGroup")
                && toast.title.contains("partial Cilium view warnings")
        }));

        state.create_manifest(EditableKind::CiliumNetworkPolicy, "prod");
        assert!(state.manifest_editor.is_some());
    }

    #[test]
    fn cilium_phase3_manifest_editor_validates_and_tracks_available_kinds() {
        let (mut state, mut commands) = test_state_with_commands();
        let mut snapshot = cilium_snapshot();
        snapshot.available_kinds = vec!["CiliumNetworkPolicy".into()];
        state.apply(Update::Cilium(Some(snapshot)));
        state.selected_namespace = Some("prod".into());

        state.create_manifest(EditableKind::CiliumCIDRGroup, "");
        assert!(state.manifest_editor.is_none());

        state.create_manifest(EditableKind::CiliumNetworkPolicy, "prod");
        let editor = state.manifest_editor.as_ref().expect("CNP create editor");
        assert!(editor.creating);
        assert!(editor.yaml_text.text.contains("apiVersion: cilium.io/v2"));
        assert!(editor.yaml_text.text.contains("namespace: prod"));
        let valid = editor.yaml_text.text.replace("name: \"\"", "name: demo");
        state.manifest_editor.as_mut().unwrap().yaml_text.text = valid.clone();
        assert!(state.validate_manifest_editor_input());
        assert!(state.manifest_editor.as_ref().unwrap().error.is_none());

        let invalid = "apiVersion: cilium.io/v2\nkind: CiliumNetworkPolicy\nmetadata:\n  name: demo\n  namespace: prod\nspec:\n  ingress: []\n";
        state.manifest_editor.as_mut().unwrap().yaml_text.text = invalid.into();
        assert!(!state.validate_manifest_editor_input());
        assert!(
            state
                .manifest_editor
                .as_ref()
                .unwrap()
                .error
                .as_deref()
                .is_some_and(|error| error.contains("endpointSelector"))
        );
        state.manifest_editor = None;

        state.edit_manifest(EditableKind::CiliumNetworkPolicy, "prod", "allow-dns");
        assert!(state.manifest_editor.is_some());
        assert!(matches!(
            commands.try_recv().unwrap(),
            UiEvent::LoadManifestForEdit { kind: EditableKind::CiliumNetworkPolicy, namespace, name, .. }
                if namespace == "prod" && name == "allow-dns"
        ));
        state.manifest_editor = None;

        state.confirm_delete_resource(EditableKind::CiliumNetworkPolicy, "prod", "allow-dns");
        assert!(state.confirm_dialog.is_none());
        let dialog = state
            .delete_preview
            .as_ref()
            .expect("Cilium delete preview");
        assert!(dialog.loading);
        let delete_request = dialog.request;
        assert!(matches!(
            commands.try_recv().unwrap(),
            UiEvent::PreviewDeleteResource { request, kind: EditableKind::CiliumNetworkPolicy, namespace, name }
                if request == delete_request && namespace == "prod" && name == "allow-dns"
        ));
        state.apply(Update::DeletePreviewResult {
            request: delete_request,
            result: Ok(ManifestDeletePreview {
                kind: EditableKind::CiliumNetworkPolicy,
                namespace: "prod".into(),
                name: "allow-dns".into(),
                yaml: "apiVersion: cilium.io/v2\nkind: CiliumNetworkPolicy\n".into(),
                warnings: vec!["Deleting a Cilium network policy removes enforcement.".into()],
                impact: vec!["Deletes CiliumNetworkPolicy prod/allow-dns".into()],
            }),
        });
        let preview = state
            .delete_preview
            .as_ref()
            .and_then(|dialog| dialog.preview.as_ref())
            .expect("Cilium delete preview loaded");
        assert!(!preview.warnings.is_empty());
        state.delete_preview = None;
        assert!(state.cilium_editing_available());
        assert!(state.cilium_kind_editable(EditableKind::CiliumNetworkPolicy));
        assert!(!state.cilium_kind_editable(EditableKind::CiliumCIDRGroup));
        state.apply(Update::Cilium(Some(cilium_snapshot())));
        assert!(state.cilium_editing_available());
        assert!(state.cilium_kind_editable(EditableKind::CiliumCIDRGroup));
    }

    #[test]
    fn cilium_phase4_delete_preview_warns_for_cidr_refs_and_only_pool() {
        let mut state = test_state();
        let mut snapshot = cilium_snapshot();
        snapshot.policies[0].specs[0]
            .egress
            .deny
            .push("L3 toCIDRSet: cidrGroupRef=partners".into());
        state.apply(Update::Cilium(Some(snapshot)));
        state.confirm_delete_resource(EditableKind::CiliumCIDRGroup, "", "partners");
        let request = state.delete_preview.as_ref().unwrap().request;
        state.apply(Update::DeletePreviewResult {
            request,
            result: Ok(ManifestDeletePreview {
                kind: EditableKind::CiliumCIDRGroup,
                namespace: String::new(),
                name: "partners".into(),
                yaml: "apiVersion: cilium.io/v2\nkind: CiliumCIDRGroup\n".into(),
                warnings: vec!["Deleting a CIDR group can break policies.".into()],
                impact: vec!["Deletes CiliumCIDRGroup partners".into()],
            }),
        });
        let warnings = &state
            .delete_preview
            .as_ref()
            .and_then(|dialog| dialog.preview.as_ref())
            .unwrap()
            .warnings;
        assert!(
            warnings
                .iter()
                .any(|warning| warning.contains("referenced by 1 Cilium policy")
                    && warning.contains("CiliumNetworkPolicy-prod/allow-dns")),
            "{warnings:?}"
        );

        state.confirm_delete_resource(EditableKind::CiliumPodIPPool, "", "default");
        let request = state.delete_preview.as_ref().unwrap().request;
        state.apply(Update::DeletePreviewResult {
            request,
            result: Ok(ManifestDeletePreview {
                kind: EditableKind::CiliumPodIPPool,
                namespace: String::new(),
                name: "default".into(),
                yaml: "apiVersion: cilium.io/v2alpha1\nkind: CiliumPodIPPool\n".into(),
                warnings: vec!["Deleting a pod IP pool can strand pod IPs.".into()],
                impact: vec!["Deletes CiliumPodIPPool default".into()],
            }),
        });
        let warnings = &state
            .delete_preview
            .as_ref()
            .and_then(|dialog| dialog.preview.as_ref())
            .unwrap()
            .warnings;
        assert!(
            warnings
                .iter()
                .any(|warning| warning.contains("only Cilium pod IP pool")),
            "{warnings:?}"
        );
    }

    #[test]
    fn cilium_phase4_editor_rejects_pool_cidr_overlaps() {
        let (mut state, _commands) = test_state_with_commands();
        state.apply(Update::Cilium(Some(cilium_snapshot())));
        state.selected_namespace = Some("prod".into());

        state.create_manifest(EditableKind::CiliumLoadBalancerIPPool, "");
        let yaml = state
            .manifest_editor
            .as_ref()
            .unwrap()
            .yaml_text
            .text
            .clone();
        state.manifest_editor.as_mut().unwrap().yaml_text.text = yaml
            .replace("name: \"\"", "name: new-lb")
            .replace("192.0.2.0/24", "192.0.2.128/25");
        assert!(!state.validate_manifest_editor_input());
        let error = state
            .manifest_editor
            .as_ref()
            .unwrap()
            .error
            .clone()
            .unwrap();
        assert!(
            error.contains("CiliumLoadBalancerIPPool CIDR 192.0.2.128/25")
                && error.contains("lb-pool"),
            "{error}"
        );
        state.manifest_editor.as_mut().unwrap().yaml_text.text =
            yaml.replace("name: \"\"", "name: new-lb").replace(
                "    - cidr: 192.0.2.0/24",
                "    - cidr: 198.51.100.0/24\n    - cidr: 198.51.100.0/25",
            );
        assert!(!state.validate_manifest_editor_input());
        assert!(
            state
                .manifest_editor
                .as_ref()
                .unwrap()
                .error
                .as_deref()
                .is_some_and(|error| error.contains("another CIDR in this manifest"))
        );

        state.manifest_editor = None;
        state.create_manifest(EditableKind::CiliumPodIPPool, "");
        let yaml = state
            .manifest_editor
            .as_ref()
            .unwrap()
            .yaml_text
            .text
            .clone();
        state.manifest_editor.as_mut().unwrap().yaml_text.text = yaml
            .replace("name: \"\"", "name: new-pods")
            .replace("10.0.0.0/16", "10.245.128.0/17");
        assert!(!state.validate_manifest_editor_input());
        let error = state
            .manifest_editor
            .as_ref()
            .unwrap()
            .error
            .clone()
            .unwrap();
        assert!(
            error.contains("CiliumPodIPPool CIDR 10.245.128.0/17") && error.contains("default"),
            "{error}"
        );
        // Editing the existing pool with the same CIDR is allowed.
        state.manifest_editor.as_mut().unwrap().yaml_text.text = yaml
            .replace("name: \"\"", "name: default")
            .replace("10.0.0.0/16", "10.245.0.0/16");
        assert!(state.validate_manifest_editor_input());
    }

    #[test]
    fn cilium_phase4_cidr_group_edit_preview_lists_references() {
        let mut state = test_state();
        let mut snapshot = cilium_snapshot();
        snapshot.policies[0].specs[0]
            .ingress
            .allow
            .push("L3 fromCIDRSet: cidrGroupRef=partners".into());
        state.apply(Update::Cilium(Some(snapshot)));
        state.edit_manifest(EditableKind::CiliumCIDRGroup, "", "partners");
        let request = state.manifest_request;
        let preview = ManifestEditPreview::for_test(
            EditableKind::CiliumCIDRGroup,
            "",
            "partners",
            "--- live\n+++ dry-run\n@@\n-    - 10.0.0.0/24\n+    - 10.0.0.0/24\n+    - 10.0.1.0/24\n",
        );
        state.apply(Update::ManifestEditResult {
            request,
            result: Ok(preview),
        });
        let warnings = &state
            .manifest_editor
            .as_ref()
            .unwrap()
            .preview
            .as_ref()
            .unwrap()
            .warnings;
        assert!(
            warnings
                .iter()
                .any(|warning| warning.contains("referenced by 1 Cilium policy")
                    && warning.contains("CiliumNetworkPolicy-prod/allow-dns")),
            "{warnings:?}"
        );
    }

    #[test]
    fn cilium_phase4_delete_preview_overlay_confirms() {
        let (mut state, mut commands) = test_state_with_commands();
        state.apply(Update::Cilium(Some(cilium_snapshot())));
        state.active_tab = NavTab::Cilium;
        state.confirm_delete_resource(EditableKind::CiliumCIDRGroup, "", "partners");
        let request = state.delete_preview.as_ref().unwrap().request;
        let _ = commands.try_recv();
        let mut preview = ManifestDeletePreview {
            kind: EditableKind::CiliumCIDRGroup,
            namespace: String::new(),
            name: "partners".into(),
            yaml: "apiVersion: cilium.io/v2\nkind: CiliumCIDRGroup\nmetadata:\n  name: partners\n"
                .into(),
            warnings: vec!["Deleting a CIDR group can break policies that reference it.".into()],
            impact: vec!["Deletes CiliumCIDRGroup partners".into()],
        };
        preview
            .warnings
            .push("CIDR group is referenced by 1 Cilium policy.".into());
        state.apply(Update::DeletePreviewResult {
            request,
            result: Ok(preview),
        });
        let mut rt = rune::Runtime::new(
            state,
            crate::ui::views::root_view,
            (1400.0, 1400.0),
            rune::Env::new(true, 1.0),
        );
        rt.frame(0.0);
        rt.frame(0.3);
        assert!(rt.find("delete-impact-summary").is_some());
        assert!(rt.find("delete-risk-warnings").is_some());
        assert!(rt.find("confirm-delete-preview").is_some());
        let (x, y) = rt.find("confirm-delete-preview").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.0);
        assert!(matches!(
            commands.try_recv().unwrap(),
            UiEvent::DeleteResource { kind: EditableKind::CiliumCIDRGroup, namespace, name }
                if namespace.is_empty() && name == "partners"
        ));
        assert!(rt.state.delete_preview.is_none());
    }

    #[test]
    fn cilium_diagnostics_flag_pod_endpoint_ipam_config_and_events() {
        let mut state = test_state();
        let mut snapshot = cilium_snapshot();
        snapshot.config.as_mut().unwrap().kube_proxy_replacement = Some("strict".into());
        snapshot.nodes[0].operator_error = Some("no CIDRs".into());
        snapshot.nodes[0].depleted_pod_cidrs = vec!["10.245.1.0/24".into()];
        snapshot.endpoints[0].state = Some("not-ready".into());
        snapshot.endpoints[0].identity_id = None;
        snapshot.endpoints[0].identity_labels = 0;
        snapshot.policies[0].specs[0].endpoint_selector = Some("{} (all endpoints)".into());
        snapshot.policies[0].specs[0].egress.enable_default_deny = Some(false);
        snapshot.cidr_groups[0].cidrs.clear();
        snapshot.lb_ip_pools[0].detail = Some("disabled".into());
        state.apply(Update::Cilium(Some(snapshot)));

        let mut bad_pod = pod("cilium-nwflm", "kube-system");
        bad_pod.status = PodPhase::CrashLoopBackOff;
        bad_pod.ready = "0/2".into();
        bad_pod.restarts = 4;
        bad_pod.containers = vec![ContainerSummary {
            name: "cilium-agent".into(),
            image: "quay.io/cilium/cilium:v1.20".into(),
            ready: false,
            restarts: 4,
            state: ContainerState::Waiting {
                reason: Some("CrashLoopBackOff".into()),
            },
            cpu_request: None,
            memory_request: None,
            cpu_limit: None,
            memory_limit: None,
        }];
        state.pods = vec![
            bad_pod,
            pod("kube-proxy-abc", "kube-system"),
            pod("web-0", "prod"),
        ];
        state.events = vec![
            EventSummary {
                name: "ev-cilium".into(),
                namespace: "kube-system".into(),
                event_type: EventType::Warning,
                reason: "BackOff".into(),
                object: "Pod/cilium-nwflm".into(),
                object_uid: None,
                message: "Back-off restarting failed container".into(),
                source: "kubelet".into(),
                count: 3,
                age_secs: 5,
            },
            EventSummary {
                name: "ev-other".into(),
                namespace: "kube-system".into(),
                event_type: EventType::Warning,
                reason: "Unhealthy".into(),
                object: "Pod/coredns".into(),
                object_uid: None,
                message: "Readiness probe failed".into(),
                source: "kubelet".into(),
                count: 1,
                age_secs: 10,
            },
            EventSummary {
                name: "ev-prod".into(),
                namespace: "prod".into(),
                event_type: EventType::Normal,
                reason: "Scheduled".into(),
                object: "Pod/web-0".into(),
                object_uid: None,
                message: "Assigned".into(),
                source: "scheduler".into(),
                count: 1,
                age_secs: 15,
            },
        ];
        assert_eq!(state.cilium_events().count(), 1);
        let diagnostics = state.cilium_diagnostics();
        let messages: Vec<&str> = diagnostics
            .iter()
            .map(|diagnostic| diagnostic.message.as_str())
            .collect();
        for expected in [
            "Pod kube-system/cilium-nwflm is CrashLoopBackOff (ready 0/2)",
            "Pod kube-system/cilium-nwflm has 4 restart(s)",
            "Container kube-system/cilium-nwflm/cilium-agent is waiting: CrashLoopBackOff",
            "CiliumEndpoint kube-system/coredns-abc is not-ready",
            "CiliumEndpoint kube-system/coredns-abc has no Cilium identity",
            "CiliumNode kind-control-plane reports an IPAM operator error: no CIDRs",
            "CiliumNode kind-control-plane has 1 depleted pod CIDR(s): 10.245.1.0/24",
            "kube-proxy replacement is 'strict' while kube-proxy pods are present in the current snapshot.",
            "Hubble is enabled but no Hubble Relay pod is present in the current pod snapshot.",
            "Policy CiliumNetworkPolicy-prod/allow-dns has an empty endpointSelector and selects every endpoint in scope.",
            "Policy CiliumNetworkPolicy-prod/allow-dns explicitly disables default-deny for egress.",
            "CiliumCIDRGroup partners has no externalCIDRs.",
            "Load balancer IP pool lb-pool is disabled.",
            "Cilium warning event BackOff on Pod/cilium-nwflm: Back-off restarting failed container",
        ] {
            assert!(
                messages.contains(&expected),
                "missing {expected:?} in {messages:?}"
            );
        }
        assert!(
            !messages
                .iter()
                .any(|message| message.contains("Readiness probe failed"))
        );
        let find = |needle: &str| {
            diagnostics
                .iter()
                .find(|diagnostic| diagnostic.message.contains(needle))
                .unwrap()
        };
        assert_eq!(
            find("is CrashLoopBackOff").severity,
            CiliumDiagnosticSeverity::Critical
        );
        assert_eq!(
            find("IPAM operator error").severity,
            CiliumDiagnosticSeverity::Critical
        );
        assert_eq!(
            find("is not-ready").severity,
            CiliumDiagnosticSeverity::Warning
        );
        assert_eq!(find("kube-proxy replacement").category, "Config");
        assert_eq!(find("warning event").category, "Event");
        assert!(
            diagnostics
                .iter()
                .all(|diagnostic| diagnostic.category != "Bogus")
        );
        // Findings are sorted critical-first.
        assert_eq!(
            diagnostics.first().unwrap().severity,
            CiliumDiagnosticSeverity::Critical
        );
    }

    #[test]
    fn cilium_view_shows_diagnostics_hubble_and_events() {
        let mut state = test_state();
        let mut snapshot = cilium_snapshot();
        snapshot.nodes[0].operator_error = Some("pool exhausted".into());
        state.apply(Update::Cilium(Some(snapshot)));
        let mut bad_pod = pod("cilium-nwflm", "kube-system");
        bad_pod.status = PodPhase::CrashLoopBackOff;
        bad_pod.ready = "0/2".into();
        bad_pod.restarts = 2;
        state.pods = vec![
            bad_pod,
            pod("hubble-relay-0", "kube-system"),
            pod("hubble-ui-0", "kube-system"),
        ];
        state.events = vec![EventSummary {
            name: "ev-cilium".into(),
            namespace: "kube-system".into(),
            event_type: EventType::Warning,
            reason: "BackOff".into(),
            object: "Pod/cilium-nwflm".into(),
            object_uid: None,
            message: "Back-off restarting failed container".into(),
            source: "kubelet".into(),
            count: 3,
            age_secs: 5,
        }];
        state.active_tab = NavTab::Cilium;
        let mut rt = rune::Runtime::new(
            state,
            crate::ui::views::root_view,
            (1500.0, 3600.0),
            rune::Env::new(true, 1.0),
        );
        rt.frame(0.0);
        rt.frame(0.3);
        let texts: Vec<String> = rt
            .elements()
            .into_iter()
            .filter_map(|element| element.text)
            .collect();
        for expected in [
            "Diagnostics",
            "CiliumNode kind-control-plane reports an IPAM operator error: pool exhausted",
            "Pod kube-system/cilium-nwflm is CrashLoopBackOff (ready 0/2)",
            "Hubble (optional)",
            "Cilium events",
            "Back-off restarting failed container",
        ] {
            assert!(
                texts.iter().any(|text| text.contains(expected)),
                "missing {expected:?} in {texts:?}"
            );
        }
        for key in [
            "cilium-diagnostics",
            "cilium-diagnostic-0",
            "cilium-hubble",
            "cilium-hubble-relay-kube-system/hubble-relay-0",
            "cilium-hubble-ui-kube-system/hubble-ui-0",
            "cilium-event-kube-system/ev-cilium",
        ] {
            assert!(rt.find(key).is_some(), "missing key {key}");
        }
    }

    #[test]
    fn cilium_view_shows_empty_diagnostics_and_events() {
        let mut state = test_state();
        let mut snapshot = cilium_snapshot();
        snapshot.config = None;
        snapshot.nodes.clear();
        snapshot.endpoints.clear();
        snapshot.policies.clear();
        snapshot.cidr_groups.clear();
        snapshot.pod_ip_pools.clear();
        snapshot.lb_ip_pools.clear();
        snapshot.l2_announcement_policies.clear();
        snapshot.access_warnings.clear();
        state.apply(Update::Cilium(Some(snapshot)));
        state.active_tab = NavTab::Cilium;
        let mut rt = rune::Runtime::new(
            state,
            crate::ui::views::root_view,
            (1400.0, 1800.0),
            rune::Env::new(true, 1.0),
        );
        rt.frame(0.0);
        rt.frame(0.3);
        let texts: Vec<String> = rt
            .elements()
            .into_iter()
            .filter_map(|element| element.text)
            .collect();
        for expected in [
            "No Cilium diagnostics detected.",
            "No recent Cilium events.",
            "Hubble Relay: No Hubble Relay pod in the current pod snapshot.",
            "Hubble UI: No Hubble UI pod in the current pod snapshot.",
        ] {
            assert!(
                texts.iter().any(|text| text == expected),
                "missing {expected:?} in {texts:?}"
            );
        }
        for key in ["cilium-diagnostics", "cilium-hubble"] {
            assert!(rt.find(key).is_some(), "missing key {key}");
        }
    }
}
