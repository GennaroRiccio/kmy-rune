//! Pod-related Kubernetes operations.

use k8s_openapi::api::core::v1::Pod;
use kube::{
    Api, ResourceExt,
    api::{DeleteParams, ListParams},
};
use serde::{Deserialize, Serialize};
use tracing::instrument;

use super::KubeClient;
use crate::error::{Error, Result};

/// Summary of a Kubernetes pod.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PodSummary {
    pub name: String,
    pub namespace: String,
    pub status: PodPhase,
    pub node: Option<String>,
    pub ip: Option<String>,
    pub restarts: i32,
    pub ready: String,
    pub containers: Vec<ContainerSummary>,
    /// Init containers, in spec order. Empty for most pods.
    pub init_containers: Vec<ContainerSummary>,
    pub age_secs: i64,
    pub labels: std::collections::BTreeMap<String, String>,
}

/// Pod phase.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub enum PodPhase {
    Pending,
    Running,
    Succeeded,
    Failed,
    Unknown,
    Terminating,
    CrashLoopBackOff,
    ImagePullBackOff,
    Error,
    Completed,
    Other(String),
}

impl std::fmt::Display for PodPhase {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PodPhase::Other(s) => write!(f, "{s}"),
            _ => write!(f, "{self:?}"),
        }
    }
}

/// Container summary.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContainerSummary {
    pub name: String,
    pub image: String,
    pub ready: bool,
    pub restarts: i32,
    pub state: ContainerState,
    pub cpu_request: Option<String>,
    pub memory_request: Option<String>,
    pub cpu_limit: Option<String>,
    pub memory_limit: Option<String>,
}

/// Container state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ContainerState {
    Running,
    Waiting {
        reason: Option<String>,
    },
    Terminated {
        exit_code: i32,
        reason: Option<String>,
    },
    Unknown,
}

/// Full detail for a single pod, shown in the Pods detail panel.
///
/// `yaml` is the object as the API server returned it, minus the fields
/// `kubectl get -o yaml` also hides (`managedFields` and the last-applied
/// annotation), which would otherwise bury the interesting parts.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PodDetail {
    pub namespace: String,
    pub name: String,
    pub uid: String,
    pub phase: PodPhase,
    pub age_secs: i64,
    pub node: Option<String>,
    pub pod_ip: Option<String>,
    pub host_ip: Option<String>,
    pub qos_class: Option<String>,
    pub service_account: Option<String>,
    pub priority_class: Option<String>,
    pub start_time: Option<String>,
    /// Controlling object, as `Kind/name` (usually a ReplicaSet).
    pub owner: Option<String>,
    pub conditions: Vec<PodConditionSummary>,
    pub containers: Vec<PodContainerDetail>,
    pub init_containers: Vec<PodContainerDetail>,
    /// Volumes, as `name (kind)`.
    pub volumes: Vec<String>,
    pub labels: std::collections::BTreeMap<String, String>,
    pub annotations: std::collections::BTreeMap<String, String>,
    pub yaml: String,
}

/// One entry of `status.conditions`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PodConditionSummary {
    pub condition_type: String,
    pub status: String,
    pub reason: Option<String>,
    pub message: Option<String>,
}

/// A container as `kubectl describe pod` presents it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PodContainerDetail {
    pub name: String,
    pub image: String,
    pub ready: bool,
    pub restarts: i32,
    /// `Running`, `Waiting: CrashLoopBackOff`, `Completed (exit 0)`, …
    pub state: String,
    /// `name 8080/TCP` entries.
    pub ports: Vec<String>,
    /// `cpu 100m, memory 128Mi`.
    pub requests: Option<String>,
    pub limits: Option<String>,
    /// `data → /data (ro)` entries.
    pub mounts: Vec<String>,
    pub env_count: usize,
    /// Command and args joined, when the image does not use its default.
    pub command: Option<String>,
}

impl KubeClient {
    /// List pods, optionally filtered by namespace and label selector.
    #[instrument(skip(self))]
    pub async fn list_pods(
        &self,
        namespace: Option<&str>,
        label_selector: Option<&str>,
    ) -> Result<Vec<PodSummary>> {
        let mut lp = ListParams::default();
        if let Some(sel) = label_selector {
            lp = lp.labels(sel);
        }

        let pods: Vec<Pod> = match namespace {
            Some(ns) => {
                let api: Api<Pod> = Api::namespaced(self.client().clone(), ns);
                api.list(&lp).await.map_err(Error::from)?.items
            }
            None => {
                let api: Api<Pod> = Api::all(self.client().clone());
                api.list(&lp).await.map_err(Error::from)?.items
            }
        };

        Ok(pods.into_iter().map(pod_to_summary).collect())
    }

    /// Delete (force-terminate) a pod.
    #[instrument(skip(self))]
    pub async fn delete_pod(&self, namespace: &str, name: &str) -> Result<()> {
        let api: Api<Pod> = Api::namespaced(self.client().clone(), namespace);
        api.delete(name, &DeleteParams::default())
            .await
            .map_err(Error::from)?;
        Ok(())
    }

    /// Get detailed info for a single pod.
    #[instrument(skip(self))]
    pub async fn get_pod(&self, namespace: &str, name: &str) -> Result<PodSummary> {
        let api: Api<Pod> = Api::namespaced(self.client().clone(), namespace);
        let pod = api.get(name).await.map_err(Error::from)?;
        Ok(pod_to_summary(pod))
    }

    /// Fetch everything the pod detail panel shows, manifest included.
    #[instrument(skip(self))]
    pub async fn get_pod_detail(&self, namespace: &str, name: &str) -> Result<PodDetail> {
        let api: Api<Pod> = Api::namespaced(self.client().clone(), namespace);
        let pod = api.get(name).await.map_err(Error::from)?;
        Ok(pod_to_detail(pod))
    }
}

pub(crate) fn pod_to_summary(pod: Pod) -> PodSummary {
    let name = pod.name_any();
    let namespace = pod.namespace().unwrap_or_default();
    let labels = pod.labels().clone();

    let spec = pod.spec.as_ref();
    let status = pod.status.as_ref();

    let node = spec.and_then(|s| s.node_name.clone());
    let ip = status.and_then(|s| s.pod_ip.clone());

    // Determine terminating state
    let is_terminating = pod.metadata.deletion_timestamp.is_some();

    // Containers: statuses are keyed by name, specs carry the desired set.
    let statuses = status
        .and_then(|s| s.container_statuses.as_ref())
        .map(|v| v.as_slice())
        .unwrap_or(&[]);
    let init_statuses = status
        .and_then(|s| s.init_container_statuses.as_ref())
        .map(|v| v.as_slice())
        .unwrap_or(&[]);

    let container_specs = spec.map(|s| s.containers.as_slice()).unwrap_or(&[]);
    let init_specs = spec
        .and_then(|s| s.init_containers.as_deref())
        .unwrap_or(&[]);

    let (containers, total_restarts, ready_count) = summarize_containers(container_specs, statuses);
    // Init containers run to completion and never count towards readiness.
    let (init_containers, _, _) = summarize_containers(init_specs, init_statuses);

    let total = container_specs.len();
    let ready = format!("{ready_count}/{total}");

    // Phase
    let phase_str = status.and_then(|s| s.phase.as_deref()).unwrap_or("Unknown");

    let phase = if is_terminating {
        PodPhase::Terminating
    } else {
        // Check container states for more specific status
        let waiting_reason = containers
            .iter()
            .filter_map(|c| {
                if let ContainerState::Waiting { reason: Some(r) } = &c.state {
                    Some(r.as_str())
                } else {
                    None
                }
            })
            .next();

        match waiting_reason {
            Some("CrashLoopBackOff") => PodPhase::CrashLoopBackOff,
            Some("ImagePullBackOff") | Some("ErrImagePull") => PodPhase::ImagePullBackOff,
            _ => match phase_str {
                "Pending" => PodPhase::Pending,
                "Running" => PodPhase::Running,
                "Succeeded" => PodPhase::Succeeded,
                "Failed" => PodPhase::Failed,
                "Completed" => PodPhase::Completed,
                other => PodPhase::Other(other.to_string()),
            },
        }
    };

    let age_secs = super::age_secs(&pod);

    PodSummary {
        name,
        namespace,
        status: phase,
        node,
        ip,
        restarts: total_restarts,
        ready,
        containers,
        init_containers,
        age_secs,
        labels,
    }
}

/// Build summaries for a container list, summing restarts and ready count.
fn summarize_containers(
    specs: &[k8s_openapi::api::core::v1::Container],
    statuses: &[k8s_openapi::api::core::v1::ContainerStatus],
) -> (Vec<ContainerSummary>, i32, usize) {
    let mut total_restarts = 0i32;
    let mut ready_count = 0usize;

    let summaries = specs
        .iter()
        .map(|cs| {
            let cs_status = statuses.iter().find(|s| s.name == cs.name);
            let restarts = cs_status.map(|s| s.restart_count).unwrap_or(0);
            total_restarts += restarts;
            let ready = cs_status.map(|s| s.ready).unwrap_or(false);
            if ready {
                ready_count += 1;
            }

            let state = cs_status
                .and_then(|s| s.state.as_ref())
                .map(|st| {
                    if st.running.is_some() {
                        ContainerState::Running
                    } else if let Some(w) = &st.waiting {
                        ContainerState::Waiting {
                            reason: w.reason.clone(),
                        }
                    } else if let Some(t) = &st.terminated {
                        ContainerState::Terminated {
                            exit_code: t.exit_code,
                            reason: t.reason.clone(),
                        }
                    } else {
                        ContainerState::Unknown
                    }
                })
                .unwrap_or(ContainerState::Unknown);

            let resources = cs.resources.as_ref();
            let cpu_request = resources
                .and_then(|r| r.requests.as_ref())
                .and_then(|r| r.get("cpu"))
                .map(|q| q.0.clone());
            let memory_request = resources
                .and_then(|r| r.requests.as_ref())
                .and_then(|r| r.get("memory"))
                .map(|q| q.0.clone());
            let cpu_limit = resources
                .and_then(|r| r.limits.as_ref())
                .and_then(|r| r.get("cpu"))
                .map(|q| q.0.clone());
            let memory_limit = resources
                .and_then(|r| r.limits.as_ref())
                .and_then(|r| r.get("memory"))
                .map(|q| q.0.clone());

            ContainerSummary {
                name: cs.name.clone(),
                image: cs.image.clone().unwrap_or_default(),
                ready,
                restarts,
                state,
                cpu_request,
                memory_request,
                cpu_limit,
                memory_limit,
            }
        })
        .collect();

    (summaries, total_restarts, ready_count)
}

/// Build the detail panel payload from a pod object.
fn pod_to_detail(mut pod: Pod) -> PodDetail {
    let name = pod.name_any();
    let namespace = pod.namespace().unwrap_or_default();
    let uid = pod.metadata.uid.clone().unwrap_or_default();
    let labels = pod.labels().clone();

    // kubectl hides both of these too: managedFields is bookkeeping noise and
    // the last-applied copy duplicates the whole manifest inside an annotation.
    let mut annotations = pod.annotations().clone();
    annotations.remove("kubectl.kubernetes.io/last-applied-configuration");
    pod.metadata.managed_fields = None;
    pod.metadata.annotations = (!annotations.is_empty()).then(|| annotations.clone());

    let yaml = serde_yaml::to_string(&pod)
        .unwrap_or_else(|error| format!("# manifest unavailable: {error}"));

    let spec = pod.spec.as_ref();
    let status = pod.status.as_ref();

    let statuses = status
        .and_then(|s| s.container_statuses.as_ref())
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let init_statuses = status
        .and_then(|s| s.init_container_statuses.as_ref())
        .map(Vec::as_slice)
        .unwrap_or(&[]);

    let containers = spec
        .map(|s| {
            s.containers
                .iter()
                .map(|c| container_detail(c, statuses.iter().find(|st| st.name == c.name)))
                .collect()
        })
        .unwrap_or_default();
    let init_containers = spec
        .and_then(|s| s.init_containers.as_ref())
        .map(|specs| {
            specs
                .iter()
                .map(|c| container_detail(c, init_statuses.iter().find(|st| st.name == c.name)))
                .collect()
        })
        .unwrap_or_default();

    let conditions = status
        .and_then(|s| s.conditions.as_ref())
        .map(|conditions| {
            conditions
                .iter()
                .map(|c| PodConditionSummary {
                    condition_type: c.type_.clone(),
                    status: c.status.clone(),
                    reason: c.reason.clone(),
                    message: c.message.clone(),
                })
                .collect()
        })
        .unwrap_or_default();

    let volumes = spec
        .and_then(|s| s.volumes.as_ref())
        .map(|volumes| {
            volumes
                .iter()
                .map(|v| format!("{} ({})", v.name, volume_kind(v)))
                .collect()
        })
        .unwrap_or_default();

    PodDetail {
        namespace,
        name,
        uid,
        phase: phase_of(&pod),
        age_secs: super::age_secs(&pod),
        node: spec.and_then(|s| s.node_name.clone()),
        pod_ip: status.and_then(|s| s.pod_ip.clone()),
        host_ip: status.and_then(|s| s.host_ip.clone()),
        qos_class: status.and_then(|s| s.qos_class.clone()),
        service_account: spec.and_then(|s| s.service_account_name.clone()),
        priority_class: spec.and_then(|s| s.priority_class_name.clone()),
        start_time: status
            .and_then(|s| s.start_time.as_ref())
            // k8s 0.29 carries a jiff timestamp; RFC 3339 reads fine here.
            .map(|time| time.0.to_string()),
        owner: pod
            .metadata
            .owner_references
            .as_ref()
            .and_then(|owners| owners.first())
            .map(|owner| format!("{}/{}", owner.kind, owner.name)),
        conditions,
        containers,
        init_containers,
        volumes,
        labels,
        annotations,
        yaml,
    }
}

/// Phase with the same precedence the pod table uses.
fn phase_of(pod: &Pod) -> PodPhase {
    if pod.metadata.deletion_timestamp.is_some() {
        return PodPhase::Terminating;
    }
    let status = pod.status.as_ref();
    let waiting = status
        .and_then(|s| s.container_statuses.as_ref())
        .and_then(|statuses| {
            statuses.iter().find_map(|status| {
                status
                    .state
                    .as_ref()
                    .and_then(|state| state.waiting.as_ref())
                    .and_then(|waiting| waiting.reason.clone())
            })
        });

    match waiting.as_deref() {
        Some("CrashLoopBackOff") => PodPhase::CrashLoopBackOff,
        Some("ImagePullBackOff") | Some("ErrImagePull") => PodPhase::ImagePullBackOff,
        _ => match status.and_then(|s| s.phase.as_deref()).unwrap_or("Unknown") {
            "Pending" => PodPhase::Pending,
            "Running" => PodPhase::Running,
            "Succeeded" => PodPhase::Succeeded,
            "Failed" => PodPhase::Failed,
            other => PodPhase::Other(other.to_string()),
        },
    }
}

fn container_detail(
    container: &k8s_openapi::api::core::v1::Container,
    status: Option<&k8s_openapi::api::core::v1::ContainerStatus>,
) -> PodContainerDetail {
    let state = match status.and_then(|s| s.state.as_ref()) {
        Some(state) => {
            if state.running.is_some() {
                "Running".to_string()
            } else if let Some(waiting) = &state.waiting {
                match (&waiting.reason, &waiting.message) {
                    (Some(reason), _) => format!("Waiting: {reason}"),
                    (None, Some(message)) => format!("Waiting: {message}"),
                    _ => "Waiting".to_string(),
                }
            } else if let Some(terminated) = &state.terminated {
                let reason = terminated.reason.clone().unwrap_or_default();
                if reason.is_empty() {
                    format!("Terminated (exit {})", terminated.exit_code)
                } else {
                    format!("{reason} (exit {})", terminated.exit_code)
                }
            } else {
                "Unknown".to_string()
            }
        }
        None => "Not started".to_string(),
    };

    let ports = container
        .ports
        .as_ref()
        .map(|ports| {
            ports
                .iter()
                .map(|port| {
                    let protocol = port.protocol.clone().unwrap_or_else(|| "TCP".to_string());
                    match &port.name {
                        Some(name) => format!("{name} {}/{protocol}", port.container_port),
                        None => format!("{}/{protocol}", port.container_port),
                    }
                })
                .collect()
        })
        .unwrap_or_default();

    let resources = container.resources.as_ref();
    let requests = resource_list(resources.and_then(|r| r.requests.as_ref()));
    let limits = resource_list(resources.and_then(|r| r.limits.as_ref()));

    let mounts = container
        .volume_mounts
        .as_ref()
        .map(|mounts| {
            mounts
                .iter()
                .map(|mount| {
                    let read_only = if mount.read_only.unwrap_or(false) {
                        " (ro)"
                    } else {
                        ""
                    };
                    format!("{} → {}{read_only}", mount.name, mount.mount_path)
                })
                .collect()
        })
        .unwrap_or_default();

    let mut command = container.command.clone().unwrap_or_default();
    command.extend(container.args.clone().unwrap_or_default());

    PodContainerDetail {
        name: container.name.clone(),
        image: container.image.clone().unwrap_or_default(),
        ready: status.map(|s| s.ready).unwrap_or(false),
        restarts: status.map(|s| s.restart_count).unwrap_or(0),
        state,
        ports,
        requests,
        limits,
        mounts,
        env_count: container.env.as_ref().map_or(0, Vec::len),
        command: (!command.is_empty()).then(|| command.join(" ")),
    }
}

fn resource_list(
    resources: Option<
        &std::collections::BTreeMap<
            String,
            k8s_openapi::apimachinery::pkg::api::resource::Quantity,
        >,
    >,
) -> Option<String> {
    let resources = resources?;
    if resources.is_empty() {
        return None;
    }
    Some(
        resources
            .iter()
            .map(|(resource, quantity)| format!("{resource} {}", quantity.0))
            .collect::<Vec<_>>()
            .join(", "),
    )
}

/// Human name for the source behind a volume.
fn volume_kind(volume: &k8s_openapi::api::core::v1::Volume) -> &'static str {
    if volume.config_map.is_some() {
        "ConfigMap"
    } else if volume.secret.is_some() {
        "Secret"
    } else if volume.empty_dir.is_some() {
        "EmptyDir"
    } else if volume.persistent_volume_claim.is_some() {
        "PersistentVolumeClaim"
    } else if volume.host_path.is_some() {
        "HostPath"
    } else if volume.projected.is_some() {
        "Projected"
    } else if volume.downward_api.is_some() {
        "DownwardAPI"
    } else if volume.nfs.is_some() {
        "NFS"
    } else if volume.csi.is_some() {
        "CSI"
    } else if volume.ephemeral.is_some() {
        "Ephemeral"
    } else {
        "volume"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pod_json() -> serde_json::Value {
        serde_json::json!({
            "apiVersion": "v1",
            "kind": "Pod",
            "metadata": {
                "name": "web-7c9f-abcde",
                "namespace": "prod",
                "uid": "uid-1",
                "creationTimestamp": "2026-01-01T00:00:00Z",
                "managedFields": [{ "manager": "kubelet" }],
                "annotations": {
                    "kubectl.kubernetes.io/last-applied-configuration": "{\"kind\":\"Pod\"}",
                    "team": "shop"
                },
                "labels": { "app": "web" },
                "ownerReferences": [{
                    "apiVersion": "apps/v1",
                    "kind": "ReplicaSet",
                    "name": "web-7c9f",
                    "uid": "rs-1"
                }]
            },
            "spec": {
                "nodeName": "node-1",
                "serviceAccountName": "default",
                "containers": [{
                    "name": "web",
                    "image": "nginx:1.27",
                    "ports": [{ "name": "http", "containerPort": 8080, "protocol": "TCP" }],
                    "resources": {
                        "requests": { "cpu": "100m", "memory": "128Mi" },
                        "limits": { "memory": "256Mi" }
                    },
                    "volumeMounts": [{ "name": "data", "mountPath": "/data" }]
                }],
                "volumes": [{ "name": "data", "emptyDir": {} }]
            },
            "status": {
                "phase": "Running",
                "podIP": "10.0.0.7",
                "hostIP": "192.168.1.10",
                "qosClass": "Burstable",
                "startTime": "2026-01-01T00:00:05Z",
                "conditions": [{ "type": "Ready", "status": "True" }],
                "containerStatuses": [{
                    "name": "web",
                    "image": "nginx:1.27",
                    "imageID": "",
                    "ready": true,
                    "restartCount": 2,
                    "state": { "running": { "startedAt": "2026-01-01T00:00:06Z" } }
                }]
            }
        })
    }

    #[test]
    fn pod_detail_describes_the_pod_and_hides_bookkeeping() {
        let pod: Pod = serde_json::from_value(pod_json()).unwrap();
        let detail = pod_to_detail(pod);

        assert_eq!(detail.owner.as_deref(), Some("ReplicaSet/web-7c9f"));
        assert_eq!(detail.qos_class.as_deref(), Some("Burstable"));
        assert_eq!(detail.phase, PodPhase::Running);
        assert_eq!(detail.volumes, vec!["data (EmptyDir)"]);

        let container = &detail.containers[0];
        assert_eq!(container.ports, vec!["http 8080/TCP"]);
        assert_eq!(container.restarts, 2);
        assert_eq!(
            container.requests.as_deref(),
            Some("cpu 100m, memory 128Mi")
        );
        assert_eq!(container.limits.as_deref(), Some("memory 256Mi"));
        assert_eq!(container.mounts, vec!["data → /data"]);

        assert!(detail.yaml.contains("kind: Pod"));
        assert!(detail.yaml.contains("team: shop"));
        // kubectl hides these too.
        assert!(!detail.yaml.contains("managedFields"));
        assert!(!detail.yaml.contains("last-applied-configuration"));
    }
}
