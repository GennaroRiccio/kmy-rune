//! Read-only Calico summaries (installation, IP pools/IPAM, policies, BGP).
//!
//! Calico ships as CRDs, so these objects are read through the dynamic client
//! and parsed from JSON. A cluster without Calico answers 404 for both the
//! operator Installation and the IPPool CRDs, which surfaces as `None` so the
//! UI can hide the tab instead of reporting an error.

use std::collections::BTreeMap;

use kube::core::{ApiResource, DynamicObject, GroupVersionKind};
use kube::{Api, ResourceExt};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tracing::instrument;

use super::KubeClient;
use crate::error::{Error, Result};

const CALICO_GROUP: &str = "crd.projectcalico.org";
const OPERATOR_GROUP: &str = "operator.tigera.io";

/// Read-only snapshot of Calico configuration and inventory.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CalicoSnapshot {
    pub installation: Option<CalicoInstallation>,
    pub pools: Vec<CalicoIpPool>,
    pub ipam_blocks: Vec<CalicoIpamBlock>,
    pub policies: Vec<CalicoPolicy>,
    pub bgp_configs: Vec<CalicoBgpConfig>,
    pub bgp_peers: Vec<CalicoBgpPeer>,
}

/// Summary of the operator Installation object.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalicoInstallation {
    pub name: String,
    pub variant: Option<String>,
    pub bgp: Option<String>,
    pub encapsulation: Option<String>,
}

/// Summary of a Calico IPPool.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalicoIpPool {
    pub name: String,
    pub cidr: String,
    pub block_size: Option<i64>,
    pub nat_outgoing: Option<bool>,
    pub assignment_mode: Option<String>,
    pub allowed_uses: Vec<String>,
    pub node_selector: Option<String>,
    pub encapsulation: Option<String>,
    pub disabled: bool,
    pub age_secs: i64,
}

/// Summary of an IPAM block, enriched with its BlockAffinity node/state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalicoIpamBlock {
    pub cidr: String,
    pub node: Option<String>,
    pub state: Option<String>,
    pub allocated: usize,
    pub total: usize,
    pub age_secs: i64,
}

/// Summary of a Calico policy with its rules rendered as readable text.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CalicoPolicy {
    pub kind: String,
    pub namespace: Option<String>,
    pub name: String,
    pub tier: String,
    pub order: Option<f64>,
    pub selector: Option<String>,
    pub namespace_selector: Option<String>,
    pub policy_types: Vec<String>,
    pub ingress: Vec<String>,
    pub egress: Vec<String>,
    pub age_secs: i64,
}

impl CalicoPolicy {
    /// Stable key used to select a policy in the detail panel.
    pub fn id(&self) -> String {
        format!(
            "{}:{}:{}",
            self.kind,
            self.namespace.as_deref().unwrap_or(""),
            self.name
        )
    }

    pub fn covers_ingress(&self) -> bool {
        self.policy_types
            .iter()
            .any(|policy_type| policy_type.eq_ignore_ascii_case("Ingress"))
    }

    pub fn covers_egress(&self) -> bool {
        self.policy_types
            .iter()
            .any(|policy_type| policy_type.eq_ignore_ascii_case("Egress"))
    }
}

/// Summary of a BGPConfiguration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalicoBgpConfig {
    pub name: String,
    pub as_number: Option<i64>,
    pub node_to_node_mesh_enabled: Option<bool>,
    pub log_level: Option<String>,
    pub age_secs: i64,
}

/// Summary of a BGPPeer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalicoBgpPeer {
    pub name: String,
    pub node: Option<String>,
    pub peer_ip: Option<String>,
    pub as_number: Option<i64>,
    pub source_address: Option<String>,
    pub node_selector: Option<String>,
    pub peer_selector: Option<String>,
    pub age_secs: i64,
}

impl KubeClient {
    /// Load the read-only Calico snapshot; `None` when Calico is not installed.
    #[instrument(skip(self))]
    pub async fn list_calico(&self) -> Result<Option<CalicoSnapshot>> {
        let installations = self
            .list_calico_resource(OPERATOR_GROUP, "v1", "Installation", "installations")
            .await?;
        let pools = self
            .list_calico_resource(CALICO_GROUP, "v1", "IPPool", "ippools")
            .await?;
        if installations.is_none() && pools.is_none() {
            return Ok(None);
        }

        let mut installations = installations.unwrap_or_default();
        let pools = pools.unwrap_or_default();
        let blocks = self
            .list_calico_resource(CALICO_GROUP, "v1", "IPAMBlock", "ipamblocks")
            .await?
            .unwrap_or_default();
        let affinities = self
            .list_calico_resource(CALICO_GROUP, "v1", "BlockAffinity", "blockaffinities")
            .await?
            .unwrap_or_default();
        let bgp_configs = self
            .list_calico_resource(CALICO_GROUP, "v1", "BGPConfiguration", "bgpconfigurations")
            .await?
            .unwrap_or_default();
        let bgp_peers = self
            .list_calico_resource(CALICO_GROUP, "v1", "BGPPeer", "bgppeers")
            .await?
            .unwrap_or_default();

        let mut policies = Vec::new();
        for (kind, plural) in [
            ("NetworkPolicy", "networkpolicies"),
            ("GlobalNetworkPolicy", "globalnetworkpolicies"),
            ("StagedNetworkPolicy", "stagednetworkpolicies"),
            ("StagedGlobalNetworkPolicy", "stagedglobalnetworkpolicies"),
            (
                "StagedKubernetesNetworkPolicy",
                "stagedkubernetesnetworkpolicies",
            ),
        ] {
            if let Some(items) = self
                .list_calico_resource(CALICO_GROUP, "v1", kind, plural)
                .await?
            {
                policies.extend(
                    items
                        .into_iter()
                        .map(|object| calico_policy_to_summary(kind, object)),
                );
            }
        }
        policies.sort_by(|a, b| {
            a.kind
                .cmp(&b.kind)
                .then_with(|| a.namespace.cmp(&b.namespace))
                .then_with(|| a.tier.cmp(&b.tier))
                .then_with(|| {
                    a.order
                        .unwrap_or(f64::INFINITY)
                        .total_cmp(&b.order.unwrap_or(f64::INFINITY))
                })
                .then_with(|| a.name.cmp(&b.name))
        });

        let mut pools: Vec<_> = pools.into_iter().map(ip_pool_to_summary).collect();
        pools.sort_by(|a, b| a.name.cmp(&b.name));
        let mut bgp_configs: Vec<_> = bgp_configs.into_iter().map(bgp_config_to_summary).collect();
        bgp_configs.sort_by(|a, b| a.name.cmp(&b.name));
        let mut bgp_peers: Vec<_> = bgp_peers.into_iter().map(bgp_peer_to_summary).collect();
        bgp_peers.sort_by(|a, b| a.name.cmp(&b.name));

        let affinities_by_cidr: BTreeMap<String, (Option<String>, Option<String>)> = affinities
            .into_iter()
            .filter_map(|object| {
                let spec = object.data.get("spec");
                let cidr = string_at(spec, "cidr")?;
                Some((cidr, (string_at(spec, "node"), string_at(spec, "state"))))
            })
            .collect();
        let mut ipam_blocks: Vec<_> = blocks
            .into_iter()
            .map(|object| ipam_block_to_summary(object, &affinities_by_cidr))
            .collect();
        ipam_blocks.sort_by(|a, b| a.cidr.cmp(&b.cidr));

        installations.sort_by_key(|object| object.name_any());
        let installation = installations
            .into_iter()
            .next()
            .map(installation_to_summary);

        Ok(Some(CalicoSnapshot {
            installation,
            pools,
            ipam_blocks,
            policies,
            bgp_configs,
            bgp_peers,
        }))
    }

    async fn list_calico_resource(
        &self,
        group: &str,
        version: &str,
        kind: &str,
        plural: &str,
    ) -> Result<Option<Vec<DynamicObject>>> {
        let resource =
            ApiResource::from_gvk_with_plural(&GroupVersionKind::gvk(group, version, kind), plural);
        let api: Api<DynamicObject> = Api::all_with(self.client().clone(), &resource);
        match api.list(&Default::default()).await {
            Ok(list) => Ok(Some(list.items)),
            // A missing CRD is not an error: optional Calico pieces stay empty.
            Err(kube::Error::Api(response)) if response.code == 404 => Ok(None),
            Err(error) => Err(Error::from(error)),
        }
    }
}

fn installation_to_summary(object: DynamicObject) -> CalicoInstallation {
    let spec = object.data.get("spec");
    let network = spec.and_then(|spec| spec.get("calicoNetwork"));
    let encapsulation = string_at(network, "encapsulation").or_else(|| {
        network
            .and_then(|network| network.get("ipPools"))
            .and_then(Value::as_array)
            .and_then(|pools| pools.first())
            .and_then(|pool| string_at(Some(pool), "encapsulation"))
    });
    CalicoInstallation {
        name: object.name_any(),
        variant: string_at(spec, "variant"),
        bgp: string_at(network, "bgp"),
        encapsulation,
    }
}

fn ip_pool_to_summary(object: DynamicObject) -> CalicoIpPool {
    let spec = object.data.get("spec");
    CalicoIpPool {
        name: object.name_any(),
        cidr: string_at(spec, "cidr").unwrap_or_default(),
        block_size: i64_at(spec, "blockSize"),
        nat_outgoing: bool_at(spec, "natOutgoing"),
        assignment_mode: string_at(spec, "assignmentMode"),
        allowed_uses: string_array(spec, "allowedUses"),
        node_selector: string_at(spec, "nodeSelector"),
        encapsulation: pool_encapsulation(spec),
        disabled: bool_at(spec, "disabled").unwrap_or(false),
        age_secs: super::age_secs(&object),
    }
}

fn pool_encapsulation(spec: Option<&Value>) -> Option<String> {
    if let Some(encapsulation) = string_at(spec, "encapsulation") {
        return Some(encapsulation);
    }
    match (string_at(spec, "ipipMode"), string_at(spec, "vxlanMode")) {
        (Some(ipip), Some(vxlan)) => Some(format!("ipipMode={ipip}, vxlanMode={vxlan}")),
        (Some(ipip), None) => Some(format!("ipipMode={ipip}")),
        (None, Some(vxlan)) => Some(format!("vxlanMode={vxlan}")),
        (None, None) => None,
    }
}

fn ipam_block_to_summary(
    object: DynamicObject,
    affinities: &BTreeMap<String, (Option<String>, Option<String>)>,
) -> CalicoIpamBlock {
    let spec = object.data.get("spec");
    let cidr = string_at(spec, "cidr").unwrap_or_default();
    let allocations = spec
        .and_then(|spec| spec.get("allocations"))
        .and_then(Value::as_array);
    let total = allocations.map(Vec::len).unwrap_or(0);
    let allocated = allocations
        .map(|list| list.iter().filter(|value| !value.is_null()).count())
        .unwrap_or(0);
    let (affinity_node, state) = affinities.get(&cidr).cloned().unwrap_or((None, None));
    CalicoIpamBlock {
        cidr,
        node: string_at(spec, "affinity").or(affinity_node),
        state,
        allocated,
        total,
        age_secs: super::age_secs(&object),
    }
}

fn calico_policy_to_summary(kind: &str, object: DynamicObject) -> CalicoPolicy {
    let spec = object.data.get("spec");
    let rules = |key: &str| {
        spec.and_then(|spec| spec.get(key))
            .and_then(Value::as_array)
            .map(|rules| rules.iter().map(calico_rule_text).collect())
            .unwrap_or_default()
    };
    CalicoPolicy {
        kind: kind.to_string(),
        namespace: object.namespace(),
        name: object.name_any(),
        tier: string_at(spec, "tier").unwrap_or_else(|| "default".into()),
        order: spec
            .and_then(|spec| spec.get("order"))
            .and_then(Value::as_f64),
        selector: string_at(spec, "selector"),
        namespace_selector: string_at(spec, "namespaceSelector"),
        policy_types: string_array(spec, "types"),
        ingress: rules("ingress"),
        egress: rules("egress"),
        age_secs: super::age_secs(&object),
    }
}

fn calico_rule_text(rule: &Value) -> String {
    let mut parts = Vec::new();
    if let Some(action) = string_at(Some(rule), "action") {
        parts.push(action);
    }
    if let Some(protocol) = string_at(Some(rule), "protocol") {
        parts.push(protocol);
    }
    if let Some(source) = rule.get("source") {
        let source = endpoint_text(source);
        if !source.is_empty() {
            parts.push(format!("from {source}"));
        }
    }
    if let Some(destination) = rule.get("destination") {
        let destination = endpoint_text(destination);
        if !destination.is_empty() {
            parts.push(format!("to {destination}"));
        }
    }
    if parts.is_empty() {
        "(unspecified rule)".into()
    } else {
        parts.join(" ")
    }
}

fn endpoint_text(endpoint: &Value) -> String {
    let mut parts = Vec::new();
    for key in ["selector", "namespaceSelector", "notSelector"] {
        if let Some(selector) = string_at(Some(endpoint), key) {
            parts.push(format!("{key}={selector}"));
        }
    }
    if let Some(nets) = endpoint.get("nets").and_then(Value::as_array) {
        let nets: Vec<_> = nets
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect();
        if !nets.is_empty() {
            parts.push(format!("nets={}", nets.join(",")));
        }
    }
    if let Some(ports) = endpoint.get("ports").and_then(Value::as_array) {
        let ports: Vec<_> = ports.iter().filter_map(port_text).collect();
        if !ports.is_empty() {
            parts.push(format!("ports={}", ports.join(",")));
        }
    }
    parts.join(" ")
}

fn port_text(port: &Value) -> Option<String> {
    let mut text = String::new();
    if let Some(protocol) = string_at(Some(port), "protocol") {
        text.push_str(&protocol);
        text.push(' ');
    }
    match port.get("port") {
        Some(Value::String(value)) => text.push_str(value),
        Some(Value::Number(value)) => text.push_str(&value.to_string()),
        _ => {}
    }
    if let Some(end_port) = port.get("endPort").and_then(Value::as_i64) {
        text.push_str(&format!("-{end_port}"));
    }
    let text = text.trim().to_string();
    (!text.is_empty()).then_some(text)
}

fn bgp_config_to_summary(object: DynamicObject) -> CalicoBgpConfig {
    let spec = object.data.get("spec");
    CalicoBgpConfig {
        name: object.name_any(),
        as_number: i64_at(spec, "asNumber"),
        node_to_node_mesh_enabled: bool_at(spec, "nodeToNodeMeshEnabled"),
        log_level: string_at(spec, "logLevel"),
        age_secs: super::age_secs(&object),
    }
}

fn bgp_peer_to_summary(object: DynamicObject) -> CalicoBgpPeer {
    let spec = object.data.get("spec");
    CalicoBgpPeer {
        name: object.name_any(),
        node: string_at(spec, "node"),
        peer_ip: string_at(spec, "peerIP"),
        as_number: i64_at(spec, "asNumber"),
        source_address: string_at(spec, "sourceAddress"),
        node_selector: string_at(spec, "nodeSelector"),
        peer_selector: string_at(spec, "peerSelector"),
        age_secs: super::age_secs(&object),
    }
}

fn string_at(value: Option<&Value>, key: &str) -> Option<String> {
    value
        .and_then(|value| value.get(key))
        .and_then(Value::as_str)
        .map(str::to_owned)
}

fn bool_at(value: Option<&Value>, key: &str) -> Option<bool> {
    value
        .and_then(|value| value.get(key))
        .and_then(Value::as_bool)
}

fn i64_at(value: Option<&Value>, key: &str) -> Option<i64> {
    value
        .and_then(|value| value.get(key))
        .and_then(Value::as_i64)
}

fn string_array(value: Option<&Value>, key: &str) -> Vec<String> {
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn dynamic(namespace: Option<&str>, data: Value) -> DynamicObject {
        let name = data
            .pointer("/metadata/name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        DynamicObject {
            types: None,
            metadata: kube::core::ObjectMeta {
                name: Some(name),
                namespace: namespace.map(str::to_owned),
                ..Default::default()
            },
            data,
        }
    }

    #[test]
    fn ip_pool_reports_unset_encapsulation_without_guessing() {
        let pool = ip_pool_to_summary(dynamic(
            None,
            json!({
                "metadata": { "name": "default-ipv4-ippool" },
                "spec": {
                    "allowedUses": ["Workload", "Tunnel"],
                    "assignmentMode": "Automatic",
                    "blockSize": 26,
                    "cidr": "10.244.0.0/16",
                    "natOutgoing": true,
                    "nodeSelector": "all()"
                }
            }),
        ));
        assert_eq!(pool.cidr, "10.244.0.0/16");
        assert_eq!(pool.block_size, Some(26));
        assert_eq!(pool.nat_outgoing, Some(true));
        assert_eq!(pool.allowed_uses, vec!["Workload", "Tunnel"]);
        assert_eq!(pool.node_selector.as_deref(), Some("all()"));
        assert_eq!(pool.encapsulation, None);
        assert!(!pool.disabled);
    }

    #[test]
    fn ip_pool_shows_explicit_legacy_encapsulation_modes() {
        let pool = ip_pool_to_summary(dynamic(
            None,
            json!({
                "metadata": { "name": "legacy" },
                "spec": { "cidr": "10.0.0.0/16", "ipipMode": "CrossSubnet" }
            }),
        ));
        assert_eq!(pool.encapsulation.as_deref(), Some("ipipMode=CrossSubnet"));
    }

    #[test]
    fn installation_reports_bgp_and_absent_encapsulation_as_none() {
        let installation = installation_to_summary(dynamic(
            None,
            json!({
                "metadata": { "name": "default" },
                "spec": {
                    "variant": "Calico",
                    "calicoNetwork": {
                        "bgp": "Disabled",
                        "ipPools": [{ "cidr": "10.244.0.0/16" }]
                    }
                }
            }),
        ));
        assert_eq!(installation.variant.as_deref(), Some("Calico"));
        assert_eq!(installation.bgp.as_deref(), Some("Disabled"));
        assert_eq!(installation.encapsulation, None);
    }

    #[test]
    fn calico_policies_render_rules_and_default_tier() {
        let policy = calico_policy_to_summary(
            "GlobalNetworkPolicy",
            dynamic(
                None,
                json!({
                    "apiVersion": "crd.projectcalico.org/v1",
                    "kind": "GlobalNetworkPolicy",
                    "metadata": { "name": "allow-web" },
                    "spec": {
                        "selector": "app == 'web'",
                        "types": ["Ingress", "Egress"],
                        "order": 10,
                        "ingress": [{
                            "action": "Allow",
                            "source": { "selector": "app == 'client'" },
                            "destination": {
                                "ports": [{ "protocol": "TCP", "port": 80, "endPort": 90 }]
                            }
                        }],
                        "egress": [{
                            "action": "Deny",
                            "destination": { "nets": ["10.0.0.0/8", "192.168.0.0/16"] }
                        }]
                    }
                }),
            ),
        );
        assert_eq!(policy.kind, "GlobalNetworkPolicy");
        assert_eq!(policy.namespace, None);
        assert_eq!(policy.tier, "default");
        assert_eq!(policy.order, Some(10.0));
        assert!(policy.covers_ingress());
        assert!(policy.covers_egress());
        assert_eq!(policy.ingress.len(), 1);
        assert!(policy.ingress[0].contains("Allow"), "{:?}", policy.ingress);
        assert!(policy.ingress[0].contains("selector=app == 'client'"));
        assert!(policy.ingress[0].contains("TCP 80-90"));
        assert_eq!(policy.egress.len(), 1);
        assert!(policy.egress[0].contains("Deny"));
        assert!(policy.egress[0].contains("nets=10.0.0.0/8,192.168.0.0/16"));
    }

    #[test]
    fn namespaced_policy_keeps_its_identity_and_namespace_selector() {
        let policy = calico_policy_to_summary(
            "NetworkPolicy",
            dynamic(
                Some("prod"),
                json!({
                    "apiVersion": "crd.projectcalico.org/v1",
                    "kind": "NetworkPolicy",
                    "metadata": { "name": "web" },
                    "spec": {
                        "tier": "security",
                        "selector": "app == 'web'",
                        "namespaceSelector": "projectcalico.org/name == 'prod'",
                        "types": ["Ingress"],
                        "ingress": []
                    }
                }),
            ),
        );
        assert_eq!(policy.id(), "NetworkPolicy:prod:web");
        assert_eq!(policy.namespace.as_deref(), Some("prod"));
        assert_eq!(policy.tier, "security");
        assert_eq!(
            policy.namespace_selector.as_deref(),
            Some("projectcalico.org/name == 'prod'")
        );
        assert!(policy.covers_ingress());
        assert!(!policy.covers_egress());
        assert!(policy.ingress.is_empty());
    }

    #[test]
    fn ipam_block_reports_allocations_and_affinity() {
        let mut affinities = BTreeMap::new();
        affinities.insert(
            "10.244.0.0/26".to_string(),
            (Some("node-1".to_string()), Some("confirmed".to_string())),
        );
        let block = ipam_block_to_summary(
            dynamic(
                None,
                json!({
                    "metadata": { "name": "block-1" },
                    "spec": {
                        "cidr": "10.244.0.0/26",
                        "allocations": [null, "10.244.0.5", null]
                    }
                }),
            ),
            &affinities,
        );
        assert_eq!(block.cidr, "10.244.0.0/26");
        assert_eq!(block.node.as_deref(), Some("node-1"));
        assert_eq!(block.state.as_deref(), Some("confirmed"));
        assert_eq!(block.allocated, 1);
        assert_eq!(block.total, 3);
    }

    #[test]
    fn bgp_configuration_and_peer_fields_are_parsed() {
        let config = bgp_config_to_summary(dynamic(
            None,
            json!({
                "metadata": { "name": "default" },
                "spec": { "asNumber": 64512, "nodeToNodeMeshEnabled": false, "logLevel": "Info" }
            }),
        ));
        assert_eq!(config.as_number, Some(64512));
        assert_eq!(config.node_to_node_mesh_enabled, Some(false));
        assert_eq!(config.log_level.as_deref(), Some("Info"));
        let peer = bgp_peer_to_summary(dynamic(
            None,
            json!({
                "metadata": { "name": "rack-1" },
                "spec": {
                    "node": "node-1",
                    "peerIP": "192.0.2.10",
                    "asNumber": 65001,
                    "sourceAddress": "192.0.2.1",
                    "nodeSelector": "rack == '1'",
                    "peerSelector": "rack == '2'"
                }
            }),
        ));
        assert_eq!(peer.node.as_deref(), Some("node-1"));
        assert_eq!(peer.peer_ip.as_deref(), Some("192.0.2.10"));
        assert_eq!(peer.as_number, Some(65001));
        assert_eq!(peer.source_address.as_deref(), Some("192.0.2.1"));
        assert_eq!(peer.node_selector.as_deref(), Some("rack == '1'"));
        assert_eq!(peer.peer_selector.as_deref(), Some("rack == '2'"));
    }

    #[tokio::test]
    async fn calico_is_absent_when_installation_and_pool_crds_return_404() {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

        async fn respond_not_found(stream: &mut tokio::net::TcpStream) {
            let body = json!({
                "apiVersion": "v1",
                "kind": "Status",
                "metadata": {},
                "status": "Failure",
                "message": "the server could not find the requested resource",
                "reason": "NotFound",
                "code": 404
            })
            .to_string();
            let response = format!(
                "HTTP/1.1 404 Not Found\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            );
            stream.write_all(response.as_bytes()).await.unwrap();
        }

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let client = kube::Client::try_from(kube::Config::new(url.parse().unwrap())).unwrap();
        let kube = KubeClient::from_client(client);
        let server = tokio::spawn(async move {
            for expected in [
                "/apis/operator.tigera.io/v1/installations",
                "/apis/crd.projectcalico.org/v1/ippools",
            ] {
                let (socket, _) = listener.accept().await.unwrap();
                let mut stream = BufReader::new(socket);
                let mut line = String::new();
                stream.read_line(&mut line).await.unwrap();
                assert!(line.starts_with(&format!("GET {expected}")), "{line}");
                loop {
                    line.clear();
                    assert!(stream.read_line(&mut line).await.unwrap() > 0);
                    if line == "\r\n" {
                        break;
                    }
                }
                respond_not_found(stream.get_mut()).await;
            }
        });

        assert_eq!(kube.list_calico().await.unwrap(), None);
        server.await.unwrap();
    }
}
