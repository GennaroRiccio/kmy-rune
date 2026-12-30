//! Deployment-related Kubernetes operations.

use std::collections::HashSet;

use k8s_openapi::api::apps::v1::{Deployment, ReplicaSet};
use k8s_openapi::api::core::v1::Pod;
use kube::{
    Api, ResourceExt,
    api::{DeleteParams, Patch, PatchParams},
    core::{ApiResource, DynamicObject, GroupVersionKind},
    discovery::Scope,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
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

    async fn resolve_manifest_resource(
        &self,
        api_version: &str,
        kind: &str,
    ) -> std::result::Result<ResourceInfo, String> {
        if let Some(resource) = builtin_resource(api_version, kind) {
            return Ok(resource);
        }
        let (group, version) = split_api_version(api_version)
            .ok_or_else(|| format!("Invalid apiVersion {api_version:?}"))?;
        let gvk = GroupVersionKind::gvk(group, version, kind);
        let (resource, capabilities) = kube::discovery::pinned_kind(self.client(), &gvk)
            .await
            .map_err(|error| format!("Unknown resource {api_version} {kind}: {error}"))?;
        Ok(ResourceInfo {
            resource,
            namespaced: capabilities.scope == Scope::Namespaced,
        })
    }

    /// Validate every YAML document against admission and field ownership without persisting changes.
    pub async fn preview_deployment(&self, namespace: &str, yaml: &str) -> Result<ManifestPreview> {
        let documents = parse_manifest(namespace, yaml)?;
        let mut resources = Vec::with_capacity(documents.len());
        for document in documents {
            let ManifestDocument {
                document: number,
                api_version,
                kind,
                name,
                mut patch,
            } = document;
            let info = self
                .resolve_manifest_resource(&api_version, &kind)
                .await
                .map_err(|message| document_error(number, message))?;
            if !info.namespaced {
                return Err(document_error(
                    number,
                    format!(
                        "{kind} {name} is cluster-scoped and cannot be applied to namespace {namespace}"
                    ),
                ));
            }
            let api = Api::<DynamicObject>::namespaced_with(
                self.client().clone(),
                namespace,
                &info.resource,
            );
            let live = api.get_opt(&name).await.map_err(|error| {
                Error::InvalidResource(format!("Document {number}: {kind} {name}: {error}"))
            })?;
            if let Some(version) = live.as_ref().and_then(ResourceExt::resource_version)
                && patch["metadata"]["resourceVersion"].is_null()
            {
                patch["metadata"]["resourceVersion"] = version.into();
            }
            let proposed = api
                .patch(&name, &apply_params().dry_run(), &Patch::Apply(&patch))
                .await
                .map_err(|error| {
                    Error::InvalidResource(format!("Document {number}: {kind} {name}: {error}"))
                })?;
            let before = live
                .map(super::manifest::editable_yaml)
                .transpose()?
                .unwrap_or_default();
            let after = super::manifest::editable_yaml(proposed)?;
            let diff = similar::TextDiff::from_lines(&before, &after)
                .unified_diff()
                .context_radius(3)
                .header("live", "dry-run")
                .to_string();
            resources.push(ManifestResourcePreview {
                api_version,
                kind,
                namespace: namespace.into(),
                name,
                diff,
                creating: before.is_empty(),
                resource: info.resource,
                patch,
            });
        }
        Ok(ManifestPreview { resources })
    }

    pub async fn apply_preview(&self, preview: ManifestPreview) -> Result<Vec<AppliedResource>> {
        let total = preview.resources.len();
        let mut applied = Vec::with_capacity(total);
        for resource in preview.resources {
            let api = Api::<DynamicObject>::namespaced_with(
                self.client().clone(),
                &resource.namespace,
                &resource.resource,
            );
            let result = async {
                if resource.creating && api.get_opt(&resource.name).await?.is_some() {
                    return Err(Error::InvalidResource(format!(
                        "{} {}/{} appeared after preview. Run dry-run again.",
                        resource.kind, resource.namespace, resource.name
                    )));
                }
                api.patch(
                    &resource.name,
                    &apply_params(),
                    &Patch::Apply(&resource.patch),
                )
                .await?;
                Ok::<(), Error>(())
            }
            .await;
            if let Err(error) = result {
                let message = if applied.is_empty() {
                    format!(
                        "Failed to apply {} {}/{}: {error}",
                        resource.kind, resource.namespace, resource.name
                    )
                } else {
                    format!(
                        "Applied {} of {total} resources, then failed on {} {}/{}: {error}",
                        applied.len(),
                        resource.kind,
                        resource.namespace,
                        resource.name
                    )
                };
                return Err(Error::InvalidResource(message));
            }
            applied.push(AppliedResource {
                api_version: resource.api_version,
                kind: resource.kind,
                namespace: resource.namespace,
                name: resource.name,
                creating: resource.creating,
            });
        }
        Ok(applied)
    }

    /// Apply a manifest from YAML string after a successful dry-run preview.
    #[instrument(skip(self, yaml))]
    pub async fn apply_deployment(
        &self,
        namespace: &str,
        yaml: &str,
    ) -> Result<Vec<AppliedResource>> {
        let preview = self.preview_deployment(namespace, yaml).await?;
        self.apply_preview(preview).await
    }
}

#[derive(Debug, Clone)]
pub struct ManifestPreview {
    pub(crate) resources: Vec<ManifestResourcePreview>,
}

impl ManifestPreview {
    #[cfg(test)]
    pub(crate) fn for_test(resources: Vec<ManifestResourcePreview>) -> Self {
        Self { resources }
    }
}

#[derive(Debug, Clone)]
pub struct ManifestResourcePreview {
    pub(crate) kind: String,
    pub(crate) namespace: String,
    pub(crate) name: String,
    pub(crate) diff: String,
    pub(crate) creating: bool,
    api_version: String,
    resource: ApiResource,
    patch: Value,
}

impl ManifestResourcePreview {
    #[cfg(test)]
    pub(crate) fn for_test(
        kind: &str,
        namespace: &str,
        name: &str,
        diff: &str,
        creating: bool,
    ) -> Self {
        Self {
            kind: kind.into(),
            namespace: namespace.into(),
            name: name.into(),
            diff: diff.into(),
            creating,
            api_version: "v1".into(),
            resource: ApiResource {
                group: String::new(),
                version: "v1".into(),
                api_version: "v1".into(),
                kind: kind.into(),
                plural: "tests".into(),
            },
            patch: Value::Null,
        }
    }
}

#[derive(Debug, Clone)]
pub struct AppliedResource {
    pub api_version: String,
    pub kind: String,
    pub namespace: String,
    pub name: String,
    pub creating: bool,
}

struct ResourceInfo {
    resource: ApiResource,
    namespaced: bool,
}

#[derive(Debug)]
struct ManifestDocument {
    document: usize,
    api_version: String,
    kind: String,
    name: String,
    patch: Value,
}

const BUILTIN_RESOURCES: &[(&str, &str, &str, bool)] = &[
    ("v1", "Pod", "pods", true),
    ("v1", "Service", "services", true),
    ("v1", "ConfigMap", "configmaps", true),
    ("v1", "Secret", "secrets", true),
    (
        "v1",
        "PersistentVolumeClaim",
        "persistentvolumeclaims",
        true,
    ),
    ("v1", "ServiceAccount", "serviceaccounts", true),
    ("v1", "Namespace", "namespaces", false),
    ("v1", "PersistentVolume", "persistentvolumes", false),
    ("v1", "Node", "nodes", false),
    ("apps/v1", "Deployment", "deployments", true),
    ("apps/v1", "StatefulSet", "statefulsets", true),
    ("apps/v1", "DaemonSet", "daemonsets", true),
    ("apps/v1", "ReplicaSet", "replicasets", true),
    ("batch/v1", "Job", "jobs", true),
    ("batch/v1", "CronJob", "cronjobs", true),
    ("networking.k8s.io/v1", "Ingress", "ingresses", true),
    (
        "networking.k8s.io/v1",
        "NetworkPolicy",
        "networkpolicies",
        true,
    ),
    (
        "autoscaling/v1",
        "HorizontalPodAutoscaler",
        "horizontalpodautoscalers",
        true,
    ),
    (
        "autoscaling/v2",
        "HorizontalPodAutoscaler",
        "horizontalpodautoscalers",
        true,
    ),
    (
        "policy/v1",
        "PodDisruptionBudget",
        "poddisruptionbudgets",
        true,
    ),
    ("rbac.authorization.k8s.io/v1", "Role", "roles", true),
    (
        "rbac.authorization.k8s.io/v1",
        "RoleBinding",
        "rolebindings",
        true,
    ),
    (
        "rbac.authorization.k8s.io/v1",
        "ClusterRole",
        "clusterroles",
        false,
    ),
    (
        "rbac.authorization.k8s.io/v1",
        "ClusterRoleBinding",
        "clusterrolebindings",
        false,
    ),
];

fn builtin_resource(api_version: &str, kind: &str) -> Option<ResourceInfo> {
    let &(av, k, plural, namespaced) = BUILTIN_RESOURCES
        .iter()
        .find(|&&(av, k, _, _)| av == api_version && k == kind)?;
    let (group, version) = split_api_version(av).expect("built-in apiVersion is valid");
    Some(ResourceInfo {
        resource: ApiResource {
            group: group.into(),
            version: version.into(),
            api_version: av.into(),
            kind: k.into(),
            plural: plural.into(),
        },
        namespaced,
    })
}

fn split_api_version(api_version: &str) -> Option<(&str, &str)> {
    if api_version.is_empty() || api_version.chars().any(char::is_whitespace) {
        return None;
    }
    match api_version.split_once('/') {
        Some((group, version))
            if !group.is_empty() && !version.is_empty() && !version.contains('/') =>
        {
            Some((group, version))
        }
        Some(_) => None,
        None => Some(("", api_version)),
    }
}

fn apply_params() -> PatchParams {
    PatchParams::apply("kmy-rune").validation_strict()
}

fn document_error(document: usize, message: impl std::fmt::Display) -> Error {
    Error::InvalidResource(format!("Document {document}: {message}"))
}

fn is_valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.split('.').all(|part| {
            !part.is_empty()
                && !part.starts_with('-')
                && !part.ends_with('-')
                && part
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        })
}

fn parse_manifest(namespace: &str, yaml: &str) -> Result<Vec<ManifestDocument>> {
    // Keep the original fields: typed deserialization would discard misspelled
    // keys before the API server's strict validation can report them.
    let mut documents = Vec::new();
    let mut seen = HashSet::new();
    for (index, document) in serde_yaml::Deserializer::from_str(yaml).enumerate() {
        let number = index + 1;
        let value = serde_yaml::Value::deserialize(document)
            .map_err(|error| document_error(number, error))?;
        if value.is_null() {
            continue;
        }
        let mut patch =
            serde_json::to_value(value).map_err(|error| document_error(number, error))?;
        if !patch.is_object() {
            return Err(document_error(number, "expected a YAML mapping"));
        }
        let api_version = patch
            .get("apiVersion")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| document_error(number, "Missing or invalid apiVersion"))?
            .to_owned();
        let kind = patch
            .get("kind")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| document_error(number, "Missing or invalid kind"))?
            .to_owned();
        let (group, _) = split_api_version(&api_version)
            .ok_or_else(|| document_error(number, format!("Invalid apiVersion {api_version:?}")))?;
        let metadata = patch
            .get("metadata")
            .and_then(Value::as_object)
            .ok_or_else(|| document_error(number, "Missing or invalid metadata"))?;
        let name = metadata
            .get("name")
            .and_then(Value::as_str)
            .filter(|name| is_valid_name(name))
            .ok_or_else(|| document_error(number, "Missing or invalid metadata.name"))?
            .to_owned();
        if let Some(value) = metadata.get("namespace")
            && !value.is_null()
            && value.as_str() != Some(namespace)
        {
            return Err(document_error(
                number,
                format!("metadata.namespace must match {namespace}"),
            ));
        }
        if let Some(metadata) = patch.get_mut("metadata").and_then(Value::as_object_mut) {
            metadata.insert("namespace".into(), Value::String(namespace.into()));
        }
        if !seen.insert((group.to_owned(), kind.clone(), name.clone())) {
            return Err(document_error(
                number,
                format!("Duplicate resource {kind}/{name}"),
            ));
        }
        documents.push(ManifestDocument {
            document: number,
            api_version,
            kind,
            name,
            patch,
        });
    }
    if documents.is_empty() {
        return Err(Error::InvalidResource(
            "Manifest contains no YAML documents".into(),
        ));
    }
    Ok(documents)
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
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

    const YAML: &str = "apiVersion: apps/v1\nkind: Deployment\nmetadata:\n  name: api\n";

    async fn read_request(
        stream: &mut BufReader<tokio::net::TcpStream>,
    ) -> (String, Option<Value>) {
        let mut line = String::new();
        stream.read_line(&mut line).await.unwrap();
        let request_line = line.clone();
        let mut length = 0;
        loop {
            line.clear();
            assert!(stream.read_line(&mut line).await.unwrap() > 0);
            if line == "\r\n" {
                break;
            }
            if let Some(size) = line.to_lowercase().strip_prefix("content-length:") {
                length = size.trim().parse().unwrap();
            }
        }
        let mut body = vec![0; length];
        if length > 0 {
            stream.read_exact(&mut body).await.unwrap();
        }
        let parsed = (length > 0).then(|| serde_json::from_slice(&body).unwrap());
        (request_line, parsed)
    }

    async fn reply(stream: &mut tokio::net::TcpStream, status: &str, body: &Value) {
        let body = body.to_string();
        let response = format!(
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        stream.write_all(response.as_bytes()).await.unwrap();
    }

    const MULTI_DOCUMENT: &str = "\
apiVersion: apps/v1
kind: Deployment
metadata:
  name: web
spec:
  replicas: 1
---
apiVersion: v1
kind: Service
metadata:
  name: web-svc
  namespace: prod
spec:
  selector:
    app: web
  ports:
    - port: 80
      targetPort: 80
";

    #[test]
    fn validate_target_and_preserve_unknown_fields_for_strict_validation() {
        let documents = parse_manifest("prod", &format!("{YAML}spec:\n  replcias: 2")).unwrap();
        assert_eq!(documents.len(), 1);
        let patch = &documents[0].patch;
        assert_eq!(patch["metadata"]["namespace"], "prod");
        assert_eq!(patch["spec"]["replcias"], 2);
        assert!(!apply_params().force);
        assert!(apply_params().dry_run().dry_run);
    }

    #[test]
    fn parse_all_yaml_documents_and_ignore_empty_sections() {
        let yaml = format!("---\n{MULTI_DOCUMENT}\n---\n# trailing comment\n");
        let documents = parse_manifest("prod", &yaml).unwrap();
        assert_eq!(documents.len(), 2);
        assert_eq!(documents[0].document, 1);
        assert_eq!(documents[0].api_version, "apps/v1");
        assert_eq!(documents[0].kind, "Deployment");
        assert_eq!(documents[0].name, "web");
        assert_eq!(documents[0].patch["metadata"]["namespace"], "prod");
        assert_eq!(documents[1].document, 2);
        assert_eq!(documents[1].api_version, "v1");
        assert_eq!(documents[1].kind, "Service");
        assert_eq!(documents[1].name, "web-svc");
        assert_eq!(documents[1].patch["metadata"]["namespace"], "prod");
    }

    #[test]
    fn reject_invalid_documents_with_their_position() {
        for invalid in [
            YAML.replace("api\n", "../bad\n"),
            format!("{YAML}  namespace: dev"),
            format!("{YAML}  name: another"),
            YAML.replace("apps/v1", "/v1"),
            YAML.replace("kind: Deployment", "kind: \"\""),
            "metadata: [".into(),
        ] {
            assert!(parse_manifest("prod", &invalid).is_err(), "{invalid}");
        }
        let invalid_second = format!("{YAML}---\n{YAML}  namespace: dev\n");
        let error = parse_manifest("prod", &invalid_second)
            .unwrap_err()
            .to_string();
        assert!(error.contains("Document 2"), "{error}");
        assert!(error.contains("metadata.namespace"), "{error}");
        let duplicate = format!("{YAML}---\n{YAML}");
        let error = parse_manifest("prod", &duplicate).unwrap_err().to_string();
        assert!(error.contains("Document 2"), "{error}");
        assert!(
            error.contains("Duplicate resource Deployment/api"),
            "{error}"
        );
        let error = parse_manifest("prod", "# only comments\n---\n")
            .unwrap_err()
            .to_string();
        assert!(error.contains("no YAML documents"), "{error}");
    }

    #[test]
    fn reject_unknown_builtin_combinations_and_recognize_scopes() {
        assert!(builtin_resource("v1", "Deployment").is_none());
        assert!(builtin_resource("apps/v1", "Pod").is_none());
        let service = builtin_resource("v1", "Service").unwrap();
        assert!(service.namespaced);
        assert_eq!(service.resource.plural, "services");
        let namespace = builtin_resource("v1", "Namespace").unwrap();
        assert!(!namespace.namespaced);
    }

    #[tokio::test]
    async fn reject_cluster_scoped_resources_before_contacting_the_cluster() {
        let client =
            kube::Client::try_from(kube::Config::new("http://127.0.0.1:1".parse().unwrap()))
                .unwrap();
        let kube = KubeClient::from_client(client);
        let error = kube
            .preview_deployment(
                "prod",
                "apiVersion: v1\nkind: Namespace\nmetadata:\n  name: staging\n",
            )
            .await
            .unwrap_err()
            .to_string();
        assert!(error.contains("cluster-scoped"), "{error}");
    }

    #[tokio::test]
    async fn preview_and_apply_all_documents_in_order() {
        use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

        async fn respond(stream: &mut tokio::net::TcpStream, status: &str, body: &Value) {
            let body = body.to_string();
            let response = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            );
            stream.write_all(response.as_bytes()).await.unwrap();
        }

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let client = kube::Client::try_from(kube::Config::new(url.parse().unwrap())).unwrap();
        let kube = KubeClient::from_client(client);

        let live_deployment = serde_json::json!({
            "apiVersion": "apps/v1",
            "kind": "Deployment",
            "metadata": {
                "name": "web",
                "namespace": "prod",
                "uid": "deployment-uid",
                "resourceVersion": "7",
                "managedFields": [],
                "creationTimestamp": "2026-01-01T00:00:00Z",
                "generation": 1
            },
            "spec": {"replicas": 1},
            "status": {"readyReplicas": 1}
        });
        let expected_deployment = serde_json::json!({
            "apiVersion": "apps/v1",
            "kind": "Deployment",
            "metadata": {
                "name": "web",
                "namespace": "prod",
                "resourceVersion": "7"
            },
            "spec": {"replicas": 2}
        });
        let expected_service = serde_json::json!({
            "apiVersion": "v1",
            "kind": "Service",
            "metadata": {
                "name": "web-svc",
                "namespace": "prod"
            },
            "spec": {
                "selector": {"app": "web"},
                "ports": [{"port": 80, "targetPort": 80}]
            }
        });
        let not_found = serde_json::json!({
            "apiVersion": "v1",
            "kind": "Status",
            "metadata": {},
            "status": "Failure",
            "message": "services \"web-svc\" not found",
            "reason": "NotFound",
            "details": {"name": "web-svc", "kind": "services"},
            "code": 404
        });

        let server = tokio::spawn(async move {
            for step in 0..7 {
                let (socket, _) = listener.accept().await.unwrap();
                let mut stream = BufReader::new(socket);
                let mut line = String::new();
                stream.read_line(&mut line).await.unwrap();
                let request_line = line.clone();
                let mut length = 0;
                loop {
                    line.clear();
                    assert!(stream.read_line(&mut line).await.unwrap() > 0);
                    if line == "\r\n" {
                        break;
                    }
                    if let Some(size) = line.to_lowercase().strip_prefix("content-length:") {
                        length = size.trim().parse().unwrap();
                    }
                }
                let mut body = vec![0; length];
                if length > 0 {
                    stream.read_exact(&mut body).await.unwrap();
                }
                let parsed: Option<Value> =
                    (length > 0).then(|| serde_json::from_slice(&body).unwrap());
                match step {
                    0 => {
                        assert!(
                            request_line
                                .starts_with("GET /apis/apps/v1/namespaces/prod/deployments/web "),
                            "{request_line}"
                        );
                        respond(stream.get_mut(), "200 OK", &live_deployment).await;
                    }
                    1 => {
                        assert!(
                            request_line.starts_with(
                                "PATCH /apis/apps/v1/namespaces/prod/deployments/web?"
                            ),
                            "{request_line}"
                        );
                        assert!(request_line.contains("dryRun=All"), "{request_line}");
                        assert!(
                            request_line.contains("fieldValidation=Strict"),
                            "{request_line}"
                        );
                        assert_eq!(parsed.as_ref(), Some(&expected_deployment));
                        let mut response = expected_deployment.clone();
                        response["metadata"]["uid"] = "deployment-uid".into();
                        response["metadata"]["managedFields"] = serde_json::json!([]);
                        response["metadata"]["creationTimestamp"] = "2026-01-01T00:00:00Z".into();
                        response["status"] = serde_json::json!({"readyReplicas": 1});
                        respond(stream.get_mut(), "200 OK", &response).await;
                    }
                    2 => {
                        assert!(
                            request_line
                                .starts_with("GET /api/v1/namespaces/prod/services/web-svc "),
                            "{request_line}"
                        );
                        respond(stream.get_mut(), "404 Not Found", &not_found).await;
                    }
                    3 => {
                        assert!(
                            request_line
                                .starts_with("PATCH /api/v1/namespaces/prod/services/web-svc?"),
                            "{request_line}"
                        );
                        assert!(request_line.contains("dryRun=All"), "{request_line}");
                        assert!(
                            request_line.contains("fieldValidation=Strict"),
                            "{request_line}"
                        );
                        assert_eq!(parsed.as_ref(), Some(&expected_service));
                        let mut response = expected_service.clone();
                        response["metadata"]["uid"] = "service-uid".into();
                        response["metadata"]["resourceVersion"] = "9".into();
                        response["metadata"]["creationTimestamp"] = "2026-01-01T00:00:00Z".into();
                        response["status"] = serde_json::json!({"loadBalancer": {}});
                        respond(stream.get_mut(), "200 OK", &response).await;
                    }
                    4 => {
                        assert!(
                            request_line.starts_with(
                                "PATCH /apis/apps/v1/namespaces/prod/deployments/web?"
                            ),
                            "{request_line}"
                        );
                        assert!(!request_line.contains("dryRun=All"), "{request_line}");
                        assert_eq!(parsed.as_ref(), Some(&expected_deployment));
                        respond(stream.get_mut(), "200 OK", &expected_deployment).await;
                    }
                    5 => {
                        assert!(
                            request_line
                                .starts_with("GET /api/v1/namespaces/prod/services/web-svc "),
                            "{request_line}"
                        );
                        respond(stream.get_mut(), "404 Not Found", &not_found).await;
                    }
                    6 => {
                        assert!(
                            request_line
                                .starts_with("PATCH /api/v1/namespaces/prod/services/web-svc?"),
                            "{request_line}"
                        );
                        assert!(!request_line.contains("dryRun=All"), "{request_line}");
                        assert_eq!(parsed.as_ref(), Some(&expected_service));
                        respond(stream.get_mut(), "200 OK", &expected_service).await;
                    }
                    _ => unreachable!(),
                }
            }
        });

        let yaml = "\
apiVersion: apps/v1
kind: Deployment
metadata:
  name: web
spec:
  replicas: 2
---
apiVersion: v1
kind: Service
metadata:
  name: web-svc
spec:
  selector:
    app: web
  ports:
    - port: 80
      targetPort: 80
";
        let preview = kube.preview_deployment("prod", yaml).await.unwrap();
        assert_eq!(preview.resources.len(), 2);
        let deployment = &preview.resources[0];
        assert_eq!(deployment.kind, "Deployment");
        assert_eq!(deployment.name, "web");
        assert!(!deployment.creating);
        assert!(
            deployment.diff.contains("-  replicas: 1"),
            "{}",
            deployment.diff
        );
        assert!(
            deployment.diff.contains("+  replicas: 2"),
            "{}",
            deployment.diff
        );
        assert!(!deployment.diff.contains("status:"));
        let service = &preview.resources[1];
        assert_eq!(service.kind, "Service");
        assert_eq!(service.name, "web-svc");
        assert!(service.creating);
        assert!(service.diff.contains("+kind: Service"), "{}", service.diff);
        assert!(!service.diff.contains("status:"));
        assert!(!service.diff.contains("resourceVersion"));
        assert!(!service.diff.contains("uid:"));

        let applied = kube.apply_preview(preview).await.unwrap();
        assert_eq!(applied.len(), 2);
        assert_eq!(applied[0].kind, "Deployment");
        assert!(!applied[0].creating);
        assert_eq!(applied[1].kind, "Service");
        assert!(applied[1].creating);
        server.await.unwrap();
    }

    #[tokio::test]
    async fn apply_preview_reports_partial_failure_and_applied_count() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let client = kube::Client::try_from(kube::Config::new(url.parse().unwrap())).unwrap();
        let kube = KubeClient::from_client(client);

        let deployment_patch = serde_json::json!({
            "apiVersion": "apps/v1",
            "kind": "Deployment",
            "metadata": {"name": "web", "namespace": "prod"},
            "spec": {"replicas": 2}
        });
        let service_patch = serde_json::json!({
            "apiVersion": "v1",
            "kind": "Service",
            "metadata": {"name": "web-svc", "namespace": "prod"},
            "spec": {"ports": [{"port": 80}]}
        });
        let preview = ManifestPreview {
            resources: vec![
                ManifestResourcePreview {
                    kind: "Deployment".into(),
                    namespace: "prod".into(),
                    name: "web".into(),
                    diff: String::new(),
                    creating: false,
                    api_version: "apps/v1".into(),
                    resource: builtin_resource("apps/v1", "Deployment").unwrap().resource,
                    patch: deployment_patch.clone(),
                },
                ManifestResourcePreview {
                    kind: "Service".into(),
                    namespace: "prod".into(),
                    name: "web-svc".into(),
                    diff: String::new(),
                    creating: false,
                    api_version: "v1".into(),
                    resource: builtin_resource("v1", "Service").unwrap().resource,
                    patch: service_patch.clone(),
                },
            ],
        };

        let server = tokio::spawn(async move {
            for step in 0..2 {
                let (socket, _) = listener.accept().await.unwrap();
                let mut stream = BufReader::new(socket);
                let (request_line, body) = read_request(&mut stream).await;
                match step {
                    0 => {
                        assert!(
                            request_line.starts_with(
                                "PATCH /apis/apps/v1/namespaces/prod/deployments/web?"
                            ),
                            "{request_line}"
                        );
                        assert!(!request_line.contains("dryRun=All"), "{request_line}");
                        assert_eq!(body.as_ref(), Some(&deployment_patch));
                        let response = serde_json::json!({
                            "apiVersion": "apps/v1",
                            "kind": "Deployment",
                            "metadata": {
                                "name": "web",
                                "namespace": "prod",
                                "resourceVersion": "8"
                            }
                        });
                        reply(stream.get_mut(), "200 OK", &response).await;
                    }
                    1 => {
                        assert!(
                            request_line
                                .starts_with("PATCH /api/v1/namespaces/prod/services/web-svc?"),
                            "{request_line}"
                        );
                        assert!(!request_line.contains("dryRun=All"), "{request_line}");
                        assert_eq!(body.as_ref(), Some(&service_patch));
                        let failure = serde_json::json!({
                            "apiVersion": "v1",
                            "kind": "Status",
                            "metadata": {},
                            "status": "Failure",
                            "message": "admission webhook denied the request",
                            "reason": "Invalid",
                            "code": 422
                        });
                        reply(stream.get_mut(), "422 Unprocessable Entity", &failure).await;
                    }
                    _ => unreachable!(),
                }
            }
        });

        let error = kube.apply_preview(preview).await.unwrap_err().to_string();
        assert!(
            error.contains("Applied 1 of 2 resources, then failed on Service prod/web-svc"),
            "{error}"
        );
        assert!(
            error.contains("admission webhook denied the request"),
            "{error}"
        );
        server.await.unwrap();
    }

    #[tokio::test]
    async fn apply_preview_rejects_resource_created_after_preview() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let client = kube::Client::try_from(kube::Config::new(url.parse().unwrap())).unwrap();
        let kube = KubeClient::from_client(client);

        let preview = ManifestPreview {
            resources: vec![ManifestResourcePreview {
                kind: "Service".into(),
                namespace: "prod".into(),
                name: "web-svc".into(),
                diff: String::new(),
                creating: true,
                api_version: "v1".into(),
                resource: builtin_resource("v1", "Service").unwrap().resource,
                patch: serde_json::json!({
                    "apiVersion": "v1",
                    "kind": "Service",
                    "metadata": {"name": "web-svc", "namespace": "prod"},
                    "spec": {"ports": [{"port": 80}]}
                }),
            }],
        };

        let server = tokio::spawn(async move {
            let (socket, _) = listener.accept().await.unwrap();
            let mut stream = BufReader::new(socket);
            let (request_line, _) = read_request(&mut stream).await;
            assert!(
                request_line.starts_with("GET /api/v1/namespaces/prod/services/web-svc "),
                "{request_line}"
            );
            let existing = serde_json::json!({
                "apiVersion": "v1",
                "kind": "Service",
                "metadata": {
                    "name": "web-svc",
                    "namespace": "prod",
                    "uid": "service-uid",
                    "resourceVersion": "9"
                },
                "spec": {"ports": [{"port": 80}]}
            });
            reply(stream.get_mut(), "200 OK", &existing).await;
        });

        let error = kube.apply_preview(preview).await.unwrap_err().to_string();
        assert!(
            error.contains("Service prod/web-svc appeared after preview. Run dry-run again."),
            "{error}"
        );
        server.await.unwrap();
    }

    #[tokio::test]
    async fn preview_and_apply_resolve_custom_resources_through_discovery() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let client = kube::Client::try_from(kube::Config::new(url.parse().unwrap())).unwrap();
        let kube = KubeClient::from_client(client);

        let expected = serde_json::json!({
            "apiVersion": "example.com/v1",
            "kind": "Widget",
            "metadata": {"name": "demo", "namespace": "prod"},
            "spec": {"size": 1}
        });
        let not_found = serde_json::json!({
            "apiVersion": "v1",
            "kind": "Status",
            "metadata": {},
            "status": "Failure",
            "message": "widgets.example.com \"demo\" not found",
            "reason": "NotFound",
            "details": {"name": "demo", "group": "example.com", "kind": "widgets"},
            "code": 404
        });

        let server = tokio::spawn(async move {
            for step in 0..5 {
                let (socket, _) = listener.accept().await.unwrap();
                let mut stream = BufReader::new(socket);
                let (request_line, body) = read_request(&mut stream).await;
                match step {
                    0 => {
                        assert!(
                            request_line.starts_with("GET /apis/example.com/v1 "),
                            "{request_line}"
                        );
                        let resources = serde_json::json!({
                            "kind": "APIResourceList",
                            "apiVersion": "v1",
                            "groupVersion": "example.com/v1",
                            "resources": [{
                                "name": "widgets",
                                "singularName": "widget",
                                "namespaced": true,
                                "kind": "Widget",
                                "verbs": ["get", "create", "update", "patch"]
                            }]
                        });
                        reply(stream.get_mut(), "200 OK", &resources).await;
                    }
                    1 => {
                        assert!(
                            request_line.starts_with(
                                "GET /apis/example.com/v1/namespaces/prod/widgets/demo "
                            ),
                            "{request_line}"
                        );
                        reply(stream.get_mut(), "404 Not Found", &not_found).await;
                    }
                    2 => {
                        assert!(
                            request_line.starts_with(
                                "PATCH /apis/example.com/v1/namespaces/prod/widgets/demo?"
                            ),
                            "{request_line}"
                        );
                        assert!(request_line.contains("dryRun=All"), "{request_line}");
                        assert!(
                            request_line.contains("fieldValidation=Strict"),
                            "{request_line}"
                        );
                        assert_eq!(body.as_ref(), Some(&expected));
                        let mut response = expected.clone();
                        response["metadata"]["uid"] = "widget-uid".into();
                        response["metadata"]["resourceVersion"] = "3".into();
                        response["metadata"]["creationTimestamp"] = "2026-01-01T00:00:00Z".into();
                        response["status"] = serde_json::json!({"ready": true});
                        reply(stream.get_mut(), "200 OK", &response).await;
                    }
                    3 => {
                        assert!(
                            request_line.starts_with(
                                "GET /apis/example.com/v1/namespaces/prod/widgets/demo "
                            ),
                            "{request_line}"
                        );
                        reply(stream.get_mut(), "404 Not Found", &not_found).await;
                    }
                    4 => {
                        assert!(
                            request_line.starts_with(
                                "PATCH /apis/example.com/v1/namespaces/prod/widgets/demo?"
                            ),
                            "{request_line}"
                        );
                        assert!(!request_line.contains("dryRun=All"), "{request_line}");
                        assert_eq!(body.as_ref(), Some(&expected));
                        reply(stream.get_mut(), "200 OK", &expected).await;
                    }
                    _ => unreachable!(),
                }
            }
        });

        let yaml = "\
apiVersion: example.com/v1
kind: Widget
metadata:
  name: demo
spec:
  size: 1
";
        let preview = kube.preview_deployment("prod", yaml).await.unwrap();
        assert_eq!(preview.resources.len(), 1);
        let widget = &preview.resources[0];
        assert_eq!(widget.kind, "Widget");
        assert_eq!(widget.namespace, "prod");
        assert_eq!(widget.name, "demo");
        assert!(widget.creating);
        assert!(widget.diff.contains("+kind: Widget"), "{}", widget.diff);
        assert!(widget.diff.contains("+  size: 1"), "{}", widget.diff);
        assert!(!widget.diff.contains("status:"), "{}", widget.diff);
        assert!(!widget.diff.contains("resourceVersion"), "{}", widget.diff);

        let applied = kube.apply_preview(preview).await.unwrap();
        assert_eq!(applied.len(), 1);
        assert_eq!(applied[0].kind, "Widget");
        assert_eq!(applied[0].namespace, "prod");
        assert_eq!(applied[0].name, "demo");
        assert!(applied[0].creating);
        server.await.unwrap();
    }
}
