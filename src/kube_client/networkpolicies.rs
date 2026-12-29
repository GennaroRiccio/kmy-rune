//! NetworkPolicy listing and selector summarisation.
//!
//! A policy is only useful when it can be read: the API models peers, selectors
//! and ports as nested enums, so this module flattens them into strings the UI
//! can show next to the pods they apply to.

use std::collections::BTreeMap;

use k8s_openapi::api::networking::v1::{
    IPBlock, NetworkPolicy, NetworkPolicyPeer as K8sPeer, NetworkPolicyPort as K8sPort,
};
use k8s_openapi::apimachinery::pkg::apis::meta::v1::LabelSelector;
use k8s_openapi::apimachinery::pkg::util::intstr::IntOrString;
use kube::{Api, ResourceExt};
use serde::{Deserialize, Serialize};
use tracing::instrument;

use super::KubeClient;
use crate::error::{Error, Result};

/// A label selector flattened for display and matching.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LabelSelectorSummary {
    /// Exact `key=value` pairs.
    pub match_labels: BTreeMap<String, String>,
    /// Set-based requirements, already formatted (e.g. `tier In (web, api)`).
    pub expressions: Vec<String>,
}

impl LabelSelectorSummary {
    /// Flatten an API selector; `None` and the empty selector both match all.
    pub fn from_selector(selector: &LabelSelector) -> Self {
        let match_labels = selector.match_labels.clone().unwrap_or_default();
        let expressions = selector
            .match_expressions
            .as_ref()
            .map(|requirements| {
                requirements
                    .iter()
                    .map(|requirement| {
                        let values = requirement.values.as_deref().unwrap_or(&[]);
                        if values.is_empty() {
                            format!("{} {}", requirement.key, requirement.operator)
                        } else {
                            format!(
                                "{} {} ({})",
                                requirement.key,
                                requirement.operator,
                                values.join(", ")
                            )
                        }
                    })
                    .collect()
            })
            .unwrap_or_default();
        Self {
            match_labels,
            expressions,
        }
    }

    /// Whether the selector accepts an object with these labels.
    ///
    /// Set-based requirements are re-parsed from the stored text so the summary
    /// stays a plain data type; the format is the one [`Self::from_selector`]
    /// writes.
    pub fn matches(&self, labels: &BTreeMap<String, String>) -> bool {
        if !self
            .match_labels
            .iter()
            .all(|(key, value)| labels.get(key) == Some(value))
        {
            return false;
        }
        self.expressions.iter().all(|expression| {
            let Some((key, rest)) = expression.split_once(' ') else {
                return false;
            };
            let (operator, values) = match rest.split_once(' ') {
                Some((operator, values)) => (operator, Some(values)),
                None => (rest, None),
            };
            let values: Vec<&str> = values
                .map(|values| {
                    values
                        .trim_start_matches('(')
                        .trim_end_matches(')')
                        .split(", ")
                        .collect()
                })
                .unwrap_or_default();
            match operator {
                "In" => labels
                    .get(key)
                    .is_some_and(|value| values.contains(&value.as_str())),
                "NotIn" => labels
                    .get(key)
                    .is_none_or(|value| !values.contains(&value.as_str())),
                "Exists" => labels.contains_key(key),
                "DoesNotExist" => !labels.contains_key(key),
                _ => true,
            }
        })
    }

    /// True when the selector has no constraints.
    pub fn is_empty(&self) -> bool {
        self.match_labels.is_empty() && self.expressions.is_empty()
    }

    /// Human-readable form: `app=web, tier In (api)`.
    pub fn describe(&self) -> String {
        if self.is_empty() {
            return "<all pods>".to_string();
        }
        let mut parts: Vec<String> = self
            .match_labels
            .iter()
            .map(|(key, value)| format!("{key}={value}"))
            .collect();
        parts.extend(self.expressions.iter().cloned());
        parts.join(", ")
    }
}

/// One peer of a policy rule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkPolicyPeerSummary {
    pub pod_selector: Option<LabelSelectorSummary>,
    pub namespace_selector: Option<LabelSelectorSummary>,
    /// CIDR, with ` except …` appended when the API carried exclusions.
    pub ip_block: Option<String>,
}

impl NetworkPolicyPeerSummary {
    /// Readable form: `pods{app=web} in namespaces{team=shop}`.
    pub fn describe(&self) -> String {
        let mut parts = Vec::new();
        if let Some(selector) = &self.pod_selector {
            parts.push(format!("pods{{{}}}", selector.describe()));
        }
        if let Some(selector) = &self.namespace_selector {
            parts.push(format!("namespaces{{{}}}", selector.describe()));
        }
        if let Some(block) = &self.ip_block {
            parts.push(format!("ip{block}"));
        }
        if parts.is_empty() {
            "<all sources>".to_string()
        } else {
            parts.join(" in ")
        }
    }
}

/// One ingress or egress rule.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkPolicyRuleSummary {
    pub peers: Vec<NetworkPolicyPeerSummary>,
    /// Ports as `TCP/80`, `UDP/53` or `TCP/8000-9000`; empty means all ports.
    pub ports: Vec<String>,
}

impl NetworkPolicyRuleSummary {
    /// Readable one-line rule.
    pub fn describe(&self) -> String {
        let sources = if self.peers.is_empty() {
            "all sources".to_string()
        } else {
            self.peers
                .iter()
                .map(NetworkPolicyPeerSummary::describe)
                .collect::<Vec<_>>()
                .join(" | ")
        };
        let ports = if self.ports.is_empty() {
            "all ports".to_string()
        } else {
            self.ports.join(", ")
        };
        format!("{ports} from {sources}")
    }
}

/// Summary of a Kubernetes NetworkPolicy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkPolicySummary {
    pub name: String,
    pub namespace: String,
    pub pod_selector: LabelSelectorSummary,
    /// `Ingress`, `Egress`, or both.
    pub policy_types: Vec<String>,
    pub ingress: Vec<NetworkPolicyRuleSummary>,
    pub egress: Vec<NetworkPolicyRuleSummary>,
    pub age_secs: i64,
}

impl NetworkPolicySummary {
    /// Whether the policy applies to a pod with these labels in its namespace.
    pub fn selects(&self, namespace: &str, labels: &BTreeMap<String, String>) -> bool {
        self.namespace == namespace && self.pod_selector.matches(labels)
    }

    /// Whether the policy covers ingress traffic.
    pub fn covers_ingress(&self) -> bool {
        self.policy_types.iter().any(|t| t == "Ingress")
    }

    /// Whether the policy covers egress traffic.
    pub fn covers_egress(&self) -> bool {
        self.policy_types.iter().any(|t| t == "Egress")
    }
}

impl KubeClient {
    /// List NetworkPolicies in every namespace.
    #[instrument(skip(self))]
    pub async fn list_network_policies(&self) -> Result<Vec<NetworkPolicySummary>> {
        let api: Api<NetworkPolicy> = Api::all(self.client().clone());
        let policies = api.list(&Default::default()).await.map_err(Error::from)?;
        Ok(policies
            .items
            .into_iter()
            .map(network_policy_to_summary)
            .collect())
    }
}

pub(crate) fn network_policy_to_summary(policy: NetworkPolicy) -> NetworkPolicySummary {
    let name = policy.name_any();
    let namespace = policy.namespace().unwrap_or_default();
    let age_secs = super::age_secs(&policy);

    let spec = policy.spec.as_ref();
    // An omitted selector means "every pod in the namespace".
    let pod_selector = spec
        .and_then(|s| s.pod_selector.as_ref())
        .map(LabelSelectorSummary::from_selector)
        .unwrap_or_default();
    // The API defaults an omitted `policyTypes` to Ingress.
    let policy_types = spec
        .and_then(|s| s.policy_types.clone())
        .filter(|types| !types.is_empty())
        .unwrap_or_else(|| vec!["Ingress".to_string()]);

    let ingress = spec
        .and_then(|s| s.ingress.as_ref())
        .map(|rules| {
            rules
                .iter()
                .map(|rule| NetworkPolicyRuleSummary {
                    peers: rule
                        .from
                        .as_deref()
                        .unwrap_or(&[])
                        .iter()
                        .map(peer_to_summary)
                        .collect(),
                    ports: rule
                        .ports
                        .as_deref()
                        .unwrap_or(&[])
                        .iter()
                        .map(port)
                        .collect(),
                })
                .collect()
        })
        .unwrap_or_default();

    let egress = spec
        .and_then(|s| s.egress.as_ref())
        .map(|rules| {
            rules
                .iter()
                .map(|rule| NetworkPolicyRuleSummary {
                    peers: rule
                        .to
                        .as_deref()
                        .unwrap_or(&[])
                        .iter()
                        .map(peer_to_summary)
                        .collect(),
                    ports: rule
                        .ports
                        .as_deref()
                        .unwrap_or(&[])
                        .iter()
                        .map(port)
                        .collect(),
                })
                .collect()
        })
        .unwrap_or_default();

    NetworkPolicySummary {
        name,
        namespace,
        pod_selector,
        policy_types,
        ingress,
        egress,
        age_secs,
    }
}

fn peer_to_summary(peer: &K8sPeer) -> NetworkPolicyPeerSummary {
    NetworkPolicyPeerSummary {
        pod_selector: peer
            .pod_selector
            .as_ref()
            .map(LabelSelectorSummary::from_selector),
        namespace_selector: peer
            .namespace_selector
            .as_ref()
            .map(LabelSelectorSummary::from_selector),
        ip_block: peer.ip_block.as_ref().map(ip_block),
    }
}

fn ip_block(block: &IPBlock) -> String {
    match &block.except {
        Some(except) if !except.is_empty() => {
            format!(" {} except {}", block.cidr, except.join(", "))
        }
        _ => format!(" {}", block.cidr),
    }
}

fn port(port: &K8sPort) -> String {
    let protocol = port.protocol.clone().unwrap_or_else(|| "TCP".to_string());
    let value = match &port.port {
        Some(number_or_name) => match number_or_name {
            IntOrString::Int(number) => number.to_string(),
            IntOrString::String(name) => name.clone(),
        },
        None => return protocol,
    };
    match port.end_port {
        Some(end) => format!("{protocol}/{value}-{end}"),
        None => format!("{protocol}/{value}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(key, value)| (key.to_string(), value.to_string()))
            .collect()
    }

    #[test]
    fn selectors_match_labels_and_set_expressions() {
        let summary = LabelSelectorSummary {
            match_labels: labels(&[("app", "web")]),
            expressions: vec!["tier In (frontend, backend)".to_string()],
        };
        assert!(summary.matches(&labels(&[("app", "web"), ("tier", "backend")])));
        assert!(!summary.matches(&labels(&[("app", "db"), ("tier", "backend")])));
        assert!(!summary.matches(&labels(&[("app", "web"), ("tier", "cache")])));
    }

    #[test]
    fn an_empty_selector_matches_everything() {
        let summary = LabelSelectorSummary::default();
        assert!(summary.is_empty());
        assert!(summary.matches(&labels(&[("app", "web")])));
        assert_eq!(summary.describe(), "<all pods>");
    }

    #[test]
    fn a_policy_selects_pods_only_in_its_own_namespace() {
        let policy = NetworkPolicySummary {
            name: "allow-web".to_string(),
            namespace: "shop".to_string(),
            pod_selector: LabelSelectorSummary {
                match_labels: labels(&[("app", "web")]),
                expressions: Vec::new(),
            },
            policy_types: vec!["Ingress".to_string(), "Egress".to_string()],
            ingress: Vec::new(),
            egress: Vec::new(),
            age_secs: 0,
        };
        assert!(policy.selects("shop", &labels(&[("app", "web")])));
        assert!(!policy.selects("shop", &labels(&[("app", "db")])));
        assert!(!policy.selects("staging", &labels(&[("app", "web")])));
        assert!(policy.covers_ingress());
        assert!(policy.covers_egress());
    }

    #[test]
    fn rule_descriptions_name_ports_and_peers() {
        let rule = NetworkPolicyRuleSummary {
            peers: vec![NetworkPolicyPeerSummary {
                pod_selector: Some(LabelSelectorSummary {
                    match_labels: labels(&[("role", "db")]),
                    expressions: Vec::new(),
                }),
                namespace_selector: None,
                ip_block: None,
            }],
            ports: vec!["TCP/5432".to_string()],
        };
        assert_eq!(rule.describe(), "TCP/5432 from pods{role=db}");
    }
}
