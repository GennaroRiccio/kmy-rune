//! Bridge between Rune's single-threaded UI loop and the tokio worker.
//!
//! Only the initial connection is handed to Rune via a static. Each subsequent
//! connection gets independent channels and a fresh set of background tasks.
//!
//! Data flows one way through a `std::sync::mpsc` channel: the worker sends
//! [`Update`] values and the UI drains them in `poll`, which keeps the UI
//! thread free of locks and `.await`s. Commands flow the other way through a
//! tokio unbounded channel.

use std::sync::{Arc, Mutex, OnceLock, mpsc};
use std::time::Duration;

use tokio::sync::mpsc as tokio_mpsc;
use tokio::time::MissedTickBehavior;

use crate::alerting::{Alert, AlertManager};
use crate::config::AppConfig;
use crate::kube_client::{
    KubeClient,
    calico::CalicoSnapshot,
    cilium::CiliumSnapshot,
    deployments::{DeploymentDetail, DeploymentSummary},
    events::EventSummary,
    gateway::{GatewaySummary, HttpRouteSummary},
    logs::LogLine,
    manifest::{ManifestDeletePreview, resource_ref},
    namespaces::NamespaceDetail,
    namespaces::NamespaceSummary,
    networking::{EndpointSummary, IngressSummary},
    networkpolicies::NetworkPolicySummary,
    nodes::{NodeDetail, NodeSummary},
    pods::{PodDetail, PodSummary},
    resources::{
        ConfigMapSummary, CronJobSummary, DaemonSetSummary, JobSummary, SecretSummary,
        StatefulSetSummary,
    },
    services::{ServiceDetail, ServiceSummary},
    volumes::PvSummary,
    volumes::PvcSummary,
};
use crate::metrics::{MetricsCollector, MetricsSnapshot};

use super::state::UiEvent;
use crate::error::Error;
mod watch;

/// A batch of cluster data produced by the background worker.
#[derive(Debug)]
pub enum Update {
    Connected(Box<Connection>),
    SwitchFailed(String),
    Loading(bool),
    ListFailed(super::state::NavTab, Error),
    Error(String),
    Namespaces(Vec<NamespaceSummary>),
    Nodes(Vec<NodeSummary>),
    Pods(Vec<PodSummary>),
    Deployments(Vec<DeploymentSummary>),
    DeploymentDetail {
        request: u64,
        detail: Result<Box<DeploymentDetail>, Error>,
    },
    Services(Vec<ServiceSummary>),
    ConfigMaps(Vec<ConfigMapSummary>),
    Secrets(Vec<SecretSummary>),
    StatefulSets(Vec<StatefulSetSummary>),
    DaemonSets(Vec<DaemonSetSummary>),
    Jobs(Vec<JobSummary>),
    CronJobs(Vec<CronJobSummary>),
    NodeDetail {
        request: u64,
        detail: Result<Box<NodeDetail>, Error>,
    },
    ServiceDetail {
        request: u64,
        detail: Result<Box<ServiceDetail>, Error>,
    },
    NamespaceDetail {
        request: u64,
        detail: Result<Box<NamespaceDetail>, Error>,
    },
    Ingresses(Vec<IngressSummary>),
    Endpoints(Vec<EndpointSummary>),
    NetworkPolicies(Vec<NetworkPolicySummary>),
    /// Whether the Gateway API CRDs are installed on the cluster.
    GatewayApiSupported(bool),
    Gateways(Vec<GatewaySummary>),
    HttpRoutes(Vec<HttpRouteSummary>),
    /// Read-only Calico snapshot; `None` when Calico is not installed.
    Calico(Option<CalicoSnapshot>),
    /// Read-only Cilium snapshot; `None` when Cilium is not installed.
    Cilium(Option<CiliumSnapshot>),
    PersistentVolumes(Vec<PvSummary>),
    Claims(Vec<PvcSummary>),
    Events(Vec<EventSummary>),
    Alerts(Vec<Alert>),
    Metrics(MetricsSnapshot),
    /// Describe data and manifest for the pod detail panel.
    PodDetail(Box<PodDetail>),
    /// That fetch failed (deleted pod, permissions, …).
    PodDetailFailed {
        namespace: String,
        name: String,
        message: String,
    },
    ManifestResult(Result<crate::kube_client::deployments::ManifestPreview, String>),
    ManifestApplied,
    ManifestForEdit {
        request: u64,
        result: Result<crate::kube_client::manifest::Snapshot, String>,
    },
    ManifestEditResult {
        request: u64,
        result: Result<crate::kube_client::manifest::ManifestEditPreview, String>,
    },
    ManifestEditApplied {
        request: u64,
    },
    DeletePreviewResult {
        request: u64,
        result: Result<ManifestDeletePreview, String>,
    },
    LogLines(Vec<LogLine>),
    LogStreamEnded,
    /// Content of a file read from inside a container.
    ContainerFile(String),
    /// That read failed (missing file, no shell in the image, …).
    ContainerFileError(String),
    /// A UI command finished successfully; carries the message to show.
    ActionDone(String),
    /// A UI command failed; carries the error to show.
    ActionFailed(String),
}

/// Long-lived handles the worker and the UI share.
pub struct Backend {
    pub kube: Arc<KubeClient>,
    pub metrics: Arc<MetricsCollector>,
    pub alerts: Arc<AlertManager>,
    pub config: AppConfig,
}

static INITIAL: OnceLock<Mutex<Option<Connection>>> = OnceLock::new();

pub struct Connection {
    pub(super) backend: Arc<Backend>,
    pub(super) updates: mpsc::Receiver<Update>,
    pub(super) commands: tokio_mpsc::UnboundedSender<UiEvent>,
}

impl std::fmt::Debug for Connection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Connection")
            .field("context", &self.backend.kube.context)
            .finish_non_exhaustive()
    }
}

pub(super) fn initial() -> Connection {
    INITIAL
        .get()
        .expect("bridge installed")
        .lock()
        .expect("initial connection")
        .take()
        .expect("init runs once")
}

struct Worker {
    backend: Arc<Backend>,
    updates: mpsc::Sender<Update>,
    commands: tokio_mpsc::UnboundedReceiver<UiEvent>,
}

fn channels(backend: Backend) -> (Connection, Worker) {
    let backend = Arc::new(backend);
    let (tx, updates) = mpsc::channel();
    let (commands, rx) = tokio_mpsc::unbounded_channel();
    (
        Connection {
            backend: backend.clone(),
            updates,
            commands,
        },
        Worker {
            backend,
            updates: tx,
            commands: rx,
        },
    )
}

async fn connect(config: &AppConfig, context: &str) -> Result<Backend, Error> {
    let timeout = Duration::from_secs(config.kubernetes.request_timeout_secs.max(1));
    let kube = tokio::time::timeout(timeout, async {
        let client = KubeClient::for_context(config.kubeconfig_path(), Some(context)).await?;
        client.health_check().await?;
        Ok::<_, Error>(Arc::new(client))
    })
    .await
    .map_err(|_| Error::Internal("connection timed out".into()))??;
    Ok(Backend {
        metrics: Arc::new(MetricsCollector::new(kube.clone())),
        alerts: Arc::new(AlertManager::new(config.alerting.clone())),
        kube,
        config: config.clone(),
    })
}

pub fn install(backend: Backend, handle: &tokio::runtime::Handle) {
    let (initial, worker) = channels(backend);
    INITIAL
        .set(Mutex::new(Some(initial)))
        .expect("bridge installed twice");
    handle.spawn(serve(worker));
}

async fn serve(mut worker: Worker) {
    'session: loop {
        let period = Duration::from_secs(worker.backend.config.ui.refresh_interval_secs.max(5));
        let (refresh, mut manual) = tokio::sync::broadcast::channel(16);
        let mut tasks = tokio::task::JoinSet::new();
        let mut logs = tokio::task::JoinSet::new();
        let inputs = watch::start(&refresh, period, &worker, &mut tasks);
        let backend = worker.backend.clone();
        let tx = worker.updates.clone();
        tasks.spawn(async move {
            let mut ticker = tokio::time::interval(period);
            ticker.set_missed_tick_behavior(MissedTickBehavior::Delay);
            let mut gateway_absent = false;
            let mut calico_absent = false;
            let mut cilium_absent = false;
            loop {
                tokio::select! {
                    _ = ticker.tick() => {},
                    signal = manual.recv() => match signal {
                        Ok(watch::Refresh::Mutation) => continue,
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                        _ => {},
                    },
                }
                refresh_samples(
                    &backend,
                    &tx,
                    &inputs,
                    &mut gateway_absent,
                    &mut calico_absent,
                    &mut cilium_absent,
                )
                .await;
            }
        });
        while let Some(command) = worker.commands.recv().await {
            if let UiEvent::StartSession(job) = command {
                while tasks.try_join_next().is_some() {}
                tasks.spawn(job.run(worker.backend.kube.client().clone()));
                continue;
            }
            if let UiEvent::SwitchContext(context) = command {
                match connect(&worker.backend.config, &context).await {
                    Ok(backend) => {
                        let (connection, next) = channels(backend);
                        logs.shutdown().await;
                        tasks.shutdown().await;
                        if worker
                            .updates
                            .send(Update::Connected(Box::new(connection)))
                            .is_err()
                        {
                            return;
                        }
                        worker = next;
                        continue 'session;
                    }
                    Err(error) => {
                        let _ = worker
                            .updates
                            .send(Update::SwitchFailed(format!("{context}: {error}")));
                    }
                }
            } else {
                let _ = handle_command(command, &refresh, &worker, &mut logs).await;
            }
        }
        return;
    }
}

/// Metrics and the optional dynamic Gateway API remain interval-based.
async fn refresh_samples(
    backend: &Backend,
    tx: &mpsc::Sender<Update>,
    inputs: &watch::Inputs,
    gateway_absent: &mut bool,
    calico_absent: &mut bool,
    cilium_absent: &mut bool,
) {
    let send_update = |u| {
        let _ = tx.send(u);
    };

    send_update(Update::Loading(true));

    if !*gateway_absent {
        refresh_gateway_api(&backend.kube, tx, gateway_absent).await;
    }
    if !*calico_absent {
        refresh_calico(&backend.kube, tx, calico_absent).await;
    }
    if !*cilium_absent {
        refresh_cilium(&backend.kube, tx, cilium_absent).await;
    }

    backend.metrics.scrape_nodes().await;
    // Scrape every namespace so the metrics view is cluster-wide, not just the
    // configured default namespace.
    backend.metrics.scrape_pods(None).await;
    send_update(Update::Metrics(backend.metrics.snapshot().await));

    evaluate_alerts(backend, tx, inputs).await;
    send_update(Update::Loading(false));
}

/// Load Gateway API resources when the CRDs are installed.
///
/// The API is optional: a 404 means the cluster has no Gateway API and the UI
/// simply hides the tabs. Once that is known, later refreshes skip the call.
async fn refresh_gateway_api(kube: &KubeClient, tx: &mpsc::Sender<Update>, absent: &mut bool) {
    let send_update = |u| {
        let _ = tx.send(u);
    };
    match kube.list_gateways().await {
        Ok(Some(gateways)) => {
            send_update(Update::GatewayApiSupported(true));
            send_update(Update::Gateways(gateways));
            match kube.list_http_routes().await {
                Ok(Some(routes)) => send_update(Update::HttpRoutes(routes)),
                Ok(None) => send_update(Update::HttpRoutes(Vec::new())),
                Err(error) => tracing::warn!("http routes: {error}"),
            }
        }
        Ok(None) => {
            *absent = true;
            send_update(Update::GatewayApiSupported(false));
        }
        // Forbidden is not "absent": a later refresh with better credentials
        // may succeed, so the discovery stays open and only a warning is logged.
        Err(error) => tracing::warn!("gateways: {error}"),
    }
}

/// Load read-only Calico summaries when the CRDs are installed.
///
/// Like Gateway API discovery, absence is cached after a 404 while permission
/// or transient failures keep retrying and only log a warning.
async fn refresh_calico(kube: &KubeClient, tx: &mpsc::Sender<Update>, absent: &mut bool) {
    let send_update = |u| {
        let _ = tx.send(u);
    };
    match kube.list_calico().await {
        Ok(Some(snapshot)) => send_update(Update::Calico(Some(snapshot))),
        Ok(None) => {
            *absent = true;
            send_update(Update::Calico(None));
        }
        Err(error) => tracing::warn!("calico: {error}"),
    }
}

/// Load read-only Cilium summaries when the CRDs are installed.
///
/// Absence is cached after a 404 while permission or transient failures keep
/// retrying and only log a warning.
async fn refresh_cilium(kube: &KubeClient, tx: &mpsc::Sender<Update>, absent: &mut bool) {
    let send_update = |u| {
        let _ = tx.send(u);
    };
    match kube.list_cilium().await {
        Ok(Some(snapshot)) => send_update(Update::Cilium(Some(snapshot))),
        Ok(None) => {
            *absent = true;
            send_update(Update::Cilium(None));
        }
        Err(error) => tracing::warn!("cilium: {error}"),
    }
}

async fn evaluate_alerts(backend: &Backend, tx: &mpsc::Sender<Update>, inputs: &watch::Inputs) {
    if !backend.config.alerting.enabled {
        return;
    }

    let watch::AlertInputs {
        pods,
        nodes,
        deployments,
    } = inputs.lock().expect("alert inputs").clone();

    backend.alerts.evaluate(&pods, &nodes, &deployments).await;
    let _ = tx.send(Update::Alerts(backend.alerts.active_alerts().await));
}

async fn handle_command(
    command: UiEvent,
    refresh: &tokio::sync::broadcast::Sender<watch::Refresh>,
    worker: &Worker,
    logs: &mut tokio::task::JoinSet<()>,
) -> Result<String, Error> {
    let backend = &worker.backend;
    let send_update = |u| {
        let _ = worker.updates.send(u);
    };
    let result = match command {
        UiEvent::StartSession(_) => unreachable!("handled by session loop"),
        UiEvent::SwitchContext(_) => unreachable!("handled by session loop"),
        UiEvent::RefreshAll => {
            let _ = refresh.send(watch::Refresh::Manual);
            return Ok(String::new());
        }
        UiEvent::ScaleDeployment {
            namespace,
            name,
            replicas,
        } => backend
            .kube
            .scale_deployment(&namespace, &name, replicas)
            .await
            .map(|()| format!("scaled {namespace}/{name} to {replicas}")),
        UiEvent::RestartDeployment { namespace, name } => backend
            .kube
            .restart_deployment(&namespace, &name)
            .await
            .map(|()| format!("restarted {namespace}/{name}")),
        UiEvent::DeleteDeployment { namespace, name } => backend
            .kube
            .delete_deployment(&namespace, &name)
            .await
            .map(|()| format!("deleted {namespace}/{name}")),
        UiEvent::LoadNodeDetail { request, name } => {
            let detail = backend.kube.get_node_detail(&name).await;
            send_update(Update::NodeDetail {
                request,
                detail: detail.map(Box::new),
            });
            return Ok(String::new());
        }
        UiEvent::LoadServiceDetail {
            request,
            namespace,
            name,
        } => {
            let detail = backend.kube.get_service_detail(&namespace, &name).await;
            send_update(Update::ServiceDetail {
                request,
                detail: detail.map(Box::new),
            });
            return Ok(String::new());
        }
        UiEvent::LoadNamespaceDetail { request, name } => {
            let detail = backend.kube.get_namespace_detail(&name).await;
            send_update(Update::NamespaceDetail {
                request,
                detail: detail.map(Box::new),
            });
            return Ok(String::new());
        }
        UiEvent::LoadDeploymentDetail {
            request,
            namespace,
            name,
        } => {
            let detail = backend.kube.get_deployment_detail(&namespace, &name).await;
            send_update(Update::DeploymentDetail {
                request,
                detail: detail.map(Box::new),
            });
            return Ok(String::new());
        }
        UiEvent::LoadPodDetail { namespace, name } => {
            match backend.kube.get_pod_detail(&namespace, &name).await {
                Ok(detail) => send_update(Update::PodDetail(Box::new(detail))),
                Err(error) => send_update(Update::PodDetailFailed {
                    namespace,
                    name,
                    message: error.to_string(),
                }),
            }
            // Reading one pod does not change the lists.
            return Ok("".into());
        }
        UiEvent::DeletePod { namespace, name } => backend
            .kube
            .delete_pod(&namespace, &name)
            .await
            .map(|()| format!("deleted {namespace}/{name}")),
        UiEvent::CordonNode { name } => backend
            .kube
            .cordon_node(&name)
            .await
            .map(|()| format!("cordoned {name}")),
        UiEvent::UncordonNode { name } => backend
            .kube
            .uncordon_node(&name)
            .await
            .map(|()| format!("uncordoned {name}")),
        UiEvent::CreateNamespace { name } => backend
            .kube
            .create_namespace(&name)
            .await
            .map(|()| format!("created namespace {name}")),
        UiEvent::DeleteNamespace { name } => backend
            .kube
            .delete_namespace(&name)
            .await
            .map(|()| format!("deleted namespace {name}")),
        UiEvent::LoadManifestForEdit {
            request,
            kind,
            namespace,
            name,
        } => {
            let result = backend
                .kube
                .get_editable_manifest(kind, &namespace, &name)
                .await;
            send_update(Update::ManifestForEdit {
                request,
                result: result.map_err(|e| e.to_string()),
            });
            return Ok(String::new());
        }
        UiEvent::PreviewManifestEdit {
            request,
            kind,
            namespace,
            name,
            original,
            yaml,
        } => {
            let result = backend
                .kube
                .preview_manifest_edit(kind, &namespace, &name, &original, &yaml)
                .await;
            send_update(Update::ManifestEditResult {
                request,
                result: result.map_err(|e| e.to_string()),
            });
            return Ok(String::new());
        }
        UiEvent::PreviewManifestCreate {
            request,
            kind,
            namespace,
            yaml,
        } => {
            let result = backend
                .kube
                .preview_manifest_create(kind, &namespace, &yaml)
                .await;
            send_update(Update::ManifestEditResult {
                request,
                result: result.map_err(|e| e.to_string()),
            });
            return Ok(String::new());
        }
        UiEvent::PreviewDeleteResource {
            request,
            kind,
            namespace,
            name,
        } => {
            let result = backend
                .kube
                .preview_delete_resource(kind, &namespace, &name)
                .await;
            send_update(Update::DeletePreviewResult {
                request,
                result: result.map_err(|e| e.to_string()),
            });
            return Ok(String::new());
        }
        UiEvent::DeleteResource {
            kind,
            namespace,
            name,
        } => {
            let result = backend.kube.delete_resource(kind, &namespace, &name).await;
            if result.is_ok() && kind.is_calico() {
                let mut absent = false;
                refresh_calico(&backend.kube, &worker.updates, &mut absent).await;
            } else if result.is_ok() && kind.is_cilium() {
                let mut absent = false;
                refresh_cilium(&backend.kube, &worker.updates, &mut absent).await;
            }
            result.map(|()| {
                format!(
                    "deleted {} {}",
                    kind.label(),
                    resource_ref(kind, &namespace, &name)
                )
            })
        }
        UiEvent::ApplyManifestEdit { request, preview } => {
            match backend.kube.apply_manifest_edit(preview).await {
                Ok(resource) => {
                    send_update(Update::ManifestEditApplied { request });
                    if resource.kind.is_calico() {
                        let mut absent = false;
                        refresh_calico(&backend.kube, &worker.updates, &mut absent).await;
                    } else if resource.kind.is_cilium() {
                        let mut absent = false;
                        refresh_cilium(&backend.kube, &worker.updates, &mut absent).await;
                    }
                    Ok(format!(
                        "{} {} {}",
                        if resource.creating {
                            "created"
                        } else {
                            "updated"
                        },
                        resource.kind.label(),
                        resource_ref(resource.kind, &resource.namespace, &resource.name)
                    ))
                }
                Err(error) => {
                    send_update(Update::ManifestEditResult {
                        request,
                        result: Err(error.to_string()),
                    });
                    return Ok(String::new());
                }
            }
        }
        UiEvent::PreviewManifest { namespace, yaml } => {
            let result = backend.kube.preview_deployment(&namespace, &yaml).await;
            send_update(Update::ManifestResult(result.map_err(|e| e.to_string())));
            return Ok(String::new());
        }
        UiEvent::ApplyManifest(preview) => match backend.kube.apply_preview(preview).await {
            Ok(applied) => {
                send_update(Update::ManifestApplied);
                let summary = match applied.as_slice() {
                    [] => "applied manifest".to_string(),
                    [resource] => format!(
                        "applied {} {}/{}",
                        resource.kind, resource.namespace, resource.name
                    ),
                    resources => format!(
                        "applied {} resources: {}",
                        resources.len(),
                        resources
                            .iter()
                            .map(|resource| format!(
                                "{} {}/{}",
                                resource.kind, resource.namespace, resource.name
                            ))
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                };
                Ok(summary)
            }
            Err(error) => {
                send_update(Update::ManifestResult(Err(error.to_string())));
                return Ok("".into());
            }
        },
        UiEvent::StreamLogs {
            namespace,
            pod,
            container,
            previous,
        } => {
            // Stream in the background: the command loop must stay free to
            // handle StopLogStream (and a container switch) while following.
            logs.shutdown().await;
            let backend = backend.clone();
            let tx = worker.updates.clone();
            logs.spawn(async move {
                stream_logs(
                    &backend,
                    tx,
                    &namespace,
                    &pod,
                    container.as_deref(),
                    previous,
                )
                .await;
            });
            return Ok("streaming logs".into());
        }
        UiEvent::ReadContainerFile {
            namespace,
            pod,
            container,
            path,
        } => {
            match backend
                .kube
                .read_container_file(&namespace, &pod, &container, &path)
                .await
            {
                Ok(content) => {
                    send_update(Update::ContainerFile(content));
                    return Ok("".into());
                }
                Err(error) => {
                    // A failed read must not trigger a cluster refresh: it
                    // would only hide the dialog the user is working in.
                    send_update(Update::ContainerFileError(error.to_string()));
                    return Ok("".into());
                }
            }
        }
        UiEvent::StopLogStream => {
            logs.shutdown().await;
            send_update(Update::LogStreamEnded);
            return Ok("stopped log stream".into());
        }
    };

    match result {
        Ok(message) => {
            if !message.is_empty() {
                tracing::info!("{message}");
                send_update(Update::ActionDone(message));
            }
            let _ = refresh.send(watch::Refresh::Mutation);
        }
        Err(error) => {
            tracing::warn!("command failed: {error}");
            send_update(Update::ActionFailed(error.to_string()));
        }
    }
    Ok("".into())
}

async fn stream_logs(
    backend: &Backend,
    tx: mpsc::Sender<Update>,
    namespace: &str,
    pod: &str,
    container: Option<&str>,
    previous: bool,
) {
    let send_update = |u| {
        let _ = tx.send(u);
    };
    let mut receiver = match backend
        .kube
        .stream_pod_logs(namespace, pod, container, previous)
        .await
    {
        Ok(receiver) => receiver,
        Err(error) => {
            send_update(Update::Error(format!("logs: {error}")));
            return;
        }
    };

    // Forward lines in batches so a busy log costs a few UI polls, not one each.
    let mut batch = Vec::with_capacity(64);
    while receiver.recv_many(&mut batch, 64).await > 0 {
        send_update(Update::LogLines(std::mem::take(&mut batch)));
    }
    send_update(Update::LogStreamEnded);
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::AsyncWriteExt;

    #[tokio::test]
    async fn switch_checks_target_and_leaves_kubeconfig_unchanged() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config");
        let yaml = format!(
            r#"
apiVersion: v1
kind: Config
current-context: dev
clusters:
- name: first
  cluster: {{server: 'http://127.0.0.1:1'}}
- name: second
  cluster: {{server: 'http://{address}'}}
contexts:
- name: dev
  context: {{cluster: first}}
- name: test
  context: {{cluster: second}}
"#
        );
        std::fs::write(&path, &yaml).unwrap();
        let mut config = AppConfig::default();
        config.kubernetes.kubeconfig_path = Some(path.clone());
        let initial = KubeClient::new(Some(path.clone())).await.unwrap();
        assert_eq!(initial.context.as_deref(), Some("dev"));
        assert_eq!(initial.contexts, ["dev", "test"]);
        assert!(connect(&config, "missing").await.is_err());
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = String::new();
            tokio::io::AsyncBufReadExt::read_line(
                &mut tokio::io::BufReader::new(&mut socket),
                &mut request,
            )
            .await
            .unwrap();
            assert!(request.starts_with("GET /version "));
            let body = r#"{"major":"1","minor":"35","gitVersion":"v1.35.0","gitCommit":"","gitTreeState":"","buildDate":"","goVersion":"","compiler":"","platform":""}"#;
            socket
                .write_all(
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
                        body.len()
                    )
                    .as_bytes(),
                )
                .await
                .unwrap();
        });
        let next = connect(&config, "test").await.unwrap();
        server.await.unwrap();
        assert_eq!(next.kube.server, address.to_string());
        assert_eq!(next.kube.context.as_deref(), Some("test"));
        assert_eq!(std::fs::read_to_string(path).unwrap(), yaml);
    }
}
