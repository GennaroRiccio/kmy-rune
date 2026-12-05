//! Ingress and endpoint inspection.
//!
//! Ingresses say where traffic should go; EndpointSlices say which pods are
//! actually behind a Service. The two together answer the usual "why does this
//! host return 503?" question.

use std::collections::{BTreeMap, BTreeSet};

use k8s_openapi::api::discovery::v1::EndpointSlice;
use k8s_openapi::api::networking::v1::{Ingress, ServiceBackendPort};
use kube::{Api, ResourceExt};
use serde::{Deserialize, Serialize};
use tracing::instrument;

use super::KubeClient;
use crate::error::{Error, Result};

/// Where an Ingress rule sends traffic.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct IngressBackend {
    /// Service name, when the backend is a service (the usual case).
    pub service: Option<String>,
    /// Port exactly as written in the spec: a number or a port name.
    pub port: String,
}

impl IngressBackend {
    fn from_spec(backend: &k8s_openapi::api::networking::v1::IngressBackend) -> Self {
        let service = backend.service.as_ref().map(|s| s.name.clone());
        let port = backend
            .service
            .as_ref()
            .and_then(|s| s.port.as_ref())
            .map(format_port)
            .unwrap_or_default();
        Self { service, port }
    }
}

/// One host/path pair and the backend it routes to.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IngressRuleSummary {
    /// Host name, or `*` when the rule matches any host.
    pub host: String,
    pub path: String,
    pub path_type: String,
    pub backend: IngressBackend,
}

/// Summary of a Kubernetes Ingress.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IngressSummary {
    pub name: String,
    pub namespace: String,
    pub class: Option<String>,
    pub hosts: Vec<String>,
    pub rules: Vec<IngressRuleSummary>,
    /// Backend used when no rule matches.
    pub default_backend: Option<IngressBackend>,
    /// Hosts covered by a TLS entry.
    pub tls_hosts: Vec<String>,
    /// Load balancer address, once the controller has assigned one.
    pub address: Option<String>,
    pub age_secs: i64,
    pub annotations: BTreeMap<String, String>,
}

impl IngressSummary {
    /// Every service backend the ingress routes to, default included.
    pub fn backends(&self) -> impl Iterator<Item = &IngressBackend> {
        self.rules
            .iter()
            .map(|rule| &rule.backend)
            .chain(self.default_backend.iter())
    }

    /// Number of host/path rules.
    pub fn path_count(&self) -> usize {
        self.rules.len()
    }
}

/// Endpoints behind one Service, with their readiness.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct EndpointSummary {
    pub service: String,
    pub namespace: String,
    pub ready: usize,
    pub not_ready: usize,
    /// Distinct ports exposed by the slices, e.g. `http:8080/TCP`.
    pub ports: Vec<String>,
    pub age_secs: i64,
}

impl EndpointSummary {
    /// Addresses the Service can send traffic to right now.
    pub fn total(&self) -> usize {
        self.ready + self.not_ready
    }
}

impl KubeClient {
    /// List every Ingress in the cluster.
    #[instrument(skip(self))]
    pub async fn list_ingresses(&self) -> Result<Vec<IngressSummary>> {
        let api: Api<Ingress> = Api::all(self.client().clone());
        let items = api
            .list(&Default::default())
            .await
            .map_err(Error::from)?
            .items;
        Ok(items.into_iter().map(ingress_to_summary).collect())
    }

    /// Group every EndpointSlice in the cluster by the Service it belongs to.
    #[instrument(skip(self))]
    pub async fn list_endpoints(&self) -> Result<Vec<EndpointSummary>> {
        let api: Api<EndpointSlice> = Api::all(self.client().clone());
        let items = api
            .list(&Default::default())
            .await
            .map_err(Error::from)?
            .items;

        let mut grouped: BTreeMap<(String, String), EndpointSummary> = BTreeMap::new();
        for slice in items {
            let Some(service) = slice
                .metadata
                .labels
                .as_ref()
                .and_then(|labels| labels.get("kubernetes.io/service-name"))
                .cloned()
            else {
                continue;
            };
            let namespace = slice.namespace().unwrap_or_default();
            let entry = grouped
                .entry((namespace.clone(), service.clone()))
                .or_insert_with(|| EndpointSummary {
                    service,
                    namespace,
                    ready: 0,
                    not_ready: 0,
                    ports: Vec::new(),
                    age_secs: 0,
                });

            for endpoint in &slice.endpoints {
                // A nil `ready` means ready; only an explicit false is not.
                let ready = endpoint
                    .conditions
                    .as_ref()
                    .and_then(|c| c.ready)
                    .unwrap_or(true);
                if ready {
                    entry.ready += 1;
                } else {
                    entry.not_ready += 1;
                }
            }

            if let Some(ports) = &slice.ports {
                for port in ports {
                    if let Some(number) = port.port {
                        let label = match port.name.as_deref() {
                            Some(name) if !name.is_empty() => format!("{name}:{number}"),
                            _ => number.to_string(),
                        };
                        if !entry.ports.contains(&label) {
                            entry.ports.push(label);
                        }
                    }
                }
            }

            // The oldest slice approximates the age of the Service.
            entry.age_secs = entry.age_secs.max(super::age_secs(&slice));
        }

        Ok(grouped.into_values().collect())
    }
}

fn format_port(port: &ServiceBackendPort) -> String {
    match (&port.name, port.number) {
        (Some(name), _) => name.clone(),
        (None, Some(number)) => number.to_string(),
        (None, None) => String::new(),
    }
}

fn ingress_to_summary(ingress: Ingress) -> IngressSummary {
    let name = ingress.name_any();
    let namespace = ingress.namespace().unwrap_or_default();
    let spec = ingress.spec.as_ref();

    let class = spec.and_then(|s| s.ingress_class_name.clone()).or_else(|| {
        ingress
            .metadata
            .annotations
            .as_ref()
            .and_then(|a| a.get("kubernetes.io/ingress.class").cloned())
    });

    let mut rules = Vec::new();
    let mut hosts = Vec::new();
    for rule in spec.and_then(|s| s.rules.as_ref()).into_iter().flatten() {
        let host = rule.host.clone().unwrap_or_else(|| "*".to_string());
        if !hosts.contains(&host) {
            hosts.push(host.clone());
        }
        for path in rule.http.as_ref().map(|h| &h.paths).into_iter().flatten() {
            rules.push(IngressRuleSummary {
                host: host.clone(),
                path: path.path.clone().unwrap_or_else(|| "/".to_string()),
                path_type: path.path_type.clone(),
                backend: IngressBackend::from_spec(&path.backend),
            });
        }
    }

    let default_backend = spec
        .and_then(|s| s.default_backend.as_ref())
        .map(IngressBackend::from_spec);

    let tls_hosts = spec
        .and_then(|s| s.tls.as_ref())
        .map(|entries| {
            entries
                .iter()
                .flat_map(|tls| tls.hosts.clone().unwrap_or_default())
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect()
        })
        .unwrap_or_default();

    let address = ingress
        .status
        .as_ref()
        .and_then(|s| s.load_balancer.as_ref())
        .and_then(|lb| lb.ingress.as_ref())
        .and_then(|entries| entries.first())
        .and_then(|entry| entry.ip.clone().or_else(|| entry.hostname.clone()));

    IngressSummary {
        name,
        namespace,
        class,
        hosts,
        rules,
        default_backend,
        tls_hosts,
        address,
        age_secs: super::age_secs(&ingress),
        annotations: ingress.metadata.annotations.unwrap_or_default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn backend(
        name: &str,
        port: ServiceBackendPort,
    ) -> k8s_openapi::api::networking::v1::IngressBackend {
        k8s_openapi::api::networking::v1::IngressBackend {
            service: Some(k8s_openapi::api::networking::v1::IngressServiceBackend {
                name: name.to_string(),
                port: Some(port),
            }),
            resource: None,
        }
    }

    #[test]
    fn ingress_rules_and_hosts_are_extracted() {
        let ingress = Ingress {
            metadata: kube::api::ObjectMeta {
                name: Some("web".to_string()),
                namespace: Some("prod".to_string()),
                ..Default::default()
            },
            spec: Some(k8s_openapi::api::networking::v1::IngressSpec {
                ingress_class_name: Some("nginx".to_string()),
                rules: Some(vec![k8s_openapi::api::networking::v1::IngressRule {
                    host: Some("app.example.com".to_string()),
                    http: Some(k8s_openapi::api::networking::v1::HTTPIngressRuleValue {
                        paths: vec![
                            k8s_openapi::api::networking::v1::HTTPIngressPath {
                                path: Some("/api".to_string()),
                                path_type: "Prefix".to_string(),
                                backend: backend(
                                    "api",
                                    ServiceBackendPort {
                                        name: None,
                                        number: Some(80),
                                    },
                                ),
                            },
                            k8s_openapi::api::networking::v1::HTTPIngressPath {
                                path: Some("/".to_string()),
                                path_type: "Prefix".to_string(),
                                backend: backend(
                                    "web",
                                    ServiceBackendPort {
                                        name: Some("http".to_string()),
                                        number: None,
                                    },
                                ),
                            },
                        ],
                    }),
                }]),
                tls: Some(vec![k8s_openapi::api::networking::v1::IngressTLS {
                    hosts: Some(vec!["app.example.com".to_string()]),
                    secret_name: Some("app-tls".to_string()),
                }]),
                ..Default::default()
            }),
            status: None,
        };

        let summary = ingress_to_summary(ingress);

        assert_eq!(summary.hosts, vec!["app.example.com"]);
        assert_eq!(summary.path_count(), 2);
        assert_eq!(summary.rules[0].backend.port, "80");
        assert_eq!(summary.rules[1].backend.port, "http");
        assert_eq!(summary.tls_hosts, vec!["app.example.com"]);
        assert_eq!(summary.class.as_deref(), Some("nginx"));
        assert_eq!(summary.backends().count(), 2);
    }

    #[test]
    fn a_rule_without_host_matches_everything() {
        let ingress = Ingress {
            metadata: kube::api::ObjectMeta {
                name: Some("catch-all".to_string()),
                ..Default::default()
            },
            spec: Some(k8s_openapi::api::networking::v1::IngressSpec {
                rules: Some(vec![k8s_openapi::api::networking::v1::IngressRule {
                    host: None,
                    http: Some(k8s_openapi::api::networking::v1::HTTPIngressRuleValue {
                        paths: vec![k8s_openapi::api::networking::v1::HTTPIngressPath {
                            path: None,
                            path_type: "Prefix".to_string(),
                            backend: backend(
                                "web",
                                ServiceBackendPort {
                                    name: None,
                                    number: Some(80),
                                },
                            ),
                        }],
                    }),
                }]),
                ..Default::default()
            }),
            status: None,
        };

        let summary = ingress_to_summary(ingress);

        assert_eq!(summary.hosts, vec!["*"]);
        assert_eq!(summary.rules[0].path, "/");
    }
}
