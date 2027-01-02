//! Cilium summaries (nodes, endpoints, identities, policies, pools and
//! agent configuration) for the Cilium overview.
//!
//! Cilium exposes its public resources directly as `cilium.io` CRDs. Reads
//! use the dynamic client so optional CRDs (and unstable `v2alpha1` kinds)
//! can be absent without breaking the rest of the snapshot. Supported CRDs
//! are written through the shared dry-run manifest CRUD path in `manifest.rs`.

use std::collections::BTreeMap;

use kube::core::{ApiResource, DynamicObject, GroupVersionKind};
use kube::{Api, ResourceExt};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tracing::instrument;

use super::KubeClient;
use crate::error::{Error, Result};

const CILIUM_GROUP: &str = "cilium.io";

/// Read-only configuration parsed from the `kube-system/cilium-config` ConfigMap.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CiliumConfig {
    pub cluster_name: Option<String>,
    pub cluster_id: Option<String>,
    pub cni_chaining_mode: Option<String>,
    pub routing_mode: Option<String>,
    pub ipam: Option<String>,
    pub kube_proxy_replacement: Option<String>,
    pub tunnel_protocol: Option<String>,
    pub hubble_enabled: Option<String>,
    pub ipv4_masquerade: Option<String>,
}

/// One Cilium node and the IPAM pools assigned to it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CiliumNodeSummary {
    pub name: String,
    pub addresses: Vec<String>,
    pub pod_cidrs: Vec<String>,
    pub ipam_pools: usize,
    /// IPv4 and IPv6 addresses reported as in use by the node IPAM status.
    pub ipam_used: usize,
    /// Pod CIDRs whose IPAM status is `depleted`.
    pub depleted_pod_cidrs: Vec<String>,
    /// Operator-reported IPAM error from `status.ipam.operator-status.error`.
    pub operator_error: Option<String>,
    pub age_secs: i64,
}

/// One Cilium endpoint (a managed pod).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CiliumEndpointSummary {
    pub name: String,
    pub namespace: String,
    pub id: Option<i64>,
    pub identity_id: Option<i64>,
    pub identity_labels: usize,
    pub state: Option<String>,
    pub ipv4: Option<String>,
    pub node: Option<String>,
    pub age_secs: i64,
}

/// One Cilium network policy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CiliumPolicySummary {
    pub kind: String,
    pub namespace: Option<String>,
    pub name: String,
    pub selector: Option<String>,
    pub ingress: usize,
    pub egress: usize,
    pub ingress_deny: usize,
    pub egress_deny: usize,
    #[serde(default)]
    pub specs: Vec<CiliumPolicySpec>,
    pub age_secs: i64,
}

impl CiliumPolicySummary {
    pub fn id(&self) -> String {
        match &self.namespace {
            Some(ns) => format!("{}-{ns}/{}", self.kind, self.name),
            None => format!("{}-{}", self.kind, self.name),
        }
    }
}

/// Keep each target and its enforcement settings together, including in `specs`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CiliumPolicySpec {
    pub endpoint_selector: Option<String>,
    pub node_selector: Option<String>,
    pub description: Option<String>,
    pub ingress: CiliumDirection,
    pub egress: CiliumDirection,
    pub has_fqdns: bool,
    pub has_l7: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CiliumDirection {
    pub allow: Vec<String>,
    pub deny: Vec<String>,
    pub enable_default_deny: Option<bool>,
}

impl CiliumDirection {
    pub fn default_deny(&self) -> bool {
        self.enable_default_deny
            .unwrap_or(!self.allow.is_empty() || !self.deny.is_empty())
    }
}

/// One `CiliumCIDRGroup`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CiliumCidrGroupSummary {
    pub name: String,
    pub cidrs: Vec<String>,
    pub age_secs: i64,
}

/// One Cilium IP pool (`CiliumPodIPPool` or `CiliumLoadBalancerIPPool`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CiliumPoolSummary {
    pub kind: String,
    pub name: String,
    pub cidrs: Vec<String>,
    pub detail: Option<String>,
    pub age_secs: i64,
}

/// One `CiliumL2AnnouncementPolicy`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CiliumL2AnnouncementSummary {
    pub name: String,
    pub interfaces: Vec<String>,
    pub load_balancer_ips: bool,
    pub external_ips: bool,
    pub age_secs: i64,
}

/// Read-only snapshot of the Cilium installation and its resources.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CiliumSnapshot {
    pub config: Option<CiliumConfig>,
    pub nodes: Vec<CiliumNodeSummary>,
    pub endpoints: Vec<CiliumEndpointSummary>,
    pub identity_count: usize,
    pub policies: Vec<CiliumPolicySummary>,
    pub cidr_groups: Vec<CiliumCidrGroupSummary>,
    pub pod_ip_pools: Vec<CiliumPoolSummary>,
    pub lb_ip_pools: Vec<CiliumPoolSummary>,
    pub l2_announcement_policies: Vec<CiliumL2AnnouncementSummary>,
    /// Cilium kinds whose CRD was served and listed successfully.
    #[serde(default)]
    pub available_kinds: Vec<String>,
    /// Optional Cilium resources skipped because the API refused or failed them.
    #[serde(default)]
    pub access_warnings: Vec<String>,
}

impl CiliumSnapshot {
    pub fn kind_available(&self, kind: &str) -> bool {
        self.available_kinds
            .iter()
            .any(|available| available == kind)
    }
}

impl KubeClient {
    /// Load the read-only Cilium snapshot; `None` when Cilium is not installed.
    ///
    /// `CiliumNode` and `CiliumNetworkPolicy` are used to detect Cilium. A
    /// missing CRD (404) is treated as absent. If neither core resource is
    /// readable the error is returned, so a permission problem is not mistaken
    /// for an absent installation. Once Cilium is detected, optional or
    /// refused resources are skipped and recorded in `access_warnings`.
    #[instrument(skip(self))]
    pub async fn list_cilium(&self) -> Result<Option<CiliumSnapshot>> {
        let nodes_result = self
            .list_cilium_resource("v2", "CiliumNode", "ciliumnodes")
            .await;
        let policies_result = self
            .list_cilium_resource("v2", "CiliumNetworkPolicy", "ciliumnetworkpolicies")
            .await;
        if !matches!(&nodes_result, Ok(Some(_))) && !matches!(&policies_result, Ok(Some(_))) {
            return match (nodes_result, policies_result) {
                (Err(error), _) | (_, Err(error)) => Err(error),
                _ => Ok(None),
            };
        }

        let mut access_warnings = Vec::new();
        let mut available_kinds = Vec::new();

        let nodes = absorb_cilium_list(
            "CiliumNode",
            nodes_result,
            &mut access_warnings,
            &mut available_kinds,
        );
        let network_policies = absorb_cilium_list(
            "CiliumNetworkPolicy",
            policies_result,
            &mut access_warnings,
            &mut available_kinds,
        );
        let cluster_policies = absorb_cilium_list(
            "CiliumClusterwideNetworkPolicy",
            self.list_cilium_resource(
                "v2",
                "CiliumClusterwideNetworkPolicy",
                "ciliumclusterwidenetworkpolicies",
            )
            .await,
            &mut access_warnings,
            &mut available_kinds,
        );
        let endpoints = absorb_cilium_list(
            "CiliumEndpoint",
            self.list_cilium_resource("v2", "CiliumEndpoint", "ciliumendpoints")
                .await,
            &mut access_warnings,
            &mut available_kinds,
        );
        let identities = absorb_cilium_list(
            "CiliumIdentity",
            self.list_cilium_resource("v2", "CiliumIdentity", "ciliumidentities")
                .await,
            &mut access_warnings,
            &mut available_kinds,
        );
        let cidr_groups = absorb_cilium_list(
            "CiliumCIDRGroup",
            self.list_cilium_resource("v2", "CiliumCIDRGroup", "ciliumcidrgroups")
                .await,
            &mut access_warnings,
            &mut available_kinds,
        );
        let pod_ip_pools = absorb_cilium_list(
            "CiliumPodIPPool",
            self.list_cilium_resource("v2alpha1", "CiliumPodIPPool", "ciliumpodippools")
                .await,
            &mut access_warnings,
            &mut available_kinds,
        );
        let lb_ip_pools = absorb_cilium_list(
            "CiliumLoadBalancerIPPool",
            self.list_cilium_resource(
                "v2",
                "CiliumLoadBalancerIPPool",
                "ciliumloadbalancerippools",
            )
            .await,
            &mut access_warnings,
            &mut available_kinds,
        );
        let l2_announcement_policies = absorb_cilium_list(
            "CiliumL2AnnouncementPolicy",
            self.list_cilium_resource(
                "v2alpha1",
                "CiliumL2AnnouncementPolicy",
                "ciliuml2announcementpolicies",
            )
            .await,
            &mut access_warnings,
            &mut available_kinds,
        );

        let config = match self.read_cilium_config().await {
            Ok(config) => config,
            Err(error) => {
                access_warnings.push(format!("Could not read cilium-config ConfigMap: {error}"));
                None
            }
        };

        let mut nodes: Vec<_> = nodes.into_iter().map(cilium_node_to_summary).collect();
        nodes.sort_by(|a, b| a.name.cmp(&b.name));
        let mut endpoints: Vec<_> = endpoints
            .into_iter()
            .map(cilium_endpoint_to_summary)
            .collect();
        endpoints.sort_by(|a, b| {
            a.namespace
                .cmp(&b.namespace)
                .then_with(|| a.name.cmp(&b.name))
        });
        let mut policies: Vec<_> =
            network_policies
                .into_iter()
                .map(|object| cilium_policy_to_summary("CiliumNetworkPolicy", object))
                .chain(cluster_policies.into_iter().map(|object| {
                    cilium_policy_to_summary("CiliumClusterwideNetworkPolicy", object)
                }))
                .collect();
        policies.sort_by(|a, b| {
            a.kind
                .cmp(&b.kind)
                .then_with(|| a.namespace.cmp(&b.namespace))
                .then_with(|| a.name.cmp(&b.name))
        });
        let mut cidr_groups: Vec<_> = cidr_groups
            .into_iter()
            .map(cilium_cidr_group_to_summary)
            .collect();
        cidr_groups.sort_by(|a, b| a.name.cmp(&b.name));
        let mut pod_ip_pools: Vec<_> = pod_ip_pools
            .into_iter()
            .map(cilium_pod_pool_to_summary)
            .collect();
        pod_ip_pools.sort_by(|a, b| a.name.cmp(&b.name));
        let mut lb_ip_pools: Vec<_> = lb_ip_pools
            .into_iter()
            .map(cilium_lb_pool_to_summary)
            .collect();
        lb_ip_pools.sort_by(|a, b| a.name.cmp(&b.name));
        let mut l2_announcement_policies: Vec<_> = l2_announcement_policies
            .into_iter()
            .map(cilium_l2_announcement_to_summary)
            .collect();
        l2_announcement_policies.sort_by(|a, b| a.name.cmp(&b.name));

        available_kinds.sort();
        available_kinds.dedup();

        Ok(Some(CiliumSnapshot {
            config,
            nodes,
            endpoints,
            identity_count: identities.len(),
            policies,
            cidr_groups,
            pod_ip_pools,
            lb_ip_pools,
            l2_announcement_policies,
            available_kinds,
            access_warnings,
        }))
    }

    async fn list_cilium_resource(
        &self,
        version: &str,
        kind: &str,
        plural: &str,
    ) -> Result<Option<Vec<DynamicObject>>> {
        let resource = ApiResource::from_gvk_with_plural(
            &GroupVersionKind::gvk(CILIUM_GROUP, version, kind),
            plural,
        );
        let api: Api<DynamicObject> = Api::all_with(self.client().clone(), &resource);
        match api.list(&Default::default()).await {
            Ok(list) => Ok(Some(list.items)),
            Err(kube::Error::Api(response)) if response.code == 404 => Ok(None),
            Err(error) => Err(Error::from(error)),
        }
    }

    async fn read_cilium_config(&self) -> Result<Option<CiliumConfig>> {
        let resource = ApiResource::from_gvk_with_plural(
            &GroupVersionKind::gvk("", "v1", "ConfigMap"),
            "configmaps",
        );
        let api: Api<DynamicObject> =
            Api::namespaced_with(self.client().clone(), "kube-system", &resource);
        let object = match api.get("cilium-config").await {
            Ok(object) => object,
            Err(kube::Error::Api(response)) if response.code == 404 => return Ok(None),
            Err(error) => return Err(Error::from(error)),
        };
        let data = object.data.get("data");
        Ok(Some(CiliumConfig {
            cluster_name: config_value(data, "cluster-name"),
            cluster_id: config_value(data, "cluster-id"),
            cni_chaining_mode: config_value(data, "cni-chaining-mode"),
            routing_mode: config_value(data, "routing-mode"),
            ipam: config_value(data, "ipam"),
            kube_proxy_replacement: config_value(data, "kube-proxy-replacement"),
            tunnel_protocol: config_value(data, "tunnel-protocol"),
            hubble_enabled: config_value(data, "enable-hubble"),
            ipv4_masquerade: config_value(data, "enable-ipv4-masquerade"),
        }))
    }
}

fn absorb_cilium_list<T>(
    kind: &str,
    result: Result<Option<Vec<T>>>,
    warnings: &mut Vec<String>,
    available_kinds: &mut Vec<String>,
) -> Vec<T> {
    match result {
        Ok(Some(items)) => {
            available_kinds.push(kind.to_owned());
            items
        }
        Ok(None) => Vec::new(),
        Err(error) => {
            warnings.push(format!("Could not list {kind}: {error}"));
            Vec::new()
        }
    }
}

fn config_value(data: Option<&Value>, key: &str) -> Option<String> {
    data?.get(key)?.as_str().map(str::to_owned)
}

fn str_at(value: Option<&Value>, key: &str) -> Option<String> {
    value?
        .get(key)?
        .as_str()
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

fn i64_at(value: Option<&Value>, key: &str) -> Option<i64> {
    value?.get(key)?.as_i64()
}

fn bool_at(value: Option<&Value>, key: &str) -> bool {
    value
        .and_then(|value| value.get(key))
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

fn strings_at(value: Option<&Value>, key: &str) -> Vec<String> {
    value
        .and_then(|value| value.get(key))
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

fn cilium_node_to_summary(object: DynamicObject) -> CiliumNodeSummary {
    let spec = object.data.get("spec");
    let mut addresses: Vec<String> = spec
        .and_then(|spec| spec.get("addresses"))
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|address| {
                    let ip = address.get("ip")?.as_str()?;
                    let kind = address
                        .get("type")
                        .and_then(Value::as_str)
                        .unwrap_or("address");
                    Some(format!("{kind}={ip}"))
                })
                .collect()
        })
        .unwrap_or_default();
    addresses.sort();
    let ipam = spec.and_then(|spec| spec.get("ipam"));
    let pod_cidrs = strings_at(ipam, "podCIDRs");
    let ipam_pools = ipam
        .and_then(|ipam| ipam.get("pools"))
        .and_then(Value::as_object)
        .map_or(0, |pools| pools.len());
    let status_ipam = object.data.get("status").and_then(|s| s.get("ipam"));
    let ipam_used = status_ipam
        .and_then(|ipam| ipam.get("used"))
        .and_then(Value::as_object)
        .map_or(0, |used| used.len())
        + status_ipam
            .and_then(|ipam| ipam.get("ipv6-used"))
            .and_then(Value::as_object)
            .map_or(0, |used| used.len());
    let mut depleted_pod_cidrs: Vec<String> = status_ipam
        .and_then(|ipam| ipam.get("pod-cidrs"))
        .and_then(Value::as_object)
        .map(|cidrs| {
            cidrs
                .iter()
                .filter(|(_, status)| {
                    status.get("status").and_then(Value::as_str) == Some("depleted")
                })
                .map(|(cidr, _)| cidr.clone())
                .collect()
        })
        .unwrap_or_default();
    depleted_pod_cidrs.sort();
    let operator_error = status_ipam
        .and_then(|ipam| ipam.get("operator-status"))
        .and_then(|status| str_at(Some(status), "error"));
    CiliumNodeSummary {
        name: object.name_any(),
        addresses,
        pod_cidrs,
        ipam_pools,
        ipam_used,
        depleted_pod_cidrs,
        operator_error,
        age_secs: super::age_secs(&object),
    }
}

fn cilium_endpoint_to_summary(object: DynamicObject) -> CiliumEndpointSummary {
    let status = object.data.get("status");
    let identity = status.and_then(|status| status.get("identity"));
    let networking = status.and_then(|status| status.get("networking"));
    let ipv4 = networking
        .and_then(|networking| networking.get("addressing"))
        .and_then(Value::as_array)
        .and_then(|addresses| addresses.first())
        .and_then(|address| str_at(Some(address), "ipv4"));
    CiliumEndpointSummary {
        name: object.name_any(),
        namespace: object.namespace().unwrap_or_default(),
        id: i64_at(status, "id"),
        identity_id: i64_at(identity, "id"),
        identity_labels: strings_at(identity, "labels").len(),
        state: str_at(status, "state"),
        ipv4,
        node: str_at(networking, "node"),
        age_secs: super::age_secs(&object),
    }
}

pub(crate) fn cilium_policy_to_summary(kind: &str, object: DynamicObject) -> CiliumPolicySummary {
    let specs: Vec<_> = object
        .data
        .get("spec")
        .into_iter()
        .chain(items(&object.data, "specs"))
        .filter(|s| s.is_object())
        .map(policy_spec)
        .collect();
    let selector = match specs.as_slice() {
        [] => None,
        [spec] => spec.endpoint_selector.clone().or_else(|| {
            spec.node_selector
                .as_ref()
                .map(|s| format!("nodeSelector: {s}"))
        }),
        many => Some(format!("{} specs", many.len())),
    };
    CiliumPolicySummary {
        kind: kind.into(),
        namespace: object.namespace(),
        name: object.name_any(),
        selector,
        ingress: specs.iter().map(|s| s.ingress.allow.len()).sum(),
        egress: specs.iter().map(|s| s.egress.allow.len()).sum(),
        ingress_deny: specs.iter().map(|s| s.ingress.deny.len()).sum(),
        egress_deny: specs.iter().map(|s| s.egress.deny.len()).sum(),
        specs,
        age_secs: super::age_secs(&object),
    }
}

fn items<'a>(object: &'a Value, key: &str) -> &'a [Value] {
    object
        .get(key)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
}

fn policy_spec(spec: &Value) -> CiliumPolicySpec {
    let direction = |key: &str, deny: &str| CiliumDirection {
        allow: items(spec, key).iter().map(rule_text).collect(),
        deny: items(spec, deny).iter().map(rule_text).collect(),
        enable_default_deny: spec["enableDefaultDeny"][key].as_bool(),
    };
    let egress = items(spec, "egress");
    CiliumPolicySpec {
        endpoint_selector: selector_string(spec.get("endpointSelector"), "endpoints"),
        node_selector: selector_string(spec.get("nodeSelector"), "nodes"),
        description: str_at(Some(spec), "description"),
        ingress: direction("ingress", "ingressDeny"),
        egress: direction("egress", "egressDeny"),
        has_fqdns: egress.iter().any(|r| !items(r, "toFQDNs").is_empty()),
        has_l7: items(spec, "ingress")
            .iter()
            .chain(egress)
            .flat_map(|r| items(r, "toPorts"))
            .any(|p| {
                ["http", "dns"]
                    .iter()
                    .any(|k| !items(&p["rules"], k).is_empty())
            }),
    }
}

fn rule_text(rule: &Value) -> String {
    let Some(fields) = rule.as_object() else {
        return "Invalid rule".into();
    };
    if fields.is_empty() {
        return "{} · empty entry; counts toward default-deny, matches no peers".into();
    }
    let mut parts = Vec::new();
    if fields.len() == 1 && !items(rule, "toPorts").is_empty() {
        parts.push("L3 all peers".into());
    }
    for (key, value) in fields {
        if matches!(key.as_str(), "fromEndpoints" | "toEndpoints")
            && value.as_array().is_some_and(Vec::is_empty)
        {
            parts.push(format!("L3 {key}: [] (no endpoints)"));
            continue;
        }
        if key == "authentication" {
            parts.push(format!("authentication: {}", match_fields(value)));
            continue;
        }
        if key == "icmps" && !items(rule, key).is_empty() {
            for icmp in items(rule, key) {
                for field in items(icmp, "fields") {
                    parts.push(format!("ICMP {}", match_fields(field)));
                }
            }
            continue;
        }
        if key == "toPorts" && !items(rule, key).is_empty() {
            parts.extend(items(rule, key).iter().map(port_group));
            continue;
        }
        let Some(entries) = value.as_array().filter(|a| !a.is_empty()) else {
            parts.push(format!("{key}: {value}"));
            continue;
        };
        let peers = entries
            .iter()
            .map(|v| {
                match key.as_str() {
                    "fromEndpoints" | "toEndpoints" => selector_string(Some(v), "endpoints"),
                    "fromNodes" | "toNodes" => selector_string(Some(v), "nodes"),
                    "fromCIDRSet" | "toCIDRSet" => {
                        let mut cidr = str_at(Some(v), "cidr")
                            .or_else(|| {
                                str_at(Some(v), "cidrGroupRef")
                                    .map(|name| format!("cidrGroupRef={name}"))
                            })
                            .or_else(|| {
                                selector_string(v.get("cidrGroupSelector"), "groups")
                                    .map(|s| format!("cidrGroupSelector={s}"))
                            })
                            .unwrap_or_else(|| v.to_string());
                        let except = strings_at(Some(v), "except");
                        if !except.is_empty() {
                            cidr.push_str(&format!(" except {}", except.join(", ")));
                        }
                        Some(cidr)
                    }
                    "toFQDNs" => Some(match_fields(v)),
                    _ => v.as_str().map(str::to_owned),
                }
                .unwrap_or_else(|| v.to_string())
            })
            .collect::<Vec<_>>();
        parts.push(format!("L3 {key}: {}", peers.join(" OR ")));
    }
    parts.join(" · ")
}

fn match_fields(value: &Value) -> String {
    let Some(fields) = value.as_object().filter(|o| !o.is_empty()) else {
        return value.to_string();
    };
    fields
        .iter()
        .map(|(key, v)| match v {
            Value::String(s) => format!("{key}={s}"),
            _ => format!("{key}={v}"),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn port_group(group: &Value) -> String {
    let ports = items(group, "ports")
        .iter()
        .map(|p| {
            let mut port = p
                .get("port")
                .map(|v| {
                    v.as_str()
                        .map(str::to_owned)
                        .unwrap_or_else(|| v.to_string())
                })
                .unwrap_or_else(|| "*".into());
            if let Some(end) = p["endPort"].as_u64().filter(|n| *n > 0) {
                port.push_str(&format!("-{end}"));
            }
            format!(
                "{port}/{}",
                p["protocol"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .unwrap_or("ANY")
            )
        })
        .collect::<Vec<_>>();
    let mut parts = vec![format!(
        "L4 {}",
        if ports.is_empty() {
            "unspecified ports".into()
        } else {
            ports.join(", ")
        }
    )];
    for protocol in ["http", "dns"] {
        let rules = items(&group["rules"], protocol);
        if !rules.is_empty() {
            let matches = rules
                .iter()
                .map(match_fields)
                .collect::<Vec<_>>()
                .join(" OR ");
            parts.push(format!("L7 {}: {matches}", protocol.to_uppercase()));
        }
    }
    for key in [
        "serverNames",
        "listener",
        "terminatingTLS",
        "originatingTLS",
    ] {
        if let Some(v) = group.get(key) {
            parts.push(format!("{key}: {v}"));
        }
    }
    format!("[{}]", parts.join(" · "))
}

fn selector_string(selector: Option<&Value>, subject: &str) -> Option<String> {
    let selector = selector?.as_object()?;
    let mut parts = Vec::new();
    if let Some(labels) = selector.get("matchLabels").and_then(Value::as_object) {
        let mut entries: BTreeMap<&str, &str> = BTreeMap::new();
        for (key, value) in labels {
            if let Some(value) = value.as_str() {
                entries.insert(key, value);
            }
        }
        parts.extend(
            entries
                .into_iter()
                .map(|(key, value)| format!("{key}={value}")),
        );
    }
    if let Some(expressions) = selector
        .get("matchExpressions")
        .and_then(Value::as_array)
        .filter(|expressions| !expressions.is_empty())
    {
        let rendered = expressions
            .iter()
            .filter_map(|expression| {
                let key = expression.get("key")?.as_str()?;
                let operator = expression
                    .get("operator")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let values = strings_at(Some(expression), "values");
                if values.is_empty() {
                    Some(format!("{key} {operator}"))
                } else {
                    Some(format!("{key} {operator} ({})", values.join(",")))
                }
            })
            .collect::<Vec<_>>()
            .join(", ");
        if !rendered.is_empty() {
            parts.push(format!("({rendered})"));
        }
    }
    if parts.is_empty() {
        Some(format!("{{}} (all {subject})"))
    } else {
        Some(parts.join(", "))
    }
}

fn cilium_cidr_group_to_summary(object: DynamicObject) -> CiliumCidrGroupSummary {
    let spec = object.data.get("spec");
    CiliumCidrGroupSummary {
        name: object.name_any(),
        cidrs: strings_at(spec, "externalCIDRs"),
        age_secs: super::age_secs(&object),
    }
}

fn cilium_pod_pool_to_summary(object: DynamicObject) -> CiliumPoolSummary {
    let spec = object.data.get("spec");
    let mut cidrs = Vec::new();
    let mut masks = Vec::new();
    for (family, label) in [("ipv4", "IPv4"), ("ipv6", "IPv6")] {
        let block = spec.and_then(|spec| spec.get(family));
        cidrs.extend(strings_at(block, "cidrs"));
        if let Some(mask) = i64_at(block, "maskSize") {
            masks.push(format!("{label} /{mask}"));
        }
    }
    CiliumPoolSummary {
        kind: "CiliumPodIPPool".into(),
        name: object.name_any(),
        cidrs,
        detail: (!masks.is_empty()).then(|| format!("mask {}", masks.join(", "))),
        age_secs: super::age_secs(&object),
    }
}

fn cilium_lb_pool_to_summary(object: DynamicObject) -> CiliumPoolSummary {
    let spec = object.data.get("spec");
    let cidrs = spec
        .and_then(|spec| spec.get("blocks"))
        .and_then(Value::as_array)
        .map(|blocks| {
            blocks
                .iter()
                .filter_map(|block| str_at(Some(block), "cidr"))
                .collect()
        })
        .unwrap_or_default();
    let disabled = bool_at(spec, "disabled");
    CiliumPoolSummary {
        kind: "CiliumLoadBalancerIPPool".into(),
        name: object.name_any(),
        cidrs,
        detail: disabled.then(|| "disabled".into()),
        age_secs: super::age_secs(&object),
    }
}

fn cilium_l2_announcement_to_summary(object: DynamicObject) -> CiliumL2AnnouncementSummary {
    let spec = object.data.get("spec");
    CiliumL2AnnouncementSummary {
        name: object.name_any(),
        interfaces: strings_at(spec, "interfaces"),
        load_balancer_ips: bool_at(spec, "loadBalancerIPs"),
        external_ips: bool_at(spec, "externalIPs"),
        age_secs: super::age_secs(&object),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    const LIST_REQUESTS: usize = 10;

    async fn respond_json(
        stream: &mut tokio::net::TcpStream,
        code: u16,
        reason: &str,
        body: &Value,
    ) {
        let body = body.to_string();
        let response = format!(
            "HTTP/1.1 {code} {reason}\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        stream.write_all(response.as_bytes()).await.unwrap();
    }

    fn status_body(code: u16, reason: &str, message: &str) -> Value {
        json!({
            "apiVersion": "v1",
            "kind": "Status",
            "metadata": {},
            "status": "Failure",
            "message": message,
            "reason": reason,
            "code": code
        })
    }

    fn list_body(api_version: &str, kind: &str, items: Vec<Value>) -> Value {
        json!({
            "apiVersion": api_version,
            "kind": format!("{kind}List"),
            "metadata": {},
            "items": items
        })
    }

    async fn read_request_path(stream: &mut BufReader<tokio::net::TcpStream>) -> String {
        let mut line = String::new();
        stream.read_line(&mut line).await.unwrap();
        let path = line
            .split_whitespace()
            .nth(1)
            .unwrap_or_default()
            .split('?')
            .next()
            .unwrap_or_default()
            .to_string();
        loop {
            line.clear();
            assert!(stream.read_line(&mut line).await.unwrap() > 0);
            if line == "\r\n" {
                break;
            }
        }
        path
    }

    fn dynamic(namespace: Option<&str>, data: Value) -> DynamicObject {
        let mut object = DynamicObject::new(
            data.get("metadata")
                .and_then(|metadata| metadata.get("name"))
                .and_then(Value::as_str)
                .unwrap_or("test"),
            &ApiResource::from_gvk_with_plural(
                &GroupVersionKind::gvk(CILIUM_GROUP, "v2", "CiliumNode"),
                "ciliumnodes",
            ),
        );
        object.metadata.namespace = namespace.map(str::to_owned);
        object.data = data;
        object
    }

    #[test]
    fn cilium_specs_keep_targets_and_direction_defaults_separate() {
        let p = cilium_policy_to_summary(
            "CiliumClusterwideNetworkPolicy",
            dynamic(
                None,
                json!({
                    "specs":[
                        {"endpointSelector":{}, "ingress":[], "egress":[{}]},
                        {"nodeSelector":{}, "ingressDeny":[{"fromEntities":["host","cluster"]}],
                         "egressDeny":[{"toCIDR":["192.0.2.0/24"]}],"enableDefaultDeny":{"egress":false}}
                    ]
                }),
            ),
        );
        assert_eq!(
            (p.ingress, p.egress, p.ingress_deny, p.egress_deny),
            (0, 1, 1, 1)
        );
        let first = &p.specs[0];
        assert!(!first.ingress.default_deny());
        assert!(first.egress.default_deny());
        assert!(first.egress.allow[0].contains("empty entry"));
        let second = &p.specs[1];
        assert_eq!(second.node_selector.as_deref(), Some("{} (all nodes)"));
        assert!(second.ingress.default_deny());
        assert!(second.ingress.deny[0].contains("host OR cluster"));
        assert!(!second.egress.default_deny());
        assert!(second.egress.deny[0].contains("192.0.2.0/24"));
    }

    #[test]
    fn cilium_rule_details_preserve_peer_and_port_groups() {
        let spec = policy_spec(&json!({
            "endpointSelector":{"matchExpressions":[{"key":"role","operator":"In","values":["web","api"]}]},
            "ingress":[{"fromEndpoints":[{"matchLabels":{"k8s:io.kubernetes.pod.namespace":"prod"}}],
                "toPorts":[{"ports":[{"port":"http","protocol":"TCP"}],"rules":{"http":[{"method":"GET","path":"/health"}]}},
                           {"ports":[{"port":"8000","endPort":8010}]}]},
                {"fromEndpoints":[],"toPorts":[{"ports":[{"port":"80"}]}]}],
            "egress":[{"toCIDRSet":[{"cidr":"10.0.0.0/8","except":["10.1.0.0/16"]},{"cidrGroupRef":"partners"}]},
                {"toFQDNs":[{"matchName":"example.org"},{"matchPattern":"*.example.org"}]},
                {"toPorts":[{"ports":[{"port":"53"}],"rules":{"dns":[{"matchPattern":"*"}]}}]}]
        }));
        assert!(spec.has_l7 && spec.has_fqdns);
        assert!(
            spec.endpoint_selector
                .unwrap()
                .contains("role In (web,api)")
        );
        for expected in [
            "k8s:io.kubernetes.pod.namespace=prod",
            "http/TCP · L7 HTTP",
            "method=GET",
            "path=/health",
            "] · [L4 8000-8010/ANY",
        ] {
            assert!(spec.ingress.allow[0].contains(expected));
        }
        assert!(!spec.ingress.allow[1].contains("all peers"));
        assert!(spec.egress.allow[0].contains("10.0.0.0/8 except 10.1.0.0/16"));
        assert!(spec.egress.allow[0].contains("cidrGroupRef=partners"));
        assert!(
            spec.egress.allow[1].contains("matchName=example.org OR matchPattern=*.example.org")
        );
        assert!(spec.egress.allow[2].contains("53/ANY · L7 DNS: matchPattern=*"));
    }

    #[test]
    fn summaries_parse_policy_pools_and_announcements() {
        let policy = cilium_policy_to_summary(
            "CiliumNetworkPolicy",
            dynamic(
                Some("prod"),
                json!({
                    "metadata": { "name": "allow-web" },
                    "spec": {
                        "endpointSelector": {
                            "matchLabels": { "role": "backend", "app": "web" }
                        },
                        "ingress": [{ "fromEndpoints": [] }],
                        "ingressDeny": [{}, {}],
                        "egress": [{}, {}, {}],
                        "egressDeny": []
                    }
                }),
            ),
        );
        assert_eq!(policy.kind, "CiliumNetworkPolicy");
        assert_eq!(policy.namespace.as_deref(), Some("prod"));
        assert_eq!(policy.selector.as_deref(), Some("app=web, role=backend"));
        assert_eq!((policy.ingress, policy.egress), (1, 3));
        assert_eq!((policy.ingress_deny, policy.egress_deny), (2, 0));

        let empty = cilium_policy_to_summary(
            "CiliumClusterwideNetworkPolicy",
            dynamic(None, json!({ "spec": { "endpointSelector": {} } })),
        );
        assert_eq!(empty.namespace, None);
        assert_eq!(empty.selector.as_deref(), Some("{} (all endpoints)"));

        let pod_pool = cilium_pod_pool_to_summary(dynamic(
            None,
            json!({
                "metadata": { "name": "blue" },
                "spec": {
                    "ipv4": { "cidrs": ["10.10.0.0/16"], "maskSize": 24 },
                    "ipv6": { "cidrs": ["fd00::/64"], "maskSize": 120 }
                }
            }),
        ));
        assert_eq!(pod_pool.kind, "CiliumPodIPPool");
        assert_eq!(pod_pool.cidrs, vec!["10.10.0.0/16", "fd00::/64"]);
        assert_eq!(pod_pool.detail.as_deref(), Some("mask IPv4 /24, IPv6 /120"));

        let lb_pool = cilium_lb_pool_to_summary(dynamic(
            None,
            json!({
                "metadata": { "name": "public" },
                "spec": {
                    "disabled": true,
                    "blocks": [{ "cidr": "192.0.2.0/24" }, { "cidr": "198.51.100.0/24" }]
                }
            }),
        ));
        assert_eq!(lb_pool.kind, "CiliumLoadBalancerIPPool");
        assert_eq!(lb_pool.cidrs, vec!["192.0.2.0/24", "198.51.100.0/24"]);
        assert_eq!(lb_pool.detail.as_deref(), Some("disabled"));

        let l2 = cilium_l2_announcement_to_summary(dynamic(
            None,
            json!({
                "metadata": { "name": "lan" },
                "spec": {
                    "interfaces": ["eth0", "eth1"],
                    "loadBalancerIPs": true,
                    "externalIPs": false
                }
            }),
        ));
        assert_eq!(l2.interfaces, vec!["eth0", "eth1"]);
        assert!(l2.load_balancer_ips);
        assert!(!l2.external_ips);

        let cidr_group = cilium_cidr_group_to_summary(dynamic(
            None,
            json!({
                "metadata": { "name": "partners" },
                "spec": { "externalCIDRs": ["203.0.113.0/24"] }
            }),
        ));
        assert_eq!(cidr_group.cidrs, vec!["203.0.113.0/24"]);
    }

    #[test]
    fn summaries_parse_nodes_and_endpoints() {
        let node = cilium_node_to_summary(dynamic(
            None,
            json!({
                "metadata": { "name": "worker-1" },
                "spec": {
                    "addresses": [
                        { "ip": "10.0.0.5", "type": "InternalIP" },
                        { "ip": "10.244.0.1", "type": "CiliumInternalIP" }
                    ],
                    "ipam": {
                        "podCIDRs": ["10.244.0.0/24"],
                        "pools": { "default": {} }
                    }
                },
                "status": {
                    "ipam": {
                        "used": {
                            "10.244.0.2": { "owner": "web-1" },
                            "10.244.0.3": { "owner": "web-2" }
                        },
                        "ipv6-used": { "fd00::1": { "owner": "web-1" } },
                        "pod-cidrs": {
                            "10.244.0.0/24": { "status": "in-use" },
                            "10.245.0.0/24": { "status": "depleted" }
                        },
                        "operator-status": { "error": "no more CIDRs" }
                    }
                }
            }),
        ));
        assert_eq!(node.name, "worker-1");
        assert_eq!(
            node.addresses,
            vec!["CiliumInternalIP=10.244.0.1", "InternalIP=10.0.0.5"]
        );
        assert_eq!(node.pod_cidrs, vec!["10.244.0.0/24"]);
        assert_eq!(node.ipam_pools, 1);
        assert_eq!(node.ipam_used, 3);
        assert_eq!(node.depleted_pod_cidrs, vec!["10.245.0.0/24"]);
        assert_eq!(node.operator_error.as_deref(), Some("no more CIDRs"));

        let endpoint = cilium_endpoint_to_summary(dynamic(
            Some("prod"),
            json!({
                "metadata": { "name": "web-0" },
                "status": {
                    "id": 41,
                    "identity": { "id": 51985, "labels": ["k8s:app=web", "k8s:role=web"] },
                    "state": "ready",
                    "networking": {
                        "node": "10.0.0.5",
                        "addressing": [{ "ipv4": "10.244.0.20" }]
                    }
                }
            }),
        ));
        assert_eq!(endpoint.name, "web-0");
        assert_eq!(endpoint.namespace, "prod");
        assert_eq!(endpoint.id, Some(41));
        assert_eq!(endpoint.identity_id, Some(51985));
        assert_eq!(endpoint.identity_labels, 2);
        assert_eq!(endpoint.state.as_deref(), Some("ready"));
        assert_eq!(endpoint.ipv4.as_deref(), Some("10.244.0.20"));
        assert_eq!(endpoint.node.as_deref(), Some("10.0.0.5"));
    }

    #[tokio::test]
    async fn cilium_is_absent_when_core_crds_return_404() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let client = kube::Client::try_from(kube::Config::new(url.parse().unwrap())).unwrap();
        let kube = KubeClient::from_client(client);
        let server = tokio::spawn(async move {
            for _ in 0..2 {
                let (socket, _) = listener.accept().await.unwrap();
                let mut stream = BufReader::new(socket);
                let _ = read_request_path(&mut stream).await;
                let body = status_body(404, "NotFound", "not found");
                respond_json(stream.get_mut(), 404, "Not Found", &body).await;
            }
        });

        assert_eq!(kube.list_cilium().await.unwrap(), None);
        server.await.unwrap();
    }

    #[tokio::test]
    async fn cilium_core_forbidden_is_an_error_not_absence() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let client = kube::Client::try_from(kube::Config::new(url.parse().unwrap())).unwrap();
        let kube = KubeClient::from_client(client);
        let server = tokio::spawn(async move {
            for _ in 0..2 {
                let (socket, _) = listener.accept().await.unwrap();
                let mut stream = BufReader::new(socket);
                let path = read_request_path(&mut stream).await;
                let body = status_body(403, "Forbidden", &format!("{path} is forbidden"));
                respond_json(stream.get_mut(), 403, "Forbidden", &body).await;
            }
        });

        let error = kube.list_cilium().await.unwrap_err().to_string();
        assert!(
            error.contains("403") || error.to_lowercase().contains("forbidden"),
            "{error}"
        );
        server.await.unwrap();
    }

    #[tokio::test]
    async fn cilium_snapshot_survives_partial_forbidden_resources() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let client = kube::Client::try_from(kube::Config::new(url.parse().unwrap())).unwrap();
        let kube = KubeClient::from_client(client);
        let server = tokio::spawn(async move {
            for _ in 0..LIST_REQUESTS {
                let (socket, _) = listener.accept().await.unwrap();
                let mut stream = BufReader::new(socket);
                let path = read_request_path(&mut stream).await;
                let (code, reason, body) = match path.as_str() {
                    "/apis/cilium.io/v2/ciliumnodes" => (
                        200,
                        "OK",
                        list_body(
                            "cilium.io/v2",
                            "CiliumNode",
                            vec![json!({
                                "metadata": { "name": "kind-control-plane" },
                                "spec": {
                                    "addresses": [{ "ip": "172.18.0.2", "type": "InternalIP" }],
                                    "ipam": { "podCIDRs": ["10.245.0.0/24"] }
                                }
                            })],
                        ),
                    ),
                    "/apis/cilium.io/v2/ciliumnetworkpolicies" => (
                        200,
                        "OK",
                        list_body(
                            "cilium.io/v2",
                            "CiliumNetworkPolicy",
                            vec![json!({
                                "metadata": { "name": "allow-dns", "namespace": "prod" },
                                "spec": {
                                    "endpointSelector": { "matchLabels": { "app": "web" } },
                                    "egress": [{}]
                                }
                            })],
                        ),
                    ),
                    "/apis/cilium.io/v2/ciliumcidrgroups"
                    | "/apis/cilium.io/v2/ciliumendpoints"
                    | "/apis/cilium.io/v2/ciliumidentities"
                    | "/apis/cilium.io/v2/ciliumloadbalancerippools"
                    | "/apis/cilium.io/v2/ciliumclusterwidenetworkpolicies"
                    | "/apis/cilium.io/v2alpha1/ciliumpodippools"
                    | "/apis/cilium.io/v2alpha1/ciliuml2announcementpolicies" => (
                        403,
                        "Forbidden",
                        status_body(403, "Forbidden", &format!("{path} is forbidden")),
                    ),
                    "/api/v1/namespaces/kube-system/configmaps/cilium-config" => (
                        200,
                        "OK",
                        json!({
                            "apiVersion": "v1",
                            "kind": "ConfigMap",
                            "metadata": { "name": "cilium-config", "namespace": "kube-system" },
                            "data": {
                                "cluster-name": "kind",
                                "cni-chaining-mode": "generic-veth",
                                "routing-mode": "native",
                                "ipam": "cluster-pool",
                                "kube-proxy-replacement": "false",
                                "enable-hubble": "true"
                            }
                        }),
                    ),
                    other => panic!("unexpected request path {other}"),
                };
                respond_json(stream.get_mut(), code, reason, &body).await;
            }
        });

        let snapshot = kube
            .list_cilium()
            .await
            .unwrap()
            .expect("core resources were readable");
        assert_eq!(snapshot.nodes.len(), 1);
        assert_eq!(snapshot.nodes[0].pod_cidrs, vec!["10.245.0.0/24"]);
        assert_eq!(snapshot.policies.len(), 1);
        assert_eq!(snapshot.policies[0].name, "allow-dns");
        assert_eq!(
            snapshot
                .config
                .as_ref()
                .and_then(|config| config.cni_chaining_mode.as_deref()),
            Some("generic-veth")
        );
        assert_eq!(
            snapshot
                .config
                .as_ref()
                .and_then(|config| config.hubble_enabled.as_deref()),
            Some("true")
        );
        assert!(snapshot.kind_available("CiliumNode"));
        assert!(!snapshot.kind_available("CiliumEndpoint"));
        assert_eq!(
            snapshot.access_warnings.len(),
            7,
            "{:?}",
            snapshot.access_warnings
        );
        for kind in [
            "CiliumClusterwideNetworkPolicy",
            "CiliumEndpoint",
            "CiliumIdentity",
            "CiliumCIDRGroup",
            "CiliumPodIPPool",
            "CiliumLoadBalancerIPPool",
            "CiliumL2AnnouncementPolicy",
        ] {
            assert!(
                snapshot
                    .access_warnings
                    .iter()
                    .any(|warning| warning.contains(kind)),
                "missing warning for {kind}: {:?}",
                snapshot.access_warnings
            );
        }
        server.await.unwrap();
    }

    #[tokio::test]
    async fn cilium_core_partial_forbidden_is_recorded_as_access_warning() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let client = kube::Client::try_from(kube::Config::new(url.parse().unwrap())).unwrap();
        let kube = KubeClient::from_client(client);
        let server = tokio::spawn(async move {
            for _ in 0..LIST_REQUESTS {
                let (socket, _) = listener.accept().await.unwrap();
                let mut stream = BufReader::new(socket);
                let path = read_request_path(&mut stream).await;
                let (code, reason, body) = match path.as_str() {
                    "/apis/cilium.io/v2/ciliumnodes" => (
                        200,
                        "OK",
                        list_body(
                            "cilium.io/v2",
                            "CiliumNode",
                            vec![json!({
                                "metadata": { "name": "node-1" },
                                "spec": {
                                    "addresses": [{ "ip": "10.0.0.5", "type": "InternalIP" }],
                                    "ipam": { "podCIDRs": ["10.244.0.0/24"] }
                                }
                            })],
                        ),
                    ),
                    "/apis/cilium.io/v2/ciliumnetworkpolicies" => (
                        403,
                        "Forbidden",
                        status_body(403, "Forbidden", "ciliumnetworkpolicies is forbidden"),
                    ),
                    "/api/v1/namespaces/kube-system/configmaps/cilium-config" => (
                        404,
                        "NotFound",
                        status_body(404, "NotFound", "cilium-config not found"),
                    ),
                    _ => (
                        404,
                        "NotFound",
                        status_body(404, "NotFound", "optional CRD not found"),
                    ),
                };
                respond_json(stream.get_mut(), code, reason, &body).await;
            }
        });

        let snapshot = kube
            .list_cilium()
            .await
            .unwrap()
            .expect("one readable core resource keeps Cilium available");
        assert_eq!(snapshot.nodes.len(), 1);
        assert!(snapshot.policies.is_empty());
        assert!(snapshot.config.is_none());
        assert_eq!(snapshot.available_kinds, vec!["CiliumNode"]);
        assert_eq!(
            snapshot.access_warnings.len(),
            1,
            "{:?}",
            snapshot.access_warnings
        );
        let warning = &snapshot.access_warnings[0];
        assert!(warning.contains("CiliumNetworkPolicy"), "{warning}");
        assert!(warning.contains("403"), "{warning}");
        assert!(
            warning.to_ascii_lowercase().contains("forbidden"),
            "{warning}"
        );
        server.await.unwrap();
    }

    #[tokio::test]
    async fn cilium_absent_alpha_kinds_are_skipped_and_config_refusal_warns() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let client = kube::Client::try_from(kube::Config::new(url.parse().unwrap())).unwrap();
        let kube = KubeClient::from_client(client);
        let server = tokio::spawn(async move {
            for _ in 0..LIST_REQUESTS {
                let (socket, _) = listener.accept().await.unwrap();
                let mut stream = BufReader::new(socket);
                let path = read_request_path(&mut stream).await;
                let (code, reason, body) = match path.as_str() {
                    "/apis/cilium.io/v2/ciliumnodes" => {
                        (200, "OK", list_body("cilium.io/v2", "CiliumNode", vec![]))
                    }
                    "/apis/cilium.io/v2/ciliumnetworkpolicies" => (
                        200,
                        "OK",
                        list_body("cilium.io/v2", "CiliumNetworkPolicy", vec![]),
                    ),
                    "/apis/cilium.io/v2/ciliumendpoints" => (
                        200,
                        "OK",
                        list_body("cilium.io/v2", "CiliumEndpoint", vec![]),
                    ),
                    "/api/v1/namespaces/kube-system/configmaps/cilium-config" => (
                        403,
                        "Forbidden",
                        status_body(403, "Forbidden", "configmaps is forbidden"),
                    ),
                    "/apis/cilium.io/v2alpha1/ciliumpodippools"
                    | "/apis/cilium.io/v2alpha1/ciliuml2announcementpolicies"
                    | "/apis/cilium.io/v2/ciliumclusterwidenetworkpolicies"
                    | "/apis/cilium.io/v2/ciliumidentities"
                    | "/apis/cilium.io/v2/ciliumcidrgroups"
                    | "/apis/cilium.io/v2/ciliumloadbalancerippools" => (
                        404,
                        "NotFound",
                        status_body(404, "NotFound", "resource not found"),
                    ),
                    other => panic!("unexpected request path {other}"),
                };
                respond_json(stream.get_mut(), code, reason, &body).await;
            }
        });

        let snapshot = kube
            .list_cilium()
            .await
            .unwrap()
            .expect("core resources were readable");
        assert!(snapshot.config.is_none());
        assert!(snapshot.available_kinds.contains(&"CiliumNode".to_string()));
        assert!(
            snapshot
                .available_kinds
                .contains(&"CiliumEndpoint".to_string())
        );
        assert!(!snapshot.kind_available("CiliumPodIPPool"));
        assert!(!snapshot.kind_available("CiliumL2AnnouncementPolicy"));
        assert_eq!(
            snapshot.access_warnings.len(),
            1,
            "{:?}",
            snapshot.access_warnings
        );
        let warning = &snapshot.access_warnings[0];
        assert!(warning.contains("cilium-config ConfigMap"), "{warning}");
        assert!(warning.contains("403"), "{warning}");
        server.await.unwrap();
    }

    #[tokio::test]
    #[ignore = "requires a live Cilium cluster via KUBECONFIG or ~/.kube/config"]
    async fn live_cilium_snapshot_reports_cluster_state() {
        let kube = KubeClient::new(None)
            .await
            .expect("connect to the configured Kubernetes cluster");
        let snapshot = kube
            .list_cilium()
            .await
            .expect("list Cilium resources")
            .expect("the live cluster should have Cilium CRDs");
        assert!(
            snapshot.kind_available("CiliumNode"),
            "live Cilium cluster should expose CiliumNode: {:?}",
            snapshot.available_kinds
        );
        assert!(
            snapshot.kind_available("CiliumNetworkPolicy"),
            "live Cilium cluster should expose CiliumNetworkPolicy: {:?}",
            snapshot.available_kinds
        );
        assert!(
            !snapshot.nodes.is_empty(),
            "live Cilium cluster should report at least one node"
        );
        eprintln!(
            "live Cilium snapshot: config={:?}, nodes={}, endpoints={}, identities={}, policies={}, cidr_groups={}, pod_ip_pools={}, lb_ip_pools={}, l2_announcements={}, available_kinds={:?}, access_warnings={:?}",
            snapshot
                .config
                .as_ref()
                .map(|config| config.cni_chaining_mode.clone()),
            snapshot.nodes.len(),
            snapshot.endpoints.len(),
            snapshot.identity_count,
            snapshot.policies.len(),
            snapshot.cidr_groups.len(),
            snapshot.pod_ip_pools.len(),
            snapshot.lb_ip_pools.len(),
            snapshot.l2_announcement_policies.len(),
            snapshot.available_kinds,
            snapshot.access_warnings
        );
    }

    #[tokio::test]
    #[ignore = "requires a live Cilium cluster via KUBECONFIG or ~/.kube/config and permission to create/delete a temporary namespace and CiliumNetworkPolicy"]
    async fn live_cilium_manifest_dry_run_roundtrip() {
        use crate::kube_client::manifest::EditableKind;

        let kube = KubeClient::new(None)
            .await
            .expect("connect to the configured Kubernetes cluster");
        let namespace = format!(
            "kmy-rune-cilium-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_millis()
        );
        kube.create_namespace(&namespace)
            .await
            .expect("create temporary namespace");

        let task_kube = kube.clone();
        let task_namespace = namespace.clone();
        let outcome = tokio::spawn(async move {
            let namespace = task_namespace;
            let yaml = format!(
                "apiVersion: cilium.io/v2\nkind: CiliumNetworkPolicy\nmetadata:\n  name: smoke-policy\n  namespace: {namespace}\nspec:\n  endpointSelector:\n    matchLabels:\n      app: kmy-rune-smoke\n  ingress:\n    - fromEndpoints:\n        - matchLabels:\n            app: client\n"
            );
            let preview = task_kube
                .preview_manifest_create(EditableKind::CiliumNetworkPolicy, &namespace, &yaml)
                .await
                .expect("dry-run create CiliumNetworkPolicy");
            assert!(preview.creating);
            assert_eq!(preview.kind, EditableKind::CiliumNetworkPolicy);
            assert_eq!(preview.name, "smoke-policy");
            assert!(!preview.diff.is_empty());
            let applied = task_kube
                .apply_manifest_edit(preview)
                .await
                .expect("create CiliumNetworkPolicy");
            assert!(applied.creating);
            assert_eq!(applied.namespace, namespace);

            let mut live = task_kube
                .get_editable_manifest(
                    EditableKind::CiliumNetworkPolicy,
                    &namespace,
                    "smoke-policy",
                )
                .await
                .expect("read created CiliumNetworkPolicy");
            assert!(!live.version.is_empty());
            assert!(live.yaml.contains("smoke-policy"));

            let mut applied = false;
            for attempt in 0..5 {
                let edited_yaml = live.yaml.replace("kmy-rune-smoke", "kmy-rune-smoke-v2");
                assert_ne!(edited_yaml, live.yaml);
                let edit_preview = task_kube
                    .preview_manifest_edit(
                        EditableKind::CiliumNetworkPolicy,
                        &namespace,
                        "smoke-policy",
                        &live,
                        &edited_yaml,
                    )
                    .await
                    .expect("dry-run edit CiliumNetworkPolicy");
                assert!(!edit_preview.creating);
                assert!(edit_preview.diff.contains("kmy-rune-smoke-v2"));
                match task_kube.apply_manifest_edit(edit_preview).await {
                    Ok(edit_applied) => {
                        assert!(!edit_applied.creating);
                        applied = true;
                        break;
                    }
                    Err(error) if attempt < 4 && error.to_string().contains("409") => {
                        live = task_kube
                            .get_editable_manifest(
                                EditableKind::CiliumNetworkPolicy,
                                &namespace,
                                "smoke-policy",
                            )
                            .await
                            .expect("refresh CiliumNetworkPolicy after conflict");
                    }
                    Err(error) => panic!("apply CiliumNetworkPolicy edit: {error}"),
                }
            }
            assert!(applied, "edit should apply after refreshing on conflicts");
            let updated = task_kube
                .get_editable_manifest(
                    EditableKind::CiliumNetworkPolicy,
                    &namespace,
                    "smoke-policy",
                )
                .await
                .expect("read updated CiliumNetworkPolicy");
            assert!(updated.yaml.contains("kmy-rune-smoke-v2"));

            let delete_preview = task_kube
                .preview_delete_resource(
                    EditableKind::CiliumNetworkPolicy,
                    &namespace,
                    "smoke-policy",
                )
                .await
                .expect("dry-run delete CiliumNetworkPolicy");
            assert_eq!(delete_preview.name, "smoke-policy");
            assert!(delete_preview.yaml.contains("smoke-policy"));
            task_kube
                .delete_resource(
                    EditableKind::CiliumNetworkPolicy,
                    &namespace,
                    "smoke-policy",
                )
                .await
                .expect("delete CiliumNetworkPolicy");
            assert!(
                task_kube
                    .get_editable_manifest(
                        EditableKind::CiliumNetworkPolicy,
                        &namespace,
                        "smoke-policy",
                    )
                    .await
                    .is_err(),
                "deleted CiliumNetworkPolicy should no longer exist"
            );
        })
        .await;

        let cleanup = kube.delete_namespace(&namespace).await;
        outcome.expect("live Cilium dry-run/create/edit/delete roundtrip");
        cleanup.expect("delete temporary namespace");
    }
}
