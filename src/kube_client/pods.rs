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
}

fn pod_to_summary(pod: Pod) -> PodSummary {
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
