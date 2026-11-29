//! Namespace listing and summary conversion.

use k8s_openapi::api::core::v1::Namespace;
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
        let ns = api
            .list(&Default::default())
            .await
            .map_err(Error::KubeClient)?;
        Ok(ns.items.into_iter().map(namespace_to_summary).collect())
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
