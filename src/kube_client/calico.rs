//! Calico summaries (installation, IP pools/IPAM, policies, BGP and the other
//! editable Calico resources).
//!
//! Calico ships as CRDs, so overview reads use the dynamic client against the
//! internal `crd.projectcalico.org/v1` API (and the operator Installation).
//! Writes are only ever made through `projectcalico.org/v3`; an explicit
//! discovery probe records whether that API is available so the UI can show a
//! notice and disable edits while keeping the overview usable.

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

/// Availability of the public `projectcalico.org/v3` API used for writes.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum CalicoV3Status {
    #[default]
    Available,
    Unavailable,
    Forbidden,
    Error(String),
}

impl CalicoV3Status {
    pub fn is_available(&self) -> bool {
        matches!(self, Self::Available)
    }

    /// User-facing reason why safe edits are disabled, if any.
    pub fn notice(&self) -> Option<String> {
        match self {
            Self::Available => None,
            Self::Unavailable => Some(
                "projectcalico.org/v3 is not available on this cluster (404). Calico resources are read-only; install calico-apiserver or the native v3 CRDs to enable safe edits."
                    .into(),
            ),
            Self::Forbidden => Some(
                "Access to projectcalico.org/v3 is forbidden (403). Calico resources are read-only with the current credentials."
                    .into(),
            ),
            Self::Error(message) => Some(format!(
                "Could not verify projectcalico.org/v3 availability: {message}. Safe edits are disabled."
            )),
        }
    }
}

/// Snapshot of Calico configuration and inventory.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CalicoSnapshot {
    pub installation: Option<CalicoInstallation>,
    pub pools: Vec<CalicoIpPool>,
    pub ipam_blocks: Vec<CalicoIpamBlock>,
    pub policies: Vec<CalicoPolicy>,
    pub bgp_configs: Vec<CalicoBgpConfig>,
    pub bgp_peers: Vec<CalicoBgpPeer>,
    /// Host endpoints, network sets, Felix/controllers/IPAM configs and tiers.
    pub resources: Vec<CalicoResourceSummary>,
    #[serde(default)]
    pub v3: CalicoV3Status,
    /// CalicoNodeStatus summaries (BGP sessions, BIRD state and routes).
    #[serde(default)]
    pub node_statuses: Vec<CalicoNodeStatus>,
    /// False when the CalicoNodeStatus CRD is not installed.
    #[serde(default)]
    pub node_status_available: bool,
    /// Optional Calico resources skipped because the API refused or failed to list them.
    #[serde(default)]
    pub access_warnings: Vec<String>,
}

impl CalicoSnapshot {
    /// Per-pool IPAM allocation totals computed from overlapping IPAM blocks.
    pub fn pool_utilization(&self) -> Vec<CalicoPoolUtilization> {
        self.pools
            .iter()
            .map(|pool| {
                let mut blocks = 0usize;
                let mut allocated = 0usize;
                let mut total = 0usize;
                for block in &self.ipam_blocks {
                    if super::manifest::cidr_overlaps(&block.cidr, &pool.cidr) {
                        blocks += 1;
                        allocated += block.allocated;
                        total += block.total;
                    }
                }
                CalicoPoolUtilization {
                    pool: pool.name.clone(),
                    cidr: pool.cidr.clone(),
                    blocks,
                    allocated,
                    total,
                }
            })
            .collect()
    }
}

/// IPAM allocation totals for one IP pool.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalicoPoolUtilization {
    pub pool: String,
    pub cidr: String,
    pub blocks: usize,
    pub allocated: usize,
    pub total: usize,
}

impl CalicoPoolUtilization {
    /// Allocated percentage, or 0 when no IPAM capacity is reported.
    pub fn percent(&self) -> f64 {
        if self.total == 0 {
            0.0
        } else {
            self.allocated as f64 * 100.0 / self.total as f64
        }
    }

    pub fn is_full(&self) -> bool {
        self.total > 0 && self.allocated >= self.total
    }

    pub fn is_high(&self) -> bool {
        self.total > 0 && self.percent() >= 90.0
    }
}

/// BIRD agent state reported in a CalicoNodeStatus.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalicoBgpAgent {
    pub state: Option<String>,
    pub router_id: Option<String>,
    pub version: Option<String>,
}

/// One BGP peer session reported in a CalicoNodeStatus.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalicoBgpPeerStatus {
    pub family: String,
    pub peer_ip: String,
    pub state: String,
    pub since: Option<String>,
    pub peer_type: Option<String>,
}

/// Summary of a CalicoNodeStatus (BGP sessions, BIRD agents and routes).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalicoNodeStatus {
    pub name: String,
    pub node: Option<String>,
    pub bird_v4: Option<CalicoBgpAgent>,
    pub bird_v6: Option<CalicoBgpAgent>,
    pub established_v4: Option<usize>,
    pub not_established_v4: Option<usize>,
    pub established_v6: Option<usize>,
    pub not_established_v6: Option<usize>,
    pub peers: Vec<CalicoBgpPeerStatus>,
    pub routes_v4: usize,
    pub routes_v6: usize,
    pub last_updated: Option<String>,
    pub age_secs: i64,
}

/// Generic summary for the remaining Calico resources shown in the overview.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalicoResourceSummary {
    pub kind: String,
    pub name: String,
    pub namespace: Option<String>,
    pub detail: Option<String>,
    pub age_secs: i64,
}

/// Summary of the operator Installation object.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalicoInstallation {
    pub name: String,
    pub variant: Option<String>,
    pub bgp: Option<String>,
    pub encapsulation: Option<String>,
    /// Status conditions reported by the operator Installation.
    #[serde(default)]
    pub conditions: Vec<CalicoInstallationCondition>,
}

/// One status condition on the operator Installation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalicoInstallationCondition {
    pub condition_type: Option<String>,
    pub status: Option<String>,
    pub reason: Option<String>,
    pub message: Option<String>,
    pub last_transition_time: Option<String>,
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
    ///
    /// A missing CRD (404) is treated as absent, not as an error. If a core
    /// discovery read fails (for example 403), the snapshot is returned only
    /// when the other core read still succeeded; skipped optional resources are
    /// listed in [`CalicoSnapshot::access_warnings`] so the UI can show a
    /// partial view instead of failing the entire refresh.
    #[instrument(skip(self))]
    pub async fn list_calico(&self) -> Result<Option<CalicoSnapshot>> {
        let installations = self
            .list_calico_resource(OPERATOR_GROUP, "v1", "Installation", "installations")
            .await;
        let pools = self
            .list_calico_resource(CALICO_GROUP, "v1", "IPPool", "ippools")
            .await;
        if !matches!(&installations, Ok(Some(_))) && !matches!(&pools, Ok(Some(_))) {
            return match (installations, pools) {
                // When either read failed we cannot prove Calico is absent, so
                // keep the error for the caller (and retry on the next refresh).
                (Err(error), _) | (_, Err(error)) => Err(error),
                _ => Ok(None),
            };
        }

        let mut access_warnings = Vec::new();
        let installations = absorb_calico_list("Installation", installations, &mut access_warnings);
        let pools = absorb_calico_list("IPPool", pools, &mut access_warnings);

        let blocks = absorb_calico_list(
            "IPAMBlock",
            self.list_calico_resource(CALICO_GROUP, "v1", "IPAMBlock", "ipamblocks")
                .await,
            &mut access_warnings,
        );
        let affinities = absorb_calico_list(
            "BlockAffinity",
            self.list_calico_resource(CALICO_GROUP, "v1", "BlockAffinity", "blockaffinities")
                .await,
            &mut access_warnings,
        );
        let bgp_configs = absorb_calico_list(
            "BGPConfiguration",
            self.list_calico_resource(CALICO_GROUP, "v1", "BGPConfiguration", "bgpconfigurations")
                .await,
            &mut access_warnings,
        );
        let bgp_peers = absorb_calico_list(
            "BGPPeer",
            self.list_calico_resource(CALICO_GROUP, "v1", "BGPPeer", "bgppeers")
                .await,
            &mut access_warnings,
        );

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
            let items = absorb_calico_list(
                kind,
                self.list_calico_resource(CALICO_GROUP, "v1", kind, plural)
                    .await,
                &mut access_warnings,
            );
            policies.extend(
                items
                    .into_iter()
                    .map(|object| calico_policy_to_summary(kind, object)),
            );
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

        let mut resources = Vec::new();
        for (kind, plural) in [
            ("HostEndpoint", "hostendpoints"),
            ("NetworkSet", "networksets"),
            ("GlobalNetworkSet", "globalnetworksets"),
            ("FelixConfiguration", "felixconfigurations"),
            (
                "KubeControllersConfiguration",
                "kubecontrollersconfigurations",
            ),
            ("IPAMConfig", "ipamconfigs"),
            ("IPReservation", "ipreservations"),
            ("Tier", "tiers"),
        ] {
            let items = absorb_calico_list(
                kind,
                self.list_calico_resource(CALICO_GROUP, "v1", kind, plural)
                    .await,
                &mut access_warnings,
            );
            resources.extend(
                items
                    .into_iter()
                    .map(|object| resource_summary(kind, object)),
            );
        }
        resources.sort_by(|a, b| a.kind.cmp(&b.kind).then_with(|| a.name.cmp(&b.name)));

        let node_statuses_result = self
            .list_calico_resource(CALICO_GROUP, "v1", "CalicoNodeStatus", "caliconodestatuses")
            .await;
        let node_status_available = matches!(&node_statuses_result, Ok(Some(_)));
        let mut node_statuses: Vec<_> = absorb_calico_list(
            "CalicoNodeStatus",
            node_statuses_result,
            &mut access_warnings,
        )
        .into_iter()
        .map(calico_node_status_to_summary)
        .collect();
        node_statuses.sort_by(|a, b| a.name.cmp(&b.name));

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

        let mut installations = installations;
        installations.sort_by_key(|object| object.name_any());
        let installation = installations
            .into_iter()
            .next()
            .map(installation_to_summary);

        let v3 = self.calico_v3_status().await;

        Ok(Some(CalicoSnapshot {
            installation,
            pools,
            ipam_blocks,
            policies,
            bgp_configs,
            bgp_peers,
            resources,
            v3,
            node_statuses,
            node_status_available,
            access_warnings,
        }))
    }

    /// Probe the public v3 discovery endpoint used by every Calico write.
    async fn calico_v3_status(&self) -> CalicoV3Status {
        let request = http::Request::builder()
            .uri("/apis/projectcalico.org/v3")
            .body(Vec::new())
            .expect("valid discovery request");
        match self.client().request_text(request).await {
            Ok(_) => CalicoV3Status::Available,
            Err(kube::Error::Api(status)) if status.code == 404 => CalicoV3Status::Unavailable,
            Err(kube::Error::Api(status)) if status.code == 403 => CalicoV3Status::Forbidden,
            Err(error) => CalicoV3Status::Error(error.to_string()),
        }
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

fn absorb_calico_list<T>(
    kind: &str,
    result: Result<Option<Vec<T>>>,
    warnings: &mut Vec<String>,
) -> Vec<T> {
    match result {
        Ok(Some(items)) => items,
        Ok(None) => Vec::new(),
        Err(error) => {
            warnings.push(format!("Could not list {kind}: {error}"));
            Vec::new()
        }
    }
}

fn calico_node_status_to_summary(object: DynamicObject) -> CalicoNodeStatus {
    let spec = object.data.get("spec");
    let status = object.data.get("status");
    let agent = status.and_then(|status| status.get("agent"));
    let bgp = status.and_then(|status| status.get("bgp"));
    let routes = status.and_then(|status| status.get("routes"));
    let agent_summary = |key: &str| {
        agent
            .and_then(|agent| agent.get(key))
            .map(|value| CalicoBgpAgent {
                state: string_at(Some(value), "state"),
                router_id: string_at(Some(value), "routerID"),
                version: string_at(Some(value), "version"),
            })
    };
    let mut peers = Vec::new();
    for (family, key) in [("IPv4", "peersV4"), ("IPv6", "peersV6")] {
        if let Some(items) = bgp.and_then(|bgp| bgp.get(key)).and_then(Value::as_array) {
            for peer in items {
                let state = string_at(Some(peer), "state").unwrap_or_else(|| "Unknown".into());
                let Some(peer_ip) = string_at(Some(peer), "peerIP") else {
                    continue;
                };
                peers.push(CalicoBgpPeerStatus {
                    family: family.to_string(),
                    peer_ip,
                    state,
                    since: string_at(Some(peer), "since"),
                    peer_type: string_at(Some(peer), "type"),
                });
            }
        }
    }
    let route_count = |key: &str| {
        routes
            .and_then(|routes| routes.get(key))
            .and_then(Value::as_array)
            .map(Vec::len)
            .unwrap_or(0)
    };
    CalicoNodeStatus {
        name: object.name_any(),
        node: string_at(spec, "node"),
        bird_v4: agent_summary("birdV4"),
        bird_v6: agent_summary("birdV6"),
        established_v4: bgp
            .and_then(|bgp| bgp.get("numberEstablishedV4"))
            .and_then(Value::as_u64)
            .map(|value| value as usize),
        not_established_v4: bgp
            .and_then(|bgp| bgp.get("numberNotEstablishedV4"))
            .and_then(Value::as_u64)
            .map(|value| value as usize),
        established_v6: bgp
            .and_then(|bgp| bgp.get("numberEstablishedV6"))
            .and_then(Value::as_u64)
            .map(|value| value as usize),
        not_established_v6: bgp
            .and_then(|bgp| bgp.get("numberNotEstablishedV6"))
            .and_then(Value::as_u64)
            .map(|value| value as usize),
        peers,
        routes_v4: route_count("routesV4"),
        routes_v6: route_count("routesV6"),
        last_updated: string_at(status, "lastUpdated"),
        age_secs: super::age_secs(&object),
    }
}

fn resource_summary(kind: &str, object: DynamicObject) -> CalicoResourceSummary {
    let spec = object.data.get("spec");
    let parts: Vec<String> = match kind {
        "HostEndpoint" => [
            string_at(spec, "node").map(|node| format!("node={node}")),
            string_at(spec, "interfaceName").map(|iface| format!("interface={iface}")),
        ]
        .into_iter()
        .flatten()
        .collect(),
        "NetworkSet" | "GlobalNetworkSet" => {
            let nets = string_array(spec, "nets");
            if nets.is_empty() {
                Vec::new()
            } else {
                vec![format!("{} nets: {}", nets.len(), nets.join(", "))]
            }
        }
        "Tier" => i64_at(spec, "order")
            .map(|order| vec![format!("order={order}")])
            .unwrap_or_default(),
        "FelixConfiguration" => string_at(spec, "logSeverityScreen")
            .map(|level| vec![format!("log={level}")])
            .unwrap_or_default(),
        "IPAMConfig" => {
            let mut values = Vec::new();
            if let Some(strict) = bool_at(spec, "strictAffinity") {
                values.push(format!("strictAffinity={strict}"));
            }
            if let Some(auto) = bool_at(spec, "autoAllocateBlocks") {
                values.push(format!("autoAllocateBlocks={auto}"));
            }
            values
        }
        "IPReservation" => {
            let cidrs = string_array(spec, "reservedCIDRs");
            if cidrs.is_empty() {
                Vec::new()
            } else {
                vec![format!("reservedCIDRs={}", cidrs.join(", "))]
            }
        }
        _ => Vec::new(),
    };
    CalicoResourceSummary {
        kind: kind.to_string(),
        namespace: object.namespace(),
        name: object.name_any(),
        detail: (!parts.is_empty()).then(|| parts.join(" · ")),
        age_secs: super::age_secs(&object),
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
    let conditions = object
        .data
        .get("status")
        .and_then(|status| status.get("conditions"))
        .and_then(Value::as_array)
        .map(|conditions| {
            conditions
                .iter()
                .map(|condition| CalicoInstallationCondition {
                    condition_type: string_at(Some(condition), "type"),
                    status: string_at(Some(condition), "status"),
                    reason: string_at(Some(condition), "reason"),
                    message: string_at(Some(condition), "message"),
                    last_transition_time: string_at(Some(condition), "lastTransitionTime"),
                })
                .collect()
        })
        .unwrap_or_default();
    CalicoInstallation {
        name: object.name_any(),
        variant: string_at(spec, "variant"),
        bgp: string_at(network, "bgp"),
        encapsulation,
        conditions,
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

    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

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

    #[test]
    fn resource_summaries_cover_host_endpoints_sets_tiers_and_configs() {
        let endpoint = resource_summary(
            "HostEndpoint",
            dynamic(
                None,
                json!({
                    "metadata": { "name": "node-1-eth0" },
                    "spec": { "node": "node-1", "interfaceName": "eth0" }
                }),
            ),
        );
        assert_eq!(endpoint.kind, "HostEndpoint");
        assert_eq!(endpoint.namespace, None);
        assert_eq!(
            endpoint.detail.as_deref(),
            Some("node=node-1 · interface=eth0")
        );
        let net_set = resource_summary(
            "NetworkSet",
            dynamic(
                Some("prod"),
                json!({
                    "metadata": { "name": "partners" },
                    "spec": { "nets": ["10.0.0.0/24", "10.0.1.0/24"] }
                }),
            ),
        );
        assert_eq!(net_set.namespace.as_deref(), Some("prod"));
        assert!(net_set.detail.as_deref().unwrap().contains("2 nets"));
        let tier = resource_summary(
            "Tier",
            dynamic(
                None,
                json!({ "metadata": { "name": "security" }, "spec": { "order": 500 } }),
            ),
        );
        assert_eq!(tier.detail.as_deref(), Some("order=500"));
        let ipam = resource_summary(
            "IPAMConfig",
            dynamic(
                None,
                json!({
                    "metadata": { "name": "default" },
                    "spec": { "strictAffinity": false, "autoAllocateBlocks": true }
                }),
            ),
        );
        assert_eq!(
            ipam.detail.as_deref(),
            Some("strictAffinity=false · autoAllocateBlocks=true")
        );
        let reservation = resource_summary(
            "IPReservation",
            dynamic(
                None,
                json!({
                    "metadata": { "name": "reserved" },
                    "spec": { "reservedCIDRs": ["10.0.0.1/32"] }
                }),
            ),
        );
        assert_eq!(
            reservation.detail.as_deref(),
            Some("reservedCIDRs=10.0.0.1/32")
        );
    }

    #[test]
    fn v3_status_explains_unavailable_and_forbidden_modes() {
        assert!(CalicoV3Status::Available.notice().is_none());
        assert!(
            CalicoV3Status::Unavailable
                .notice()
                .unwrap()
                .contains("404")
        );
        assert!(CalicoV3Status::Forbidden.notice().unwrap().contains("403"));
        assert!(
            CalicoV3Status::Error("boom".into())
                .notice()
                .unwrap()
                .contains("boom")
        );
        assert!(!CalicoV3Status::Unavailable.is_available());
    }

    async fn probe_status_with(code: u16, reason: &str) -> CalicoV3Status {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let client = kube::Client::try_from(kube::Config::new(url.parse().unwrap())).unwrap();
        let kube = KubeClient::from_client(client);
        let reason = reason.to_string();
        let server = tokio::spawn(async move {
            let (socket, _) = listener.accept().await.unwrap();
            let mut stream = BufReader::new(socket);
            let mut line = String::new();
            stream.read_line(&mut line).await.unwrap();
            assert!(line.starts_with("GET /apis/projectcalico.org/v3"), "{line}");
            loop {
                line.clear();
                assert!(stream.read_line(&mut line).await.unwrap() > 0);
                if line == "\r\n" {
                    break;
                }
            }
            let body = json!({
                "apiVersion": "v1",
                "kind": "Status",
                "metadata": {},
                "status": "Failure",
                "message": "probe failed",
                "reason": "NotFound",
                "code": code
            })
            .to_string();
            let response = format!(
                "HTTP/1.1 {code} {reason}\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            );
            stream
                .get_mut()
                .write_all(response.as_bytes())
                .await
                .unwrap();
        });
        let status = kube.calico_v3_status().await;
        server.await.unwrap();
        status
    }

    #[tokio::test]
    async fn v3_probe_maps_404_and_403_and_200() {
        assert_eq!(
            probe_status_with(404, "Not Found").await,
            CalicoV3Status::Unavailable
        );
        assert_eq!(
            probe_status_with(403, "Forbidden").await,
            CalicoV3Status::Forbidden
        );
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let client = kube::Client::try_from(kube::Config::new(url.parse().unwrap())).unwrap();
        let kube = KubeClient::from_client(client);
        let server = tokio::spawn(async move {
            let (socket, _) = listener.accept().await.unwrap();
            let mut stream = BufReader::new(socket);
            let mut line = String::new();
            stream.read_line(&mut line).await.unwrap();
            loop {
                line.clear();
                assert!(stream.read_line(&mut line).await.unwrap() > 0);
                if line == "\r\n" {
                    break;
                }
            }
            let body = "{}";
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            );
            stream
                .get_mut()
                .write_all(response.as_bytes())
                .await
                .unwrap();
        });
        assert_eq!(kube.calico_v3_status().await, CalicoV3Status::Available);
        server.await.unwrap();
    }

    #[test]
    fn node_status_parses_bgp_agents_peers_and_routes() {
        let status = calico_node_status_to_summary(dynamic(
            None,
            json!({
                "metadata": { "name": "node-1" },
                "spec": { "node": "node-1" },
                "status": {
                    "agent": {
                        "birdV4": { "state": "Ready", "routerID": "10.0.0.1", "version": "2.0.12" },
                        "birdV6": { "state": "Failed" }
                    },
                    "bgp": {
                        "numberEstablishedV4": 2,
                        "numberNotEstablishedV4": 1,
                        "numberEstablishedV6": 1,
                        "numberNotEstablishedV6": 0,
                        "peersV4": [
                            { "peerIP": "192.0.2.10", "state": "Established", "type": "Node" },
                            { "peerIP": "192.0.2.11", "state": "Active", "since": "2026-01-01T00:00:00Z" }
                        ],
                        "peersV6": [
                            { "peerIP": "fd00::2", "state": "Established" }
                        ]
                    },
                    "routes": {
                        "routesV4": [{ "destination": "10.0.0.0/24" }],
                        "routesV6": []
                    },
                    "lastUpdated": "2026-01-01T00:00:00Z"
                }
            }),
        ));
        assert_eq!(status.node.as_deref(), Some("node-1"));
        assert_eq!(
            status
                .bird_v4
                .as_ref()
                .and_then(|agent| agent.state.as_deref()),
            Some("Ready")
        );
        assert_eq!(
            status
                .bird_v4
                .as_ref()
                .and_then(|agent| agent.router_id.as_deref()),
            Some("10.0.0.1")
        );
        assert_eq!(
            status
                .bird_v6
                .as_ref()
                .and_then(|agent| agent.state.as_deref()),
            Some("Failed")
        );
        assert_eq!(status.established_v4, Some(2));
        assert_eq!(status.not_established_v4, Some(1));
        assert_eq!(status.established_v6, Some(1));
        assert_eq!(status.peers.len(), 3);
        assert_eq!(status.peers[1].family, "IPv4");
        assert_eq!(status.peers[1].state, "Active");
        assert_eq!(
            status.peers[1].since.as_deref(),
            Some("2026-01-01T00:00:00Z")
        );
        assert_eq!(status.peers[2].family, "IPv6");
        assert_eq!(status.routes_v4, 1);
        assert_eq!(status.routes_v6, 0);
    }

    #[test]
    fn installation_parses_status_conditions() {
        let installation = installation_to_summary(dynamic(
            None,
            json!({
                "metadata": { "name": "default" },
                "spec": {
                    "variant": "Calico",
                    "calicoNetwork": { "bgp": "Enabled" }
                },
                "status": {
                    "conditions": [
                        {
                            "type": "Available",
                            "status": "True",
                            "reason": "Ready",
                            "message": "Calico is available",
                            "lastTransitionTime": "2026-01-01T00:00:00Z"
                        },
                        {
                            "type": "Degraded",
                            "status": "False"
                        }
                    ]
                }
            }),
        ));
        assert_eq!(installation.conditions.len(), 2);
        assert_eq!(
            installation.conditions[0].condition_type.as_deref(),
            Some("Available")
        );
        assert_eq!(installation.conditions[0].status.as_deref(), Some("True"));
        assert_eq!(installation.conditions[0].reason.as_deref(), Some("Ready"));
        assert_eq!(
            installation.conditions[0].last_transition_time.as_deref(),
            Some("2026-01-01T00:00:00Z")
        );
        assert_eq!(
            installation.conditions[1].condition_type.as_deref(),
            Some("Degraded")
        );
        assert_eq!(installation.conditions[1].status.as_deref(), Some("False"));
        assert!(installation.conditions[1].message.is_none());
    }

    #[test]
    fn pool_utilization_matches_blocks_and_flags_exhaustion() {
        let snapshot = CalicoSnapshot {
            pools: vec![
                CalicoIpPool {
                    name: "pool-a".into(),
                    cidr: "10.244.0.0/16".into(),
                    block_size: Some(26),
                    nat_outgoing: Some(true),
                    assignment_mode: None,
                    allowed_uses: vec![],
                    node_selector: None,
                    encapsulation: None,
                    disabled: false,
                    age_secs: 10,
                },
                CalicoIpPool {
                    name: "pool-b".into(),
                    cidr: "10.245.0.0/16".into(),
                    block_size: Some(26),
                    nat_outgoing: Some(true),
                    assignment_mode: None,
                    allowed_uses: vec![],
                    node_selector: None,
                    encapsulation: None,
                    disabled: false,
                    age_secs: 10,
                },
            ],
            ipam_blocks: vec![
                CalicoIpamBlock {
                    cidr: "10.244.0.0/26".into(),
                    node: Some("node-1".into()),
                    state: Some("confirmed".into()),
                    allocated: 9,
                    total: 10,
                    age_secs: 10,
                },
                CalicoIpamBlock {
                    cidr: "10.244.1.0/26".into(),
                    node: Some("node-2".into()),
                    state: Some("confirmed".into()),
                    allocated: 1,
                    total: 10,
                    age_secs: 10,
                },
                CalicoIpamBlock {
                    cidr: "10.245.0.0/26".into(),
                    node: Some("node-1".into()),
                    state: Some("confirmed".into()),
                    allocated: 10,
                    total: 10,
                    age_secs: 10,
                },
            ],
            ..Default::default()
        };
        let utilization = snapshot.pool_utilization();
        assert_eq!(utilization.len(), 2);
        assert_eq!(utilization[0].blocks, 2);
        assert_eq!(utilization[0].allocated, 10);
        assert_eq!(utilization[0].total, 20);
        assert_eq!(utilization[0].percent(), 50.0);
        assert!(!utilization[0].is_high());
        assert!(utilization[1].is_full());
        assert!(utilization[1].is_high());
    }

    #[tokio::test]
    async fn calico_snapshot_survives_partial_forbidden_resources() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let client = kube::Client::try_from(kube::Config::new(url.parse().unwrap())).unwrap();
        let kube = KubeClient::from_client(client);
        let server = tokio::spawn(async move {
            for _ in 0..21 {
                let (socket, _) = listener.accept().await.unwrap();
                let mut stream = BufReader::new(socket);
                let path = read_request_path(&mut stream).await;
                let (code, reason, body) = match path.as_str() {
                    "/apis/operator.tigera.io/v1/installations" => (
                        200,
                        "OK",
                        list_body(
                            "operator.tigera.io/v1",
                            "Installation",
                            vec![json!({
                                "metadata": { "name": "default" },
                                "spec": { "variant": "Calico" }
                            })],
                        ),
                    ),
                    "/apis/crd.projectcalico.org/v1/ippools" => (
                        200,
                        "OK",
                        list_body(
                            "crd.projectcalico.org/v1",
                            "IPPool",
                            vec![json!({
                                "metadata": { "name": "default-ipv4-ippool" },
                                "spec": { "cidr": "10.244.0.0/16", "blockSize": 26 }
                            })],
                        ),
                    ),
                    "/apis/crd.projectcalico.org/v1/ipamblocks"
                    | "/apis/crd.projectcalico.org/v1/networkpolicies"
                    | "/apis/crd.projectcalico.org/v1/caliconodestatuses" => (
                        403,
                        "Forbidden",
                        status_body(403, "Forbidden", &format!("{path} is forbidden")),
                    ),
                    "/apis/projectcalico.org/v3" => {
                        (404, "Not Found", status_body(404, "NotFound", "not found"))
                    }
                    _ => (
                        200,
                        "OK",
                        list_body("crd.projectcalico.org/v1", "List", vec![]),
                    ),
                };
                respond_json(stream.get_mut(), code, reason, &body).await;
            }
        });

        let snapshot = kube
            .list_calico()
            .await
            .unwrap()
            .expect("core resources were readable");
        assert_eq!(snapshot.pools.len(), 1);
        assert_eq!(snapshot.pools[0].cidr, "10.244.0.0/16");
        assert_eq!(
            snapshot
                .installation
                .as_ref()
                .map(|installation| installation.name.as_str()),
            Some("default")
        );
        assert_eq!(snapshot.v3, CalicoV3Status::Unavailable);
        assert!(!snapshot.node_status_available);
        assert_eq!(
            snapshot.access_warnings.len(),
            3,
            "{:?}",
            snapshot.access_warnings
        );
        for kind in ["IPAMBlock", "NetworkPolicy", "CalicoNodeStatus"] {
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

    async fn list_calico_core_responses(
        installations: (u16, &'static str, &'static str),
        pools: (u16, &'static str, &'static str),
    ) -> Result<Option<CalicoSnapshot>> {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let client = kube::Client::try_from(kube::Config::new(url.parse().unwrap())).unwrap();
        let kube = KubeClient::from_client(client);
        let server = tokio::spawn(async move {
            for (code, reason, message) in [installations, pools] {
                let (socket, _) = listener.accept().await.unwrap();
                let mut stream = BufReader::new(socket);
                let _ = read_request_path(&mut stream).await;
                let body = status_body(code, reason, message);
                respond_json(stream.get_mut(), code, reason, &body).await;
            }
        });
        let result = kube.list_calico().await;
        server.await.unwrap();
        result
    }

    #[tokio::test]
    async fn calico_core_forbidden_is_an_error_not_absence() {
        let error = list_calico_core_responses(
            (403, "Forbidden", "installations is forbidden"),
            (403, "Forbidden", "ippools is forbidden"),
        )
        .await
        .unwrap_err()
        .to_string();
        assert!(
            error.contains("403") || error.to_lowercase().contains("forbidden"),
            "{error}"
        );
    }

    #[tokio::test]
    async fn calico_core_mixed_404_and_403_is_an_error_not_absence() {
        let error = list_calico_core_responses(
            (404, "Not Found", "not found"),
            (403, "Forbidden", "ippools is forbidden"),
        )
        .await
        .unwrap_err()
        .to_string();
        assert!(
            error.contains("403") || error.to_lowercase().contains("forbidden"),
            "{error}"
        );
    }

    #[tokio::test]
    #[ignore = "requires a live Calico cluster via KUBECONFIG or ~/.kube/config"]
    async fn live_calico_snapshot_reports_cluster_state() {
        let kube = KubeClient::new(None)
            .await
            .expect("connect to the configured Kubernetes cluster");
        let snapshot = kube
            .list_calico()
            .await
            .expect("list Calico resources")
            .expect("the live cluster should have Calico CRDs");
        eprintln!(
            "live Calico snapshot: installation={:?}, pools={}, blocks={}, policies={}, bgp_configs={}, bgp_peers={}, resources={}, node_statuses={}, node_status_available={}, v3={:?}, access_warnings={:?}",
            snapshot
                .installation
                .as_ref()
                .map(|value| value.name.as_str()),
            snapshot.pools.len(),
            snapshot.ipam_blocks.len(),
            snapshot.policies.len(),
            snapshot.bgp_configs.len(),
            snapshot.bgp_peers.len(),
            snapshot.resources.len(),
            snapshot.node_statuses.len(),
            snapshot.node_status_available,
            snapshot.v3,
            snapshot.access_warnings
        );
    }
}
