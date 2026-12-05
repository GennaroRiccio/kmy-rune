//! Kubernetes client abstraction layer.
//!
//! Wraps `kube-rs` to provide domain-specific methods for the UI.

pub mod deployments;
pub mod events;
pub mod exec;
pub mod gateway;
pub mod logs;
pub mod namespaces;
pub mod networking;
pub mod networkpolicies;
pub mod nodes;
pub mod pods;
pub mod services;
pub mod volumes;

use kube::{Client, Config};
use tracing::info;

use crate::error::{Error, Result as KmyResult};

/// Wraps the kube Client with domain-level helpers.
#[derive(Clone)]
pub struct KubeClient {
    client: Client,
}

impl KubeClient {
    /// Connect to Kubernetes using optional kubeconfig path.
    ///
    /// Falls back to in-cluster config, then to `~/.kube/config`.
    pub async fn new(kubeconfig_path: Option<std::path::PathBuf>) -> KmyResult<Self> {
        let config = if let Some(path) = kubeconfig_path {
            let kubeconfig = kube::config::Kubeconfig::read_from(path)
                .map_err(|e| Error::Internal(e.to_string()))?;
            Config::from_custom_kubeconfig(kubeconfig, &Default::default())
                .await
                .map_err(|e| Error::Internal(e.to_string()))?
        } else {
            Config::infer()
                .await
                .map_err(|e| Error::Internal(e.to_string()))?
        };

        let client = Client::try_from(config)?;
        info!("Connected to Kubernetes cluster");
        Ok(Self { client })
    }

    /// Test that the cluster is reachable.
    pub async fn health_check(&self) -> KmyResult<()> {
        self.client.apiserver_version().await.map_err(Error::from)?;
        Ok(())
    }

    /// Return a reference to the underlying kube client.
    pub(crate) fn client(&self) -> &Client {
        &self.client
    }

    #[cfg(test)]
    pub(crate) fn from_client(client: Client) -> Self {
        Self { client }
    }
}

/// Return the age in whole seconds since `ts`.
pub(crate) fn age_from_timestamp(ts: k8s_openapi::jiff::Timestamp) -> i64 {
    k8s_openapi::jiff::Timestamp::now()
        .duration_since(ts)
        .as_secs()
}

/// Return the age of a Kubernetes resource in whole seconds since creation, or `0` if unset.
pub(crate) fn age_secs<R: kube::ResourceExt>(resource: &R) -> i64 {
    resource
        .creation_timestamp()
        .map(|ts| age_from_timestamp(ts.0))
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    // Integration tests require a running cluster; skip in CI unless KUBECONFIG is set.
}
