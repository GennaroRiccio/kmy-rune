//! Deployment-related Kubernetes operations.

use k8s_openapi::api::apps::v1::{Deployment, ReplicaSet};
use k8s_openapi::api::core::v1::Pod;
use kube::{
    Api, ResourceExt,
    api::{DeleteParams, Patch, PatchParams},
};
use serde::{Deserialize, Serialize};
use tracing::instrument;

use super::KubeClient;
use super::pods::{PodSummary, pod_to_summary};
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

impl DeploymentSummary {
    pub fn rollout_stalled(&self) -> bool {
        self.conditions.iter().any(|condition| {
            condition.condition_type == "Progressing"
                && condition.status == "False"
                && condition.reason.as_deref() == Some("ProgressDeadlineExceeded")
        })
    }
}

#[derive(Debug)]
pub struct DeploymentDetail {
    pub summary: DeploymentSummary,
    pub uid: Option<String>,
    pub waiting_for_controller: bool,
    pub paused: bool,
    pub current_replicas: i32,
    pub yaml: String,
    pub pods: Result<Vec<PodSummary>>,
}

impl KubeClient {
    /// Fetch the live Deployment and resolve its Pods by controller UID.
    pub(crate) async fn get_deployment_detail(
        &self,
        namespace: &str,
        name: &str,
    ) -> Result<DeploymentDetail> {
        let api: Api<Deployment> = Api::namespaced(self.client().clone(), namespace);
        let mut deployment = api.get(name).await.map_err(Error::from)?;
        let uid = deployment.metadata.uid.clone();
        let pods = match uid.as_deref() {
            Some(uid) => self.deployment_pods(namespace, uid).await,
            None => Err(Error::InvalidResource("Deployment has no UID".into())),
        };
        let observed = deployment
            .status
            .as_ref()
            .and_then(|s| s.observed_generation);
        let waiting_for_controller = deployment.metadata.generation > observed;
        let current_replicas = deployment
            .status
            .as_ref()
            .and_then(|s| s.replicas)
            .unwrap_or(0);
        let paused = deployment
            .spec
            .as_ref()
            .and_then(|s| s.paused)
            .unwrap_or(false);
        deployment.metadata.managed_fields = None;
        if let Some(annotations) = &mut deployment.metadata.annotations {
            annotations.remove("kubectl.kubernetes.io/last-applied-configuration");
        }
        let yaml = serde_yaml::to_string(&deployment)
            .unwrap_or_else(|error| format!("# manifest unavailable: {error}"));
        Ok(DeploymentDetail {
            summary: deployment_to_summary(deployment),
            uid,
            waiting_for_controller,
            paused,
            current_replicas,
            yaml,
            pods,
        })
    }

    async fn deployment_pods(
        &self,
        namespace: &str,
        deployment_uid: &str,
    ) -> Result<Vec<PodSummary>> {
        let replicas: Api<ReplicaSet> = Api::namespaced(self.client().clone(), namespace);
        let pods: Api<Pod> = Api::namespaced(self.client().clone(), namespace);
        let params = Default::default();
        let (replicas, pods) = tokio::try_join!(replicas.list(&params), pods.list(&params))?;
        let owned_replicas: std::collections::HashSet<_> = replicas
            .items
            .into_iter()
            .filter(|rs| controller_uid(&rs.metadata, "Deployment") == Some(deployment_uid))
            .filter_map(|rs| rs.metadata.uid)
            .collect();
        Ok(pods
            .items
            .into_iter()
            .filter(|pod| {
                controller_uid(&pod.metadata, "ReplicaSet")
                    .is_some_and(|uid| owned_replicas.contains(uid))
            })
            .map(pod_to_summary)
            .collect())
    }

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

    /// Validate against admission and field ownership without persisting changes.
    pub async fn preview_deployment(&self, namespace: &str, yaml: &str) -> Result<ManifestPreview> {
        let (name, mut patch) = parse_manifest(namespace, yaml)?;
        let api: Api<Deployment> = Api::namespaced(self.client().clone(), namespace);
        let live = api.get_opt(&name).await?;
        if let Some(version) = live.as_ref().and_then(ResourceExt::resource_version)
            && patch["metadata"]["resourceVersion"].is_null()
        {
            patch["metadata"]["resourceVersion"] = version.into();
        }
        let proposed = api
            .patch(&name, &apply_params().dry_run(), &Patch::Apply(&patch))
            .await?;
        let before = live.map(comparable_yaml).transpose()?.unwrap_or_default();
        let after = comparable_yaml(proposed)?;
        let diff = similar::TextDiff::from_lines(&before, &after)
            .unified_diff()
            .context_radius(3)
            .header("live", "dry-run")
            .to_string();
        Ok(ManifestPreview {
            namespace: namespace.into(),
            name,
            patch,
            diff,
            creating: before.is_empty(),
        })
    }

    pub async fn apply_preview(&self, preview: ManifestPreview) -> Result<DeploymentSummary> {
        let api: Api<Deployment> = Api::namespaced(self.client().clone(), &preview.namespace);
        if preview.creating && api.get_opt(&preview.name).await?.is_some() {
            return Err(Error::InvalidResource(
                "Deployment appeared after preview. Run dry-run again.".into(),
            ));
        }
        let result = api
            .patch(
                &preview.name,
                &apply_params(),
                &Patch::Apply(&preview.patch),
            )
            .await?;
        Ok(deployment_to_summary(result))
    }

    /// Apply a deployment manifest from YAML string.
    #[instrument(skip(self, yaml))]
    pub async fn apply_deployment(&self, namespace: &str, yaml: &str) -> Result<DeploymentSummary> {
        let preview = self.preview_deployment(namespace, yaml).await?;
        self.apply_preview(preview).await
    }
}

#[derive(Debug, Clone)]
pub struct ManifestPreview {
    pub(crate) namespace: String,
    pub(crate) name: String,
    pub(crate) diff: String,
    pub(crate) creating: bool,
    patch: serde_json::Value,
}

fn apply_params() -> PatchParams {
    PatchParams::apply("kmy-rune").validation_strict()
}

fn parse_manifest(namespace: &str, yaml: &str) -> Result<(String, serde_json::Value)> {
    // Keep the original fields: typed deserialization would discard misspelled
    // keys before the API server's strict validation can report them.
    let value: serde_yaml::Value =
        serde_yaml::from_str(yaml).map_err(|e| Error::InvalidResource(e.to_string()))?;
    let mut patch =
        serde_json::to_value(value).map_err(|e| Error::InvalidResource(e.to_string()))?;
    if patch["apiVersion"] != "apps/v1" || patch["kind"] != "Deployment" {
        return Err(Error::InvalidResource(
            "Expected an apps/v1 Deployment".into(),
        ));
    }
    let name = patch["metadata"]["name"]
        .as_str()
        .filter(|s| {
            !s.is_empty()
                && s.split('.').all(|part| {
                    !part.is_empty()
                        && !part.starts_with('-')
                        && !part.ends_with('-')
                        && part
                            .bytes()
                            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
                })
        })
        .ok_or_else(|| Error::InvalidResource("Missing or invalid metadata.name".into()))?
        .to_owned();
    if !patch["metadata"]["namespace"].is_null() && patch["metadata"]["namespace"] != namespace {
        return Err(Error::InvalidResource(format!(
            "metadata.namespace must match {namespace}"
        )));
    }
    patch["metadata"]["namespace"] = namespace.into();
    Ok((name, patch))
}

fn comparable_yaml(mut d: Deployment) -> Result<String> {
    d.status = None;
    d.metadata.managed_fields = None;
    d.metadata.resource_version = None;
    d.metadata.creation_timestamp = None;
    d.metadata.generation = None;
    d.metadata.uid = None;
    serde_yaml::to_string(&d).map_err(|e| Error::InvalidResource(e.to_string()))
}

pub(crate) fn deployment_to_summary(d: Deployment) -> DeploymentSummary {
    let name = d.name_any();
    let namespace = d.namespace().unwrap_or_default();
    let labels = d.labels().clone();

    let spec = d.spec.as_ref();
    let status = d.status.as_ref();

    let replicas = spec.and_then(|s| s.replicas).unwrap_or(1);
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

fn controller_uid<'a>(metadata: &'a kube::core::ObjectMeta, kind: &str) -> Option<&'a str> {
    metadata
        .owner_references
        .as_deref()?
        .iter()
        .find_map(|owner| {
            (owner.controller == Some(true) && owner.kind == kind && owner.api_version == "apps/v1")
                .then_some(owner.uid.as_str())
        })
}

#[cfg(test)]
mod manifest_tests {
    use super::*;
    const YAML: &str = "apiVersion: apps/v1\nkind: Deployment\nmetadata:\n  name: api\n";

    #[test]
    fn validate_target_and_preserve_unknown_fields_for_strict_validation() {
        let (_, patch) = parse_manifest("prod", &format!("{YAML}spec:\n  replcias: 2")).unwrap();
        assert_eq!(patch["metadata"]["namespace"], "prod");
        assert_eq!(patch["spec"]["replcias"], 2);
        assert!(!apply_params().force);
        assert!(apply_params().dry_run().dry_run);
    }

    #[test]
    fn reject_ambiguous_or_wrong_targets_before_contacting_the_cluster() {
        for invalid in [
            YAML.replace("Deployment", "Pod"),
            YAML.replace("apps/v1", "v1"),
            YAML.replace("api\n", "../bad\n"),
            format!("{YAML}  namespace: dev"),
            format!("{YAML}---\n{YAML}"),
            format!("{YAML}  name: another"),
            "metadata: [".into(),
        ] {
            assert!(parse_manifest("prod", &invalid).is_err(), "{invalid}");
        }
    }
}
