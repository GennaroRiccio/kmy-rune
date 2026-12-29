//! Node-related Kubernetes operations.

use k8s_openapi::api::core::v1::Node;
use kube::{Api, ResourceExt};
use serde::{Deserialize, Serialize};
use tracing::instrument;

use super::KubeClient;
use crate::error::{Error, Result};

/// Summary of a Kubernetes node.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NodeSummary {
    pub name: String,
    pub status: NodeStatus,
    pub roles: Vec<String>,
    pub version: String,
    pub os: String,
    pub arch: String,
    pub cpu_capacity: String,
    pub memory_capacity: String,
    pub pod_capacity: String,
    pub conditions: Vec<NodeCondition>,
    pub age_secs: i64,
    pub internal_ip: Option<String>,
    pub external_ip: Option<String>,
}

/// Node status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NodeStatus {
    Ready,
    NotReady,
    Unknown,
    SchedulingDisabled,
}

/// Full details for the node inspector.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NodeDetail {
    pub summary: NodeSummary,
    pub uid: Option<String>,
    pub allocatable: Vec<(String, String)>,
    pub taints: Vec<String>,
    pub labels: std::collections::BTreeMap<String, String>,
    pub annotations: std::collections::BTreeMap<String, String>,
    pub yaml: String,
}

/// Node condition.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NodeCondition {
    pub condition_type: String,
    pub status: String,
    pub reason: Option<String>,
    pub message: Option<String>,
}

impl KubeClient {
    /// List all nodes in the cluster.
    #[instrument(skip(self))]
    pub async fn list_nodes(&self) -> Result<Vec<NodeSummary>> {
        let api: Api<Node> = Api::all(self.client().clone());
        let nodes = api.list(&Default::default()).await.map_err(Error::from)?;

        let summaries = nodes.items.into_iter().map(node_to_summary).collect();

        Ok(summaries)
    }

    /// Fetch one node, including its manifest and scheduling details.
    #[instrument(skip(self))]
    pub async fn get_node_detail(&self, name: &str) -> Result<NodeDetail> {
        let api: Api<Node> = Api::all(self.client().clone());
        let mut node = api.get(name).await.map_err(Error::from)?;
        let summary = node_to_summary(node.clone());
        let uid = node.metadata.uid.clone();
        let mut allocatable = node
            .status
            .as_ref()
            .and_then(|s| s.allocatable.as_ref())
            .map(|a| {
                a.iter()
                    .map(|(k, v)| (k.clone(), v.0.clone()))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        allocatable.sort_by(|a, b| a.0.cmp(&b.0));
        let taints = node
            .spec
            .as_ref()
            .and_then(|s| s.taints.as_ref())
            .map(|ts| {
                ts.iter()
                    .map(|t| {
                        format!(
                            "{}={}:{}",
                            t.key,
                            t.value.clone().unwrap_or_default(),
                            t.effect
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        let labels = node.labels().clone();
        let annotations = node.annotations().clone();
        node.metadata.managed_fields = None;
        if let Some(a) = &mut node.metadata.annotations {
            a.remove("kubectl.kubernetes.io/last-applied-configuration");
        }
        let yaml =
            serde_yaml::to_string(&node).unwrap_or_else(|e| format!("# manifest unavailable: {e}"));
        Ok(NodeDetail {
            summary,
            uid,
            allocatable,
            taints,
            labels,
            annotations,
            yaml,
        })
    }

    /// Cordon a node (mark as unschedulable).
    #[instrument(skip(self))]
    pub async fn cordon_node(&self, name: &str) -> Result<()> {
        use kube::api::{Patch, PatchParams};
        let api: Api<Node> = Api::all(self.client().clone());
        let patch = serde_json::json!({
            "spec": { "unschedulable": true }
        });
        api.patch(name, &PatchParams::apply("kmy-rune"), &Patch::Merge(&patch))
            .await
            .map_err(Error::from)?;
        Ok(())
    }

    /// Uncordon a node.
    #[instrument(skip(self))]
    pub async fn uncordon_node(&self, name: &str) -> Result<()> {
        use kube::api::{Patch, PatchParams};
        let api: Api<Node> = Api::all(self.client().clone());
        let patch = serde_json::json!({
            "spec": { "unschedulable": false }
        });
        api.patch(name, &PatchParams::apply("kmy-rune"), &Patch::Merge(&patch))
            .await
            .map_err(Error::from)?;
        Ok(())
    }
}

pub(crate) fn node_to_summary(node: Node) -> NodeSummary {
    let name = node.name_any();

    let spec = node.spec.as_ref();
    let status_obj = node.status.as_ref();

    // Determine schedulability
    let unschedulable = spec.and_then(|s| s.unschedulable).unwrap_or(false);

    // Determine roles from labels
    let roles = node
        .labels()
        .keys()
        .filter_map(|k| {
            k.strip_prefix("node-role.kubernetes.io/")
                .map(str::to_string)
        })
        .collect::<Vec<_>>();

    // Extract version, os, arch from node info
    let node_info = status_obj.and_then(|s| s.node_info.as_ref());
    let version = node_info
        .map(|i| i.kubelet_version.clone())
        .unwrap_or_default();
    let os = node_info.map(|i| i.os_image.clone()).unwrap_or_default();
    let arch = node_info
        .map(|i| i.architecture.clone())
        .unwrap_or_default();

    // Capacities
    let capacity = status_obj.and_then(|s| s.capacity.as_ref());
    let cpu_capacity = capacity
        .and_then(|c| c.get("cpu"))
        .map(|q| q.0.clone())
        .unwrap_or_default();
    let memory_capacity = capacity
        .and_then(|c| c.get("memory"))
        .map(|q| q.0.clone())
        .unwrap_or_default();
    let pod_capacity = capacity
        .and_then(|c| c.get("pods"))
        .map(|q| q.0.clone())
        .unwrap_or_default();

    // Conditions
    let conditions = status_obj
        .and_then(|s| s.conditions.as_ref())
        .map(|conds| {
            conds
                .iter()
                .map(|c| NodeCondition {
                    condition_type: c.type_.clone(),
                    status: c.status.clone(),
                    reason: c.reason.clone(),
                    message: c.message.clone(),
                })
                .collect()
        })
        .unwrap_or_default();

    // Determine overall status
    let ready_condition = status_obj
        .and_then(|s| s.conditions.as_ref())
        .and_then(|conds| conds.iter().find(|c| c.type_ == "Ready"))
        .map(|c| c.status.as_str());

    let status = if unschedulable {
        NodeStatus::SchedulingDisabled
    } else {
        match ready_condition {
            Some("True") => NodeStatus::Ready,
            Some("False") => NodeStatus::NotReady,
            _ => NodeStatus::Unknown,
        }
    };

    // IPs
    let addresses = status_obj.and_then(|s| s.addresses.as_ref());
    let internal_ip = addresses
        .and_then(|a| a.iter().find(|addr| addr.type_ == "InternalIP"))
        .map(|a| a.address.clone());
    let external_ip = addresses
        .and_then(|a| a.iter().find(|addr| addr.type_ == "ExternalIP"))
        .map(|a| a.address.clone());

    // Age
    let age_secs = super::age_secs(&node);

    NodeSummary {
        name,
        status,
        roles,
        version,
        os,
        arch,
        cpu_capacity,
        memory_capacity,
        pod_capacity,
        conditions,
        age_secs,
        internal_ip,
        external_ip,
    }
}
