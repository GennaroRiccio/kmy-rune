//! Namespace listing and summary conversion.

use k8s_openapi::api::core::v1::Namespace;
use kube::api::{DeleteParams, ObjectMeta, PostParams};
use kube::{Api, ResourceExt};
use serde::{Deserialize, Serialize};
use tracing::instrument;

use super::KubeClient;
use crate::error::{Error, Result};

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

fn namespace_to_summary(ns: Namespace) -> NamespaceSummary {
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
