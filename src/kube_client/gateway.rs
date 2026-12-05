//! Gateway API summaries (Gateway and HTTPRoute).
//!
//! The Gateway API ships as CRDs, so there are no `k8s_openapi` types: these
//! objects are read through the dynamic client and parsed from JSON. A cluster
//! without the API answers 404, which surfaces as `None` so the UI can hide the
//! tab instead of reporting an error.

use kube::core::DynamicObject;
use kube::core::GroupVersionKind;
use kube::discovery::ApiResource;
use kube::{Api, ResourceExt};
use serde::{Deserialize, Serialize};
use tracing::instrument;

use super::KubeClient;
use crate::error::{Error, Result};

const GROUP: &str = "gateway.networking.k8s.io";

/// Summary of a Gateway.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GatewaySummary {
    pub name: String,
    pub namespace: String,
    pub class: Option<String>,
    /// Listeners as `HTTP:80 example.com`.
    pub listeners: Vec<String>,
    /// Addresses assigned by the controller.
    pub addresses: Vec<String>,
    pub age_secs: i64,
}

/// Summary of an HTTPRoute.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HttpRouteSummary {
    pub name: String,
    pub namespace: String,
    pub hostnames: Vec<String>,
    /// Parent gateways as `namespace/name`.
    pub parents: Vec<String>,
    /// Backends as `service:port`.
    pub backends: Vec<String>,
    pub rule_count: usize,
    pub age_secs: i64,
}

impl KubeClient {
    /// List Gateways; `None` when the Gateway API is not installed.
    #[instrument(skip(self))]
    pub async fn list_gateways(&self) -> Result<Option<Vec<GatewaySummary>>> {
        let Some(items) = self.list_dynamic("Gateway", "gateways").await? else {
            return Ok(None);
        };
        Ok(Some(items.into_iter().map(gateway_to_summary).collect()))
    }

    /// List HTTPRoutes; `None` when the Gateway API is not installed.
    #[instrument(skip(self))]
    pub async fn list_http_routes(&self) -> Result<Option<Vec<HttpRouteSummary>>> {
        let Some(items) = self.list_dynamic("HTTPRoute", "httproutes").await? else {
            return Ok(None);
        };
        Ok(Some(items.into_iter().map(http_route_to_summary).collect()))
    }

    /// Fetch a custom resource, trying the versions the Gateway API has shipped
    /// in (v1 first, then v1beta1).
    async fn list_dynamic(&self, kind: &str, plural: &str) -> Result<Option<Vec<DynamicObject>>> {
        for version in ["v1", "v1beta1"] {
            let resource = ApiResource::from_gvk_with_plural(
                &GroupVersionKind::gvk(GROUP, version, kind),
                plural,
            );
            let api: Api<DynamicObject> = Api::all_with(self.client().clone(), &resource);
            match api.list(&Default::default()).await {
                Ok(list) => return Ok(Some(list.items)),
                // Missing version: try the next one, then conclude "not installed".
                Err(kube::Error::Api(response)) if response.code == 404 => continue,
                Err(error) => return Err(Error::from(error)),
            }
        }
        Ok(None)
    }
}

fn gateway_to_summary(gateway: DynamicObject) -> GatewaySummary {
    let name = gateway.name_any();
    let namespace = gateway.namespace().unwrap_or_default();
    let age_secs = super::age_secs(&gateway);

    let spec = gateway.data.get("spec");
    let class = spec
        .and_then(|spec| spec.get("gatewayClassName"))
        .and_then(|value| value.as_str())
        .map(str::to_string);

    let listeners = spec
        .and_then(|spec| spec.get("listeners"))
        .and_then(|value| value.as_array())
        .map(|listeners| listeners.iter().map(listener_text).collect())
        .unwrap_or_default();

    let addresses = gateway
        .data
        .get("status")
        .and_then(|status| status.get("addresses"))
        .and_then(|value| value.as_array())
        .map(|addresses| {
            addresses
                .iter()
                .filter_map(|address| address.get("value").and_then(|value| value.as_str()))
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();

    GatewaySummary {
        name,
        namespace,
        class,
        listeners,
        addresses,
        age_secs,
    }
}

fn listener_text(listener: &serde_json::Value) -> String {
    let protocol = listener
        .get("protocol")
        .and_then(|value| value.as_str())
        .unwrap_or("?");
    let port = listener
        .get("port")
        .and_then(|value| value.as_i64())
        .map(|port| port.to_string())
        .unwrap_or_else(|| "?".to_string());
    let hostname = listener
        .get("hostname")
        .and_then(|value| value.as_str())
        .unwrap_or_default();
    if hostname.is_empty() {
        format!("{protocol}:{port}")
    } else {
        format!("{protocol}:{port} {hostname}")
    }
}

fn http_route_to_summary(route: DynamicObject) -> HttpRouteSummary {
    let name = route.name_any();
    let namespace = route.namespace().unwrap_or_default();
    let age_secs = super::age_secs(&route);

    let spec = route.data.get("spec");
    let hostnames = string_array(spec.and_then(|spec| spec.get("hostnames"))).unwrap_or_default();

    let parents = spec
        .and_then(|spec| spec.get("parentRefs"))
        .and_then(|value| value.as_array())
        .map(|refs| {
            refs.iter()
                .filter_map(|reference| {
                    let name = reference.get("name")?.as_str()?;
                    let parent_namespace = reference
                        .get("namespace")
                        .and_then(|value| value.as_str())
                        .unwrap_or(&namespace);
                    Some(format!("{parent_namespace}/{name}"))
                })
                .collect()
        })
        .unwrap_or_default();

    let mut backends = Vec::new();
    let rules = spec
        .and_then(|spec| spec.get("rules"))
        .and_then(|value| value.as_array());
    if let Some(rules) = rules {
        for rule in rules {
            if let Some(refs) = rule.get("backendRefs").and_then(|value| value.as_array()) {
                for reference in refs {
                    let Some(name) = reference.get("name").and_then(|value| value.as_str()) else {
                        continue;
                    };
                    let backend = match reference.get("port").and_then(|value| value.as_i64()) {
                        Some(port) => format!("{name}:{port}"),
                        None => name.to_string(),
                    };
                    if !backends.contains(&backend) {
                        backends.push(backend);
                    }
                }
            }
        }
    }

    HttpRouteSummary {
        name,
        namespace,
        hostnames,
        parents,
        backends,
        rule_count: rules.map(|rules| rules.len()).unwrap_or(0),
        age_secs,
    }
}

fn string_array(value: Option<&serde_json::Value>) -> Option<Vec<String>> {
    let values = value?.as_array()?;
    Some(
        values
            .iter()
            .filter_map(|value| value.as_str())
            .map(str::to_string)
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn dynamic(data: serde_json::Value) -> DynamicObject {
        DynamicObject {
            types: None,
            metadata: kube::core::ObjectMeta {
                namespace: Some("default".to_string()),
                ..Default::default()
            },
            data,
        }
    }

    #[test]
    fn a_gateway_exposes_class_listeners_and_addresses() {
        let gateway = dynamic(json!({
            "spec": {
                "gatewayClassName": "cilium",
                "listeners": [
                    { "name": "http", "protocol": "HTTP", "port": 80 },
                    { "name": "https", "protocol": "HTTPS", "port": 443, "hostname": "shop.example.com" }
                ]
            },
            "status": { "addresses": [{ "type": "IPAddress", "value": "203.0.113.10" }] }
        }));

        let summary = gateway_to_summary(gateway);

        assert_eq!(summary.class.as_deref(), Some("cilium"));
        assert_eq!(
            summary.listeners,
            vec![
                "HTTP:80".to_string(),
                "HTTPS:443 shop.example.com".to_string()
            ]
        );
        assert_eq!(summary.addresses, vec!["203.0.113.10".to_string()]);
    }

    #[test]
    fn an_http_route_names_parents_hosts_and_backends() {
        let route = dynamic(json!({
            "spec": {
                "hostnames": ["shop.example.com"],
                "parentRefs": [{ "name": "public" }, { "name": "internal", "namespace": "edge" }],
                "rules": [
                    { "backendRefs": [{ "name": "web", "port": 80 }, { "name": "web", "port": 80 }] },
                    { "backendRefs": [{ "name": "api", "port": 8080 }] }
                ]
            }
        }));

        let summary = http_route_to_summary(route);

        assert_eq!(summary.hostnames, vec!["shop.example.com".to_string()]);
        assert_eq!(
            summary.parents,
            vec!["default/public".to_string(), "edge/internal".to_string()]
        );
        assert_eq!(
            summary.backends,
            vec!["web:80".to_string(), "api:8080".to_string()]
        );
        assert_eq!(summary.rule_count, 2);
    }
}
