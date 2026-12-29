//! Namespace listing and summary conversion.

use k8s_openapi::api::core::v1::Namespace;
use kube::api::{DeleteParams, ObjectMeta, PostParams};
use kube::{Api, ResourceExt};
use serde::{Deserialize, Serialize};
use tracing::instrument;

use super::KubeClient;
use crate::error::{Error, Result};

/// Full details for the namespace inspector.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NamespaceDetail {
    pub summary: NamespaceSummary,
    pub uid: Option<String>,
    pub labels: std::collections::BTreeMap<String, String>,
    pub annotations: std::collections::BTreeMap<String, String>,
    pub conditions: Vec<(String, String)>,
    pub yaml: String,
}

/// Summary of a Kubernetes Namespace.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct NamespaceSummary {
    pub name: String,
    pub status: String,
    pub age_secs: i64,
}

impl KubeClient {
    /// List all namespaces with status and age metadata.
    #[instrument(skip(self))]
    pub async fn list_namespace_summaries(&self) -> Result<Vec<NamespaceSummary>> {
        let api: Api<Namespace> = Api::all(self.client().clone());
        let ns = api.list(&Default::default()).await.map_err(Error::from)?;
        Ok(ns.items.into_iter().map(namespace_to_summary).collect())
    }

    /// Fetch one namespace, including its manifest and conditions.
    #[instrument(skip(self))]
    pub async fn get_namespace_detail(&self, name: &str) -> Result<NamespaceDetail> {
        let api: Api<Namespace> = Api::all(self.client().clone());
        let mut ns = api.get(name).await.map_err(Error::from)?;
        let summary = namespace_to_summary(ns.clone());
        let uid = ns.metadata.uid.clone();
        let labels = ns.labels().clone();
        let annotations = ns.annotations().clone();
        let conditions = ns
            .status
            .as_ref()
            .and_then(|s| s.conditions.as_ref())
            .map(|cs| {
                cs.iter()
                    .map(|c| (c.type_.clone(), c.status.clone()))
                    .collect()
            })
            .unwrap_or_default();
        ns.metadata.managed_fields = None;
        if let Some(a) = &mut ns.metadata.annotations {
            a.remove("kubectl.kubernetes.io/last-applied-configuration");
        }
        let yaml =
            serde_yaml::to_string(&ns).unwrap_or_else(|e| format!("# manifest unavailable: {e}"));
        Ok(NamespaceDetail {
            summary,
            uid,
            labels,
            annotations,
            conditions,
            yaml,
        })
    }

    /// Create an empty namespace.
    ///
    /// A duplicate name comes back from the API server as an `AlreadyExists`
    /// error and is surfaced to the UI unchanged.
    #[instrument(skip(self))]
    pub async fn create_namespace(&self, name: &str) -> Result<()> {
        let api: Api<Namespace> = Api::all(self.client().clone());
        let namespace = Namespace {
            metadata: ObjectMeta {
                name: Some(name.to_string()),
                ..Default::default()
            },
            ..Default::default()
        };
        api.create(&PostParams::default(), &namespace)
            .await
            .map_err(Error::from)?;
        Ok(())
    }

    /// Delete a namespace and everything inside it.
    #[instrument(skip(self))]
    pub async fn delete_namespace(&self, name: &str) -> Result<()> {
        let api: Api<Namespace> = Api::all(self.client().clone());
        api.delete(name, &DeleteParams::default())
            .await
            .map_err(Error::from)?;
        Ok(())
    }
}

pub(crate) fn namespace_to_summary(ns: Namespace) -> NamespaceSummary {
    let name = ns.name_any();
    let status = ns
        .status
        .as_ref()
        .and_then(|s| s.phase.clone())
        .unwrap_or_else(|| "Active".to_string());
    let age_secs = super::age_secs(&ns);

    NamespaceSummary {
        name,
        status,
        age_secs,
    }
}
