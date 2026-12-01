//! Alerting engine: evaluates rules against cluster state and dispatches notifications.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tokio::sync::RwLock;
use tracing::{info, instrument, warn};

use crate::config::{AlertSeverity, AlertingConfig, NotificationType};
use crate::kube_client::{deployments::DeploymentSummary, nodes::NodeSummary, pods::PodSummary};

/// A fired alert instance.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Alert {
    pub id: String,
    pub rule_name: String,
    pub resource_type: String,
    pub resource_name: String,
    pub namespace: Option<String>,
    pub message: String,
    pub severity: AlertSeverity,
    pub fired_at: chrono::DateTime<chrono::Utc>,
    pub resolved_at: Option<chrono::DateTime<chrono::Utc>>,
}

/// The resource an alert refers to, plus the rule that matched it.
#[derive(Debug)]
pub struct AlertTarget<'a> {
    pub rule_name: &'a str,
    pub resource_type: &'a str,
    pub resource_name: &'a str,
    pub namespace: Option<&'a str>,
}

/// Manages alert evaluation and notification dispatch.
pub struct AlertManager {
    config: AlertingConfig,
    // Maps rule_name + resource_key -> last fired instant (for cooldown).
    cooldowns: RwLock<HashMap<String, Instant>>,
    // Active alerts.
    active: RwLock<Vec<Alert>>,
}

impl AlertManager {
    pub fn new(config: AlertingConfig) -> Self {
        Self {
            config,
            cooldowns: RwLock::new(HashMap::new()),
            active: RwLock::new(Vec::new()),
        }
    }

    /// Return a snapshot of currently active alerts.
    pub async fn active_alerts(&self) -> Vec<Alert> {
        self.active.read().await.clone()
    }

    /// Fire an alert if the cooldown has elapsed.
    #[instrument(skip(self))]
    pub async fn fire(
        &self,
        target: AlertTarget<'_>,
        message: &str,
        severity: AlertSeverity,
        cooldown_secs: u64,
    ) {
        let key = format!("{}/{}", target.rule_name, target.resource_name);
        {
            let cd = self.cooldowns.read().await;
            if let Some(last) = cd.get(&key)
                && last.elapsed() < Duration::from_secs(cooldown_secs)
            {
                return; // Still in cooldown.
            }
        }

        // Record cooldown.
        self.cooldowns
            .write()
            .await
            .insert(key.clone(), Instant::now());

        let alert = Alert {
            id: uuid::Uuid::new_v4().to_string(),
            rule_name: target.rule_name.to_string(),
            resource_type: target.resource_type.to_string(),
            resource_name: target.resource_name.to_string(),
            namespace: target.namespace.map(str::to_string),
            message: message.to_string(),
            severity,
            fired_at: chrono::Utc::now(),
            resolved_at: None,
        };

        info!(
            rule = target.rule_name,
            resource = target.resource_name,
            ?severity,
            "Alert fired"
        );

        self.active.write().await.push(alert.clone());
        self.dispatch_notification(&alert).await;
    }

    /// Resolve an alert by id.
    pub async fn resolve(&self, alert_id: &str) {
        let now = chrono::Utc::now();
        let mut active = self.active.write().await;
        for alert in active.iter_mut() {
            if alert.id == alert_id {
                alert.resolved_at = Some(now);
            }
        }
        active.retain(|a| a.resolved_at.is_none());
    }

    /// Evaluate every configured rule against the supplied snapshots.
    ///
    /// Matching is deliberately simple: `"<field> <op> <value>"` with `op` in
    /// `> >= < <= == !=`, where numeric fields compare numerically and text
    /// fields compare as strings.
    pub async fn evaluate(
        &self,
        pods: &[PodSummary],
        nodes: &[NodeSummary],
        deployments: &[DeploymentSummary],
    ) {
        for rule in &self.config.rules {
            match rule.resource_type.to_lowercase().as_str() {
                "pod" | "pods" => {
                    for pod in pods {
                        if !in_namespace(rule.namespace.as_deref(), &pod.namespace) {
                            continue;
                        }
                        let phase = pod.status.to_string();
                        let numbers = [
                            ("restarts", f64::from(pod.restarts)),
                            ("age", pod.age_secs as f64),
                        ];
                        let texts = [
                            ("phase", phase.as_str()),
                            ("status", phase.as_str()),
                            ("name", pod.name.as_str()),
                        ];
                        if condition_matches(&rule.condition, &numbers, &texts) {
                            self.fire(
                                AlertTarget {
                                    rule_name: &rule.name,
                                    resource_type: "Pod",
                                    resource_name: &pod.name,
                                    namespace: Some(&pod.namespace),
                                },
                                &format!(
                                    "pod {} matches `{}` ({} restarts, phase {})",
                                    pod.name, rule.condition, pod.restarts, phase
                                ),
                                rule.severity,
                                rule.cooldown_secs,
                            )
                            .await;
                        }
                    }
                }
                "node" | "nodes" => {
                    for node in nodes {
                        let status = match node.status {
                            crate::kube_client::nodes::NodeStatus::Ready => "Ready",
                            crate::kube_client::nodes::NodeStatus::NotReady => "NotReady",
                            crate::kube_client::nodes::NodeStatus::Unknown => "Unknown",
                            crate::kube_client::nodes::NodeStatus::SchedulingDisabled => "Cordoned",
                        };
                        let numbers = [("age", node.age_secs as f64)];
                        let texts = [("status", status), ("name", node.name.as_str())];
                        if condition_matches(&rule.condition, &numbers, &texts) {
                            self.fire(
                                AlertTarget {
                                    rule_name: &rule.name,
                                    resource_type: "Node",
                                    resource_name: &node.name,
                                    namespace: None,
                                },
                                &format!("node {} is {} (`{}`)", node.name, status, rule.condition),
                                rule.severity,
                                rule.cooldown_secs,
                            )
                            .await;
                        }
                    }
                }
                "deployment" | "deployments" => {
                    for deployment in deployments {
                        if !in_namespace(rule.namespace.as_deref(), &deployment.namespace) {
                            continue;
                        }
                        let numbers = [
                            ("replicas", f64::from(deployment.replicas)),
                            ("ready", f64::from(deployment.ready_replicas)),
                            ("available", f64::from(deployment.available_replicas)),
                            ("updated", f64::from(deployment.updated_replicas)),
                            ("age", deployment.age_secs as f64),
                        ];
                        let texts = [("name", deployment.name.as_str())];
                        if condition_matches(&rule.condition, &numbers, &texts) {
                            self.fire(
                                AlertTarget {
                                    rule_name: &rule.name,
                                    resource_type: "Deployment",
                                    resource_name: &deployment.name,
                                    namespace: Some(&deployment.namespace),
                                },
                                &format!(
                                    "deployment {} matches `{}` ({}/{} ready)",
                                    deployment.name,
                                    rule.condition,
                                    deployment.ready_replicas,
                                    deployment.replicas
                                ),
                                rule.severity,
                                rule.cooldown_secs,
                            )
                            .await;
                        }
                    }
                }
                other => {
                    warn!(resource_type = other, "Unsupported alert resource type");
                }
            }
        }
    }

    async fn dispatch_notification(&self, alert: &Alert) {
        for channel in &self.config.notifications {
            match channel.channel_type {
                NotificationType::Desktop => {
                    // Fire a desktop notification via notify-rust or similar.
                    // Placeholder: log the alert.
                    info!(
                        channel = &channel.name,
                        "[DESKTOP NOTIFY] {} — {}", alert.rule_name, alert.message
                    );
                }
                NotificationType::Webhook => {
                    let url = channel
                        .config
                        .get("url")
                        .and_then(|v| v.as_str())
                        .unwrap_or_default()
                        .to_string();
                    if !url.is_empty() {
                        let body = serde_json::to_string(alert).unwrap_or_default();
                        // Fire-and-forget HTTP POST.
                        tokio::spawn(async move {
                            if let Err(e) = reqwest::Client::new()
                                .post(&url)
                                .header("Content-Type", "application/json")
                                .body(body)
                                .send()
                                .await
                            {
                                warn!("Webhook notification failed: {e}");
                            }
                        });
                    }
                }
                NotificationType::Slack => {
                    let webhook_url = channel
                        .config
                        .get("webhook_url")
                        .and_then(|v| v.as_str())
                        .unwrap_or_default()
                        .to_string();
                    if !webhook_url.is_empty() {
                        let severity_emoji = match alert.severity {
                            AlertSeverity::Critical => "🔴",
                            AlertSeverity::Warning => "🟡",
                            AlertSeverity::Info => "🔵",
                        };
                        let text = format!(
                            "{severity_emoji} *[{}]* {}\n>{}\nResource: `{}/{}`",
                            alert.severity_label(),
                            alert.rule_name,
                            alert.message,
                            alert.namespace.as_deref().unwrap_or("-"),
                            alert.resource_name,
                        );
                        let body = serde_json::json!({ "text": text });
                        tokio::spawn(async move {
                            if let Err(e) = reqwest::Client::new()
                                .post(&webhook_url)
                                .json(&body)
                                .send()
                                .await
                            {
                                warn!("Slack notification failed: {e}");
                            }
                        });
                    }
                }
                NotificationType::Email => {
                    warn!("Email notifications not yet implemented");
                }
            }
        }
    }
}

impl Alert {
    fn severity_label(&self) -> &str {
        match self.severity {
            AlertSeverity::Critical => "CRITICAL",
            AlertSeverity::Warning => "WARNING",
            AlertSeverity::Info => "INFO",
        }
    }
}
/// Whether a resource in `namespace` falls inside the rule's namespace filter.
fn in_namespace(rule_namespace: Option<&str>, namespace: &str) -> bool {
    rule_namespace.is_none_or(|expected| expected == namespace)
}

/// Evaluate a `"<field> <op> <value>"` condition against numeric and text fields.
///
/// Unknown fields, malformed conditions and operators that do not apply to the
/// field's type all evaluate to `false` rather than firing an alert.
fn condition_matches(condition: &str, numbers: &[(&str, f64)], texts: &[(&str, &str)]) -> bool {
    let mut parts = condition.split_whitespace();
    let (Some(field), Some(operator), Some(expected)) = (parts.next(), parts.next(), parts.next())
    else {
        return false;
    };

    if let Some((_, actual)) = numbers.iter().find(|(name, _)| *name == field) {
        let Ok(expected) = expected.parse::<f64>() else {
            return false;
        };
        return match operator {
            ">" => *actual > expected,
            ">=" => *actual >= expected,
            "<" => *actual < expected,
            "<=" => *actual <= expected,
            "==" | "=" => (*actual - expected).abs() < f64::EPSILON,
            "!=" => (*actual - expected).abs() >= f64::EPSILON,
            _ => false,
        };
    }

    if let Some((_, actual)) = texts.iter().find(|(name, _)| *name == field) {
        return match operator {
            "==" | "=" => *actual == expected,
            "!=" => *actual != expected,
            _ => false,
        };
    }

    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numeric_comparisons() {
        let numbers = [("restarts", 7.0)];
        assert!(condition_matches("restarts > 5", &numbers, &[]));
        assert!(condition_matches("restarts >= 7", &numbers, &[]));
        assert!(!condition_matches("restarts < 7", &numbers, &[]));
        assert!(condition_matches("restarts == 7", &numbers, &[]));
        assert!(!condition_matches("restarts != 7", &numbers, &[]));
    }

    #[test]
    fn text_comparisons() {
        let texts = [("phase", "CrashLoopBackOff")];
        assert!(condition_matches("phase == CrashLoopBackOff", &[], &texts));
        assert!(!condition_matches("phase == Running", &[], &texts));
    }

    #[test]
    fn malformed_conditions_never_match() {
        assert!(!condition_matches("restarts >", &[("restarts", 1.0)], &[]));
        assert!(!condition_matches("missing > 1", &[("restarts", 1.0)], &[]));
        assert!(!condition_matches(
            "restarts > abc",
            &[("restarts", 1.0)],
            &[]
        ));
        assert!(!condition_matches("phase > x", &[], &[("phase", "x")]));
    }
}
