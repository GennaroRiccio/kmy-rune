//! Service and namespace operations.

use k8s_openapi::api::core::v1::{Namespace, Service};
use kube::{Api, ResourceExt};
use serde::{Deserialize, Serialize};
use tracing::instrument;

use super::KubeClient;
use crate::error::{Error, Result};

/// Summary of a Kubernetes Service.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServiceSummary {
    pub name: String,
    pub namespace: String,
    pub service_type: String,
    pub cluster_ip: Option<String>,
    pub external_ip: Option<String>,
    pub ports: Vec<ServicePort>,
    pub selector: std::collections::BTreeMap<String, String>,
    pub age_secs: i64,
}

/// Service port mapping.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServicePort {
    pub name: Option<String>,
    pub port: i32,
    pub target_port: Option<String>,
    pub node_port: Option<i32>,
    pub protocol: String,
}

impl KubeClient {
    /// List services in a namespace.
    #[instrument(skip(self))]
    pub async fn list_services(&self, namespace: Option<&str>) -> Result<Vec<ServiceSummary>> {
        let items: Vec<Service> = match namespace {
            Some(ns) => {
                let api: Api<Service> = Api::namespaced(self.client().clone(), ns);
                api.list(&Default::default())
                    .await
                    .map_err(Error::KubeClient)?
                    .items
            }
            None => {
                let api: Api<Service> = Api::all(self.client().clone());
                api.list(&Default::default())
                    .await
                    .map_err(Error::KubeClient)?
                    .items
            }
        };
        Ok(items.into_iter().map(service_to_summary).collect())
    }

    /// List all namespaces.
    #[instrument(skip(self))]
    pub async fn list_namespaces(&self) -> Result<Vec<String>> {
        let api: Api<Namespace> = Api::all(self.client().clone());
        let ns = api
            .list(&Default::default())
            .await
            .map_err(Error::KubeClient)?;
        Ok(ns.items.iter().map(|n| n.name_any()).collect())
    }
}

fn service_to_summary(svc: Service) -> ServiceSummary {
    let name = svc.name_any();
    let namespace = svc.namespace().unwrap_or_default();

    let spec = svc.spec.as_ref();
    let status = svc.status.as_ref();

    let service_type = spec
        .and_then(|s| s.type_.as_deref())
        .unwrap_or("ClusterIP")
        .to_string();

    let cluster_ip = spec.and_then(|s| s.cluster_ip.clone());

    let external_ip = status
        .and_then(|s| s.load_balancer.as_ref())
        .and_then(|lb| lb.ingress.as_ref())
        .and_then(|ingresses| ingresses.first())
        .and_then(|i| i.ip.clone().or_else(|| i.hostname.clone()));

    let ports = spec
        .and_then(|s| s.ports.as_ref())
        .map(|ps| {
            ps.iter()
                .map(|p| ServicePort {
                    name: p.name.clone(),
                    port: p.port,
                    target_port: p.target_port.as_ref().map(|tp| format!("{tp:?}")),
                    node_port: p.node_port,
                    protocol: p.protocol.clone().unwrap_or_else(|| "TCP".to_string()),
                })
                .collect()
        })
        .unwrap_or_default();

    let selector = spec.and_then(|s| s.selector.clone()).unwrap_or_default();

    let age_secs = svc
        .creation_timestamp()
        .map(|ts| (chrono::Utc::now() - ts.0).num_seconds())
        .unwrap_or(0);

    ServiceSummary {
        name,
        namespace,
        service_type,
        cluster_ip,
        external_ip,
        ports,
        selector,
        age_secs,
    }
}
