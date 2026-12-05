//! Deployment-related Kubernetes operations.

use k8s_openapi::api::apps::v1::Deployment;
use kube::{
    Api, ResourceExt,
    api::{DeleteParams, Patch, PatchParams},
};
use serde::{Deserialize, Serialize};
use tracing::instrument;

use super::KubeClient;
use crate::error::{Error, Result};

/// Summary of a Kubernetes Deployment.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeploymentSummary {
    pub name: String,
    pub namespace: String,
    pub replicas: i32,
    pub ready_replicas: i32,
    pub available_replicas: i32,
    pub updated_replicas: i32,
    pub strategy: String,
    pub image: String,
    pub age_secs: i64,
    pub conditions: Vec<DeploymentCondition>,
    pub labels: std::collections::BTreeMap<String, String>,
}

/// Deployment condition.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeploymentCondition {
    pub condition_type: String,
    pub status: String,
    pub reason: Option<String>,
    pub message: Option<String>,
}

impl KubeClient {
    /// List deployments in a namespace.
    #[instrument(skip(self))]
    pub async fn list_deployments(
        &self,
        namespace: Option<&str>,
    ) -> Result<Vec<DeploymentSummary>> {
        let items: Vec<Deployment> = match namespace {
            Some(ns) => {
                let api: Api<Deployment> = Api::namespaced(self.client().clone(), ns);
                api.list(&Default::default())
                    .await
                    .map_err(Error::from)?
                    .items
            }
            None => {
                let api: Api<Deployment> = Api::all(self.client().clone());
                api.list(&Default::default())
                    .await
                    .map_err(Error::from)?
                    .items
            }
        };

        Ok(items.into_iter().map(deployment_to_summary).collect())
    }

    /// Scale a deployment.
    #[instrument(skip(self))]
    pub async fn scale_deployment(&self, namespace: &str, name: &str, replicas: i32) -> Result<()> {
        let api: Api<Deployment> = Api::namespaced(self.client().clone(), namespace);
        let patch = serde_json::json!({
            "spec": { "replicas": replicas }
        });
        api.patch(name, &PatchParams::apply("kmy-rune"), &Patch::Merge(&patch))
            .await
            .map_err(Error::from)?;
        Ok(())
    }

    /// Delete a deployment.
    ///
    /// Its ReplicaSets and pods go with it, unless they carry the
    /// `orphan` propagation policy, so the confirmation says so.
    #[instrument(skip(self))]
    pub async fn delete_deployment(&self, namespace: &str, name: &str) -> Result<()> {
        let api: Api<Deployment> = Api::namespaced(self.client().clone(), namespace);
        api.delete(name, &DeleteParams::default())
            .await
            .map_err(Error::from)?;
        Ok(())
    }

    /// Restart a deployment by patching the pod template annotation.
    #[instrument(skip(self))]
    pub async fn restart_deployment(&self, namespace: &str, name: &str) -> Result<()> {
        let api: Api<Deployment> = Api::namespaced(self.client().clone(), namespace);
        let now = chrono::Utc::now().to_rfc3339();
        let patch = serde_json::json!({
            "spec": {
                "template": {
                    "metadata": {
                        "annotations": {
                            "kubectl.kubernetes.io/restartedAt": now
                        }
                    }
                }
            }
        });
        api.patch(name, &PatchParams::apply("kmy-rune"), &Patch::Merge(&patch))
            .await
            .map_err(Error::from)?;
        Ok(())
    }

    /// Apply a deployment manifest from YAML string.
    #[instrument(skip(self, yaml))]
    pub async fn apply_deployment(&self, namespace: &str, yaml: &str) -> Result<DeploymentSummary> {
        let deployment: Deployment =
            serde_yaml::from_str(yaml).map_err(|e| Error::InvalidResource(e.to_string()))?;
        let api: Api<Deployment> = Api::namespaced(self.client().clone(), namespace);
        let name = deployment.name_any();
        let result = api
            .patch(
                &name,
                &PatchParams::apply("kmy-rune").force(),
                &Patch::Apply(&deployment),
            )
            .await
            .map_err(Error::from)?;
        Ok(deployment_to_summary(result))
    }
}

fn deployment_to_summary(d: Deployment) -> DeploymentSummary {
    let name = d.name_any();
    let namespace = d.namespace().unwrap_or_default();
    let labels = d.labels().clone();

    let spec = d.spec.as_ref();
    let status = d.status.as_ref();

    let replicas = spec.and_then(|s| s.replicas).unwrap_or(0);
    let ready_replicas = status.and_then(|s| s.ready_replicas).unwrap_or(0);
    let available_replicas = status.and_then(|s| s.available_replicas).unwrap_or(0);
    let updated_replicas = status.and_then(|s| s.updated_replicas).unwrap_or(0);

    let strategy = spec
        .and_then(|s| s.strategy.as_ref())
        .and_then(|st| st.type_.as_deref())
        .unwrap_or("RollingUpdate")
        .to_string();

    // First container's image
    let image = spec
        .and_then(|s| s.template.spec.as_ref())
        .and_then(|ps| ps.containers.first())
        .and_then(|c| c.image.as_deref())
        .unwrap_or_default()
        .to_string();

    let conditions = status
        .and_then(|s| s.conditions.as_ref())
        .map(|conds| {
            conds
                .iter()
                .map(|c| DeploymentCondition {
                    condition_type: c.type_.clone(),
                    status: c.status.clone(),
                    reason: c.reason.clone(),
                    message: c.message.clone(),
                })
                .collect()
        })
        .unwrap_or_default();

    let age_secs = super::age_secs(&d);

    DeploymentSummary {
        name,
        namespace,
        replicas,
        ready_replicas,
        available_replicas,
        updated_replicas,
        strategy,
        image,
        age_secs,
        conditions,
        labels,
    }
}
