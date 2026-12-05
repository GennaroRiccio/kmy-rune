//! Bridge between Rune's single-threaded UI loop and the tokio worker.
//!
//! Rune calls `AppSpec::init` (a plain `fn`) and `AppSpec::poll` (a plain
//! `fn`), so the handles they need live in process-wide statics installed
//! once by [`install`] before the window opens.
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
    deployments::DeploymentSummary,
    events::EventSummary,
    gateway::{GatewaySummary, HttpRouteSummary},
    logs::LogLine,
    namespaces::NamespaceSummary,
    networking::{EndpointSummary, IngressSummary},
    networkpolicies::NetworkPolicySummary,
    nodes::NodeSummary,
    pods::{PodDetail, PodSummary},
    services::ServiceSummary,
    volumes::PvSummary,
    volumes::PvcSummary,
};
use crate::metrics::{MetricsCollector, MetricsSnapshot};

use super::state::UiEvent;
use crate::error::Error;

/// A batch of cluster data produced by the background worker.
#[derive(Debug)]
pub enum Update {
    Loading(bool),
    Error(String),
    Namespaces(Vec<NamespaceSummary>),
    Nodes(Vec<NodeSummary>),
    Pods(Vec<PodSummary>),
    Deployments(Vec<DeploymentSummary>),
    Services(Vec<ServiceSummary>),
    Ingresses(Vec<IngressSummary>),
    Endpoints(Vec<EndpointSummary>),
    NetworkPolicies(Vec<NetworkPolicySummary>),
    /// Whether the Gateway API CRDs are installed on the cluster.
    GatewayApiSupported(bool),
    Gateways(Vec<GatewaySummary>),
    HttpRoutes(Vec<HttpRouteSummary>),
    Volumes {
        pvs: Vec<PvSummary>,
        pvcs: Vec<PvcSummary>,
    },
    Events(Vec<EventSummary>),
    Alerts(Vec<Alert>),
    Metrics(MetricsSnapshot),
    /// Describe data and manifest for the pod detail panel.
    PodDetail(Box<PodDetail>),
    /// That fetch failed (deleted pod, permissions, …).
    PodDetailFailed(String),
    /// A manifest failed to apply; carries the text so the editor can reopen.
    ManifestError {
        namespace: String,
        yaml: String,
        message: String,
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

static BACKEND: OnceLock<Backend> = OnceLock::new();
static UPDATES_TX: OnceLock<mpsc::Sender<Update>> = OnceLock::new();
static UPDATES_RX: OnceLock<Mutex<Option<mpsc::Receiver<Update>>>> = OnceLock::new();
static COMMANDS_TX: OnceLock<tokio_mpsc::UnboundedSender<UiEvent>> = OnceLock::new();
/// Dropping this sender cancels the running log stream.
static LOG_STREAM_CANCEL: OnceLock<tokio::sync::Mutex<Option<tokio::sync::oneshot::Sender<()>>>> =
    OnceLock::new();
/// Gateway API discovery: 0 = unknown, 1 = installed, 2 = absent.
///
/// Once the CRDs are known to be missing the API is not queried again, so a
/// cluster without them costs nothing on every refresh.
static GATEWAY_API: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// Handles installed before the window opens.
pub fn backend() -> &'static Backend {
    BACKEND.get().expect("ui bridge installed before run()")
}

/// Sender used by UI handlers to queue a Kubernetes command.
pub fn command_sender() -> tokio_mpsc::UnboundedSender<UiEvent> {
    COMMANDS_TX
        .get()
        .expect("ui bridge installed before run()")
        .clone()
}

/// Take the single receiver that the UI state owns.
pub fn take_update_receiver() -> mpsc::Receiver<Update> {
    UPDATES_RX
        .get()
        .expect("ui bridge installed before run()")
        .lock()
        .expect("update receiver lock poisoned")
        .take()
        .expect("update receiver taken twice")
}

fn send_update(update: Update) {
    if let Some(tx) = UPDATES_TX.get() {
        // A dropped receiver means the window closed; nothing left to do.
        let _ = tx.send(update);
    }
}

fn stream_cancel_slot() -> &'static tokio::sync::Mutex<Option<tokio::sync::oneshot::Sender<()>>> {
    LOG_STREAM_CANCEL.get_or_init(|| tokio::sync::Mutex::new(None))
}

/// Stop the current log stream, if any.
async fn cancel_log_stream() {
    let mut slot = stream_cancel_slot().lock().await;
    // Dropping the sender wakes the `select!` inside `stream_logs`.
    let _ = slot.take();
}

/// Install the bridge and start the refresh worker on `handle`.
///
/// The receiver the UI state drains is taken later with
/// [`take_update_receiver`] from `AppSpec::init`. Panics if called twice.
pub fn install(backend: Backend, handle: &tokio::runtime::Handle) {
    let (updates_tx, updates_rx) = mpsc::channel();
    let (commands_tx, commands_rx) = tokio_mpsc::unbounded_channel();

    UPDATES_TX
        .set(updates_tx)
        .unwrap_or_else(|_| panic!("ui bridge installed twice"));
    UPDATES_RX
        .set(Mutex::new(Some(updates_rx)))
        .unwrap_or_else(|_| panic!("ui bridge installed twice"));
    COMMANDS_TX
        .set(commands_tx)
        .unwrap_or_else(|_| panic!("ui bridge installed twice"));
    BACKEND
        .set(backend)
        .unwrap_or_else(|_| panic!("ui bridge installed twice"));

    spawn_worker(handle, commands_rx);
}

fn spawn_worker(
    handle: &tokio::runtime::Handle,
    mut commands: tokio_mpsc::UnboundedReceiver<UiEvent>,
) {
    handle.spawn(async move {
        refresh_all().await;

        let refresh = backend().config.ui.refresh_interval_secs.max(5);
        let mut ticker = tokio::time::interval(Duration::from_secs(refresh));
        ticker.set_missed_tick_behavior(MissedTickBehavior::Delay);

        loop {
            tokio::select! {
                _ = ticker.tick() => refresh_all().await,
                command = commands.recv() => match command {
                    Some(command) => { let _ = handle_command(command).await; },
                    None => break,
                },
            }
        }
    });
}

/// Fetch every resource list and push the results to the UI.
pub async fn refresh_all() {
    let backend = backend();
    let kube = backend.kube.clone();

    send_update(Update::Loading(true));

    match kube.list_namespace_summaries().await {
        Ok(namespaces) => send_update(Update::Namespaces(namespaces)),
        Err(error) => send_update(Update::Error(format!("namespaces: {error}"))),
    }
    match kube.list_nodes().await {
        Ok(nodes) => send_update(Update::Nodes(nodes)),
        Err(error) => send_update(Update::Error(format!("nodes: {error}"))),
    }
    match kube.list_pods(None, None).await {
        Ok(pods) => send_update(Update::Pods(pods)),
        Err(error) => send_update(Update::Error(format!("pods: {error}"))),
    }
    match kube.list_deployments(None).await {
        Ok(deployments) => send_update(Update::Deployments(deployments)),
        Err(error) => send_update(Update::Error(format!("deployments: {error}"))),
    }
    match kube.list_services(None).await {
        Ok(services) => send_update(Update::Services(services)),
        Err(error) => send_update(Update::Error(format!("services: {error}"))),
    }
    match kube.list_ingresses().await {
        Ok(ingresses) => send_update(Update::Ingresses(ingresses)),
        Err(error) => send_update(Update::Error(format!("ingresses: {error}"))),
    }
    // EndpointSlices may be forbidden by a read-only role; a missing list only
    // hides the diagnostics, so keep the error out of the banner.
    match kube.list_endpoints().await {
        Ok(endpoints) => send_update(Update::Endpoints(endpoints)),
        Err(error) => tracing::warn!("endpoints: {error}"),
    }
    match kube.list_network_policies().await {
        Ok(policies) => send_update(Update::NetworkPolicies(policies)),
        Err(error) => send_update(Update::Error(format!("network policies: {error}"))),
    }
    refresh_gateway_api().await;
    let pvs = kube.list_persistent_volumes().await;
    let pvcs = kube.list_pvcs(None).await;
    match (pvs, pvcs) {
        (Ok(pvs), Ok(pvcs)) => send_update(Update::Volumes { pvs, pvcs }),
        (Err(error), _) => send_update(Update::Error(format!("volumes: {error}"))),
        (_, Err(error)) => send_update(Update::Error(format!("claims: {error}"))),
    }
    match kube.list_events(None).await {
        Ok(events) => send_update(Update::Events(events)),
        Err(error) => send_update(Update::Error(format!("events: {error}"))),
    }

    backend.metrics.scrape_nodes().await;
    // Scrape every namespace so the metrics view is cluster-wide, not just the
    // configured default namespace.
    backend.metrics.scrape_pods(None).await;
    send_update(Update::Metrics(backend.metrics.snapshot().await));

    evaluate_alerts().await;
    send_update(Update::Loading(false));
}

/// Load Gateway API resources when the CRDs are installed.
///
/// The API is optional: a 404 means the cluster has no Gateway API and the UI
/// simply hides the tabs. Once that is known, later refreshes skip the call.
async fn refresh_gateway_api() {
    use std::sync::atomic::Ordering;

    if GATEWAY_API.load(Ordering::Relaxed) == 2 {
        return;
    }
    let kube = backend().kube.clone();
    match kube.list_gateways().await {
        Ok(Some(gateways)) => {
            GATEWAY_API.store(1, Ordering::Relaxed);
            send_update(Update::GatewayApiSupported(true));
            send_update(Update::Gateways(gateways));
            match kube.list_http_routes().await {
                Ok(Some(routes)) => send_update(Update::HttpRoutes(routes)),
                Ok(None) => send_update(Update::HttpRoutes(Vec::new())),
                Err(error) => tracing::warn!("http routes: {error}"),
            }
        }
        Ok(None) => {
            GATEWAY_API.store(2, Ordering::Relaxed);
            send_update(Update::GatewayApiSupported(false));
        }
        // Forbidden is not "absent": a later refresh with better credentials
        // may succeed, so the discovery stays open and only a warning is logged.
        Err(error) => tracing::warn!("gateways: {error}"),
    }
}

async fn evaluate_alerts() {
    let backend = backend();
    if !backend.config.alerting.enabled {
        return;
    }

    let pods = backend.kube.list_pods(None, None).await.unwrap_or_default();
    let nodes = backend.kube.list_nodes().await.unwrap_or_default();
    let deployments = backend
        .kube
        .list_deployments(None)
        .await
        .unwrap_or_default();

    backend.alerts.evaluate(&pods, &nodes, &deployments).await;
    send_update(Update::Alerts(backend.alerts.active_alerts().await));
}

async fn handle_command(command: UiEvent) -> Result<String, Error> {
    let backend = backend();
    let result = match command {
        UiEvent::RefreshAll => {
            refresh_all().await;
            Ok("refreshed".into())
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
        UiEvent::LoadPodDetail { namespace, name } => {
            match backend.kube.get_pod_detail(&namespace, &name).await {
                Ok(detail) => send_update(Update::PodDetail(Box::new(detail))),
                Err(error) => send_update(Update::PodDetailFailed(error.to_string())),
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
        UiEvent::ApplyManifest { namespace, yaml } => {
            match backend.kube.apply_deployment(&namespace, &yaml).await {
                Ok(_) => Ok(format!("applied manifest in {namespace}")),
                Err(error) => {
                    // Hand the manifest back so the editor reopens with the
                    // error inline instead of losing the user's text.
                    tracing::warn!("apply failed in {namespace}: {error}");
                    send_update(Update::ManifestError {
                        namespace,
                        yaml,
                        message: error.to_string(),
                    });
                    return Ok("".into());
                }
            }
        }
        UiEvent::StreamLogs {
            namespace,
            pod,
            container,
            previous,
        } => {
            // Stream in the background: the command loop must stay free to
            // handle StopLogStream (and a container switch) while following.
            tokio::spawn(async move {
                stream_logs(&namespace, &pod, container.as_deref(), previous).await;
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
            cancel_log_stream().await;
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
            refresh_all().await;
        }
        Err(error) => {
            tracing::warn!("command failed: {error}");
            send_update(Update::ActionFailed(error.to_string()));
        }
    }
    Ok("".into())
}

async fn stream_logs(namespace: &str, pod: &str, container: Option<&str>, previous: bool) {
    let backend = backend();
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

    // Starting a stream replaces the sender, which cancels any previous one.
    let (cancel_tx, mut cancel_rx) = tokio::sync::oneshot::channel::<()>();
    *stream_cancel_slot().lock().await = Some(cancel_tx);

    // Forward lines in batches so a busy log costs a few UI polls, not one each.
    let mut batch = Vec::with_capacity(64);
    let mut cancelled = false;
    loop {
        tokio::select! {
            _ = &mut cancel_rx => {
                cancelled = true;
                break;
            }
            line = receiver.recv() => match line {
                Some(line) => {
                    batch.push(line);
                    if batch.len() >= 64 {
                        send_update(Update::LogLines(std::mem::take(&mut batch)));
                    }
                }
                None => break,
            },
        }
    }
    if cancelled {
        // Stop announces the end itself; a replacement stream keeps the UI
        // in the streaming state.
        return;
    }
    if !batch.is_empty() {
        send_update(Update::LogLines(batch));
    }
    send_update(Update::LogStreamEnded);
}
