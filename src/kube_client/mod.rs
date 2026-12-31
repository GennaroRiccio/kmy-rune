//! Kubernetes client abstraction layer.
//!
//! Wraps `kube-rs` to provide domain-specific methods for the UI.

pub mod calico;
pub mod cilium;
pub mod deployments;
pub mod events;
pub mod exec;
pub mod gateway;
pub mod logs;
pub mod manifest;
pub mod namespaces;
pub mod networking;
pub mod networkpolicies;
pub mod nodes;
pub mod pods;
pub mod resources;
pub mod services;
pub mod volumes;

use kube::{Client, Config};
use tracing::info;

use crate::error::{Error, Result as KmyResult};

/// Wraps the kube Client with domain-level helpers.
#[derive(Clone)]
pub struct KubeClient {
    client: Client,
    pub(crate) server: String,
    pub(crate) context: Option<String>,
    pub(crate) contexts: Vec<String>,
}

impl KubeClient {
    /// Connect to Kubernetes using optional kubeconfig path.
    ///
    /// Uses the current context unless the application specifies one.
    pub async fn new(kubeconfig_path: Option<std::path::PathBuf>) -> KmyResult<Self> {
        Self::for_context(kubeconfig_path.as_deref(), None).await
    }

    pub(crate) async fn for_context(
        path: Option<&std::path::Path>,
        requested: Option<&str>,
    ) -> KmyResult<Self> {
        use kube::config::{KubeConfigOptions, Kubeconfig};
        let source = match path {
            Some(p) if std::env::var_os("KUBECONFIG").as_deref() != Some(p.as_os_str()) => {
                Kubeconfig::read_from(p)
            }
            _ => Kubeconfig::read(),
        };
        let (config, context, contexts) = match source {
            Ok(file) => {
                let context = requested
                    .map(str::to_owned)
                    .or_else(|| file.current_context.clone());
                let mut names: Vec<_> = file.contexts.iter().map(|c| c.name.clone()).collect();
                names.sort();
                names.dedup();
                let options = KubeConfigOptions {
                    context: context.clone(),
                    ..Default::default()
                };
                let config = Config::from_custom_kubeconfig(file, &options)
                    .await
                    .map_err(|e| Error::Internal(e.to_string()))?;
                (config, context, names)
            }
            Err(_) if path.is_none() && requested.is_none() => (
                Config::infer()
                    .await
                    .map_err(|e| Error::Internal(e.to_string()))?,
                None,
                vec![],
            ),
            Err(e) => return Err(Error::Internal(e.to_string())),
        };

        let server = config
            .cluster_url
            .authority()
            .map(ToString::to_string)
            .unwrap_or_default();
        let client = Client::try_from(config)?;
        info!("Connected to Kubernetes cluster");
        Ok(Self {
            client,
            server,
            context,
            contexts,
        })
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
        Self {
            client,
            server: "test".into(),
            contexts: vec![],
            context: None,
        }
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
