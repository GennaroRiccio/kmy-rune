//! Cluster overview: headline counters, workload graphs and recent alerts.

use std::collections::BTreeMap;

use rune::tok::{self, type_};
use rune::{Color, El, Shape, canvas, col, el, row, text};

use crate::kube_client::{
    deployments::DeploymentSummary,
    events::EventType,
    nodes::NodeStatus,
    pods::{PodPhase, PodSummary},
    resources::{DaemonSetSummary, JobSummary, StatefulSetSummary},
};
use crate::ui::components::{age, card, empty, section_title};
use crate::ui::state::{AppState, NavTab};
use crate::ui::theme;

pub fn view(s: &AppState, t: &tok::Theme) -> El {
    let running = s
        .pods
        .iter()
        .filter(|p| matches!(p.status, PodPhase::Running))
        .count();
    let failing = s
        .pods
        .iter()
        .filter(|p| {
            matches!(
                p.status,
                PodPhase::Failed
                    | PodPhase::CrashLoopBackOff
                    | PodPhase::ImagePullBackOff
                    | PodPhase::Error
            )
        })
        .count();
    let ready_deployments = s
        .deployments
        .iter()
        .filter(|d| d.replicas == d.ready_replicas && d.replicas > 0)
        .count();

    col()
        .w_full()
        .h_full()
        .min_h(0.0)
        .gap(tok::space::S6)
        .scroll(rune::ScrollSpec::default())
        .child(text("Cluster overview").font(type_::TITLE).color(t.text))
        .child(
            row()
                .w_full()
                .flex_wrap()
                .gap(tok::space::S3)
                .child(counter(
                    "Nodes ready",
                    &format!("{} / {}", s.healthy_node_count(), s.nodes.len()),
                    theme::health(s.healthy_node_count() == s.nodes.len() && !s.nodes.is_empty()),
                    NavTab::Nodes,
                    t,
                ))
                .child(counter(
                    "Pods running",
                    &format!("{running} / {}", s.pods.len()),
                    theme::good(),
                    NavTab::Pods,
                    t,
                ))
                .child(counter(
                    "Pods failing",
                    &failing.to_string(),
                    if failing == 0 {
                        theme::good()
                    } else {
                        theme::bad()
                    },
                    NavTab::Pods,
                    t,
                ))
                .child(counter(
                    "Deployments ready",
                    &format!("{ready_deployments} / {}", s.deployments.len()),
                    theme::good(),
                    NavTab::Deployments,
                    t,
                ))
                .child(counter(
                    "Active alerts",
                    &s.active_alerts.len().to_string(),
                    if s.active_alerts.is_empty() {
                        theme::good()
                    } else {
                        theme::bad()
                    },
                    NavTab::Alerts,
                    t,
                )),
        )
        .child(
            row()
                .w_full()
                .flex_wrap()
                .gap(tok::space::S3)
                .child(pod_distribution_card(s, t))
                .child(workload_readiness_card(s, t)),
        )
        .child(attention(s, t))
        .child(section_title("Recent alerts", t))
        .child(if s.active_alerts.is_empty() {
            empty("No active alerts.", t)
        } else {
            col()
                .w_full()
                .gap(tok::space::S2)
                .child(s.active_alerts.iter().rev().take(6).fold(
                    col().w_full().gap(tok::space::S2),
                    |list, alert| {
                        list.child(
                            card(t)
                                .child(
                                    row()
                                        .w_full()
                                        .gap(tok::space::S2)
                                        .items_center()
                                        .child(
                                            text(theme::severity_label(alert.severity))
                                                .font(type_::SECTION)
                                                .color(theme::severity(alert.severity)),
                                        )
                                        .child(
                                            text(alert.rule_name.clone())
                                                .font(type_::BODY)
                                                .color(t.text)
                                                .truncate(),
                                        )
                                        .child(el().grow(1.0))
                                        .child(
                                            text(format!(
                                                "{} ago",
                                                age(chrono::Utc::now()
                                                    .signed_duration_since(alert.fired_at)
                                                    .num_seconds())
                                            ))
                                            .font(type_::LABEL)
                                            .color(t.text_secondary),
                                        ),
                                )
                                .child(
                                    text(alert.message.clone())
                                        .font(type_::BODY)
                                        .color(t.text_secondary),
                                ),
                        )
                    },
                ))
                .child(el().grow(1.0))
        })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PodBucket {
    Running,
    Pending,
    Succeeded,
    Failing,
    Terminating,
    Other,
}

impl PodBucket {
    const ALL: [Self; 6] = [
        Self::Running,
        Self::Pending,
        Self::Succeeded,
        Self::Failing,
        Self::Terminating,
        Self::Other,
    ];

    fn of(phase: &PodPhase) -> Self {
        match phase {
            PodPhase::Running => Self::Running,
            PodPhase::Pending => Self::Pending,
            PodPhase::Succeeded | PodPhase::Completed => Self::Succeeded,
            PodPhase::Failed
            | PodPhase::CrashLoopBackOff
            | PodPhase::ImagePullBackOff
            | PodPhase::Error => Self::Failing,
            PodPhase::Terminating => Self::Terminating,
            PodPhase::Unknown | PodPhase::Other(_) => Self::Other,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Running => "Running",
            Self::Pending => "Pending",
            Self::Succeeded => "Completed",
            Self::Failing => "Failing",
            Self::Terminating => "Terminating",
            Self::Other => "Other",
        }
    }

    fn color(self, t: &tok::Theme) -> Color {
        match self {
            Self::Running => theme::good(),
            Self::Pending | Self::Terminating => theme::warn(),
            Self::Succeeded => theme::info(),
            Self::Failing => theme::bad(),
            Self::Other => t.text_secondary,
        }
    }
}

/// Pod counts by coarse phase, omitting buckets with no pods.
fn pod_distribution(pods: &[PodSummary]) -> Vec<(PodBucket, usize)> {
    let mut counts = [0usize; PodBucket::ALL.len()];
    for pod in pods {
        let bucket = PodBucket::of(&pod.status);
        if let Some(index) = PodBucket::ALL.iter().position(|b| *b == bucket) {
            counts[index] += 1;
        }
    }
    PodBucket::ALL
        .into_iter()
        .zip(counts)
        .filter(|(_, count)| *count > 0)
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct NamespaceCount {
    namespace: String,
    total: usize,
    failing: usize,
}

/// Pods per namespace, largest first with the namespace name breaking ties.
fn namespace_distribution(pods: &[PodSummary]) -> Vec<NamespaceCount> {
    let mut counts: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
    for pod in pods {
        let entry = counts.entry(pod.namespace.as_str()).or_default();
        entry.0 += 1;
        if PodBucket::of(&pod.status) == PodBucket::Failing {
            entry.1 += 1;
        }
    }
    let mut rows: Vec<_> = counts
        .into_iter()
        .map(|(namespace, (total, failing))| NamespaceCount {
            namespace: namespace.to_string(),
            total,
            failing,
        })
        .collect();
    rows.sort_by(|a, b| {
        b.total
            .cmp(&a.total)
            .then_with(|| a.namespace.cmp(&b.namespace))
    });
    rows
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct WorkloadReadiness {
    kind: &'static str,
    count: usize,
    ready: usize,
    desired: usize,
}

fn positive(value: i32) -> usize {
    value.max(0) as usize
}

/// Aggregate ready / desired replicas (or Job completions) per workload kind.
fn workload_readiness(
    deployments: &[DeploymentSummary],
    stateful_sets: &[StatefulSetSummary],
    daemon_sets: &[DaemonSetSummary],
    jobs: &[JobSummary],
) -> Vec<WorkloadReadiness> {
    let deployments_row = WorkloadReadiness {
        kind: "Deployments",
        count: deployments.len(),
        ready: deployments.iter().map(|d| positive(d.ready_replicas)).sum(),
        desired: deployments.iter().map(|d| positive(d.replicas)).sum(),
    };
    let stateful_row = WorkloadReadiness {
        kind: "StatefulSets",
        count: stateful_sets.len(),
        ready: stateful_sets
            .iter()
            .map(|s| positive(s.ready_replicas))
            .sum(),
        desired: stateful_sets.iter().map(|s| positive(s.replicas)).sum(),
    };
    let daemon_row = WorkloadReadiness {
        kind: "DaemonSets",
        count: daemon_sets.len(),
        ready: daemon_sets.iter().map(|d| positive(d.ready)).sum(),
        desired: daemon_sets.iter().map(|d| positive(d.desired)).sum(),
    };
    let jobs_row = WorkloadReadiness {
        kind: "Jobs",
        count: jobs.len(),
        ready: jobs.iter().map(|j| positive(j.succeeded)).sum(),
        desired: jobs.iter().map(|j| positive(j.completions)).sum(),
    };
    vec![deployments_row, stateful_row, daemon_row, jobs_row]
}

fn pod_distribution_card(s: &AppState, t: &tok::Theme) -> El {
    let distribution = pod_distribution(&s.pods);
    let total: usize = distribution.iter().map(|(_, count)| *count).sum();
    let mut panel = card(t)
        .key("overview-pod-distribution")
        .grow(1.0)
        .min_w(340.0)
        .hover_fill(t.hover)
        .focusable(true)
        .on_press(|st: &mut AppState| st.active_tab = NavTab::Pods)
        .child(
            row()
                .w_full()
                .items_center()
                .gap(tok::space::S2)
                .child(section_title("Pod distribution", t))
                .child(el().grow(1.0))
                .child(
                    text(format!("{total} pods"))
                        .font(type_::LABEL)
                        .color(t.text_secondary),
                ),
        );
    if total == 0 {
        return panel.child(empty("No pods reported yet.", t));
    }

    let mut shape = Shape::new()
        .view_box(1000.0, 16.0)
        .rect([0.0, 0.0, 1000.0, 16.0], t.control_track);
    let mut x = 0.0;
    for (bucket, count) in &distribution {
        let width = *count as f32 / total as f32 * 1000.0;
        shape = shape.rect([x, 0.0, width, 16.0], bucket.color(t));
        x += width;
    }
    panel = panel.child(canvas(shape).w_full().h(18.0));

    let mut legend = row().w_full().flex_wrap().gap(tok::space::S3);
    for (bucket, count) in &distribution {
        legend = legend.child(
            row()
                .items_center()
                .gap(tok::space::S2)
                .child(el().size(8.0, 8.0).radius(2.0).fill(bucket.color(t)))
                .child(
                    text(bucket.label())
                        .font(type_::LABEL)
                        .color(t.text_secondary),
                )
                .child(text(count.to_string()).font(type_::LABEL).color(t.text)),
        );
    }
    panel = panel.child(legend);

    let namespaces = namespace_distribution(&s.pods);
    if !namespaces.is_empty() {
        panel = panel.child(section_title("By namespace", t));
        let max = namespaces[0].total.max(1) as f32;
        for entry in namespaces.iter().take(5) {
            let width = (entry.total as f32 / max * 100.0).max(2.0);
            let color = if entry.failing > 0 {
                theme::warn()
            } else {
                theme::info()
            };
            let bar = Shape::new()
                .view_box(100.0, 8.0)
                .rounded_rect([0.0, 0.0, 100.0, 8.0], 4.0, t.control_track)
                .rounded_rect([0.0, 0.0, width, 8.0], 4.0, color);
            panel = panel.child(
                row()
                    .w_full()
                    .items_center()
                    .gap(tok::space::S2)
                    .child(
                        text(entry.namespace.clone())
                            .font(type_::LABEL)
                            .color(t.text)
                            .w(120.0)
                            .truncate(),
                    )
                    .child(canvas(bar).grow(1.0).min_w(40.0).h(8.0))
                    .child(
                        text(entry.total.to_string())
                            .font(type_::LABEL)
                            .color(t.text_secondary)
                            .w(32.0),
                    ),
            );
        }
        let extra = namespaces.len().saturating_sub(5);
        if extra > 0 {
            panel = panel.child(
                text(format!("+{extra} more namespaces"))
                    .font(type_::LABEL)
                    .color(t.text_secondary),
            );
        }
    }
    panel
}

fn workload_readiness_card(s: &AppState, t: &tok::Theme) -> El {
    let rows = workload_readiness(&s.deployments, &s.stateful_sets, &s.daemon_sets, &s.jobs);
    let mut panel = card(t)
        .key("overview-workload-readiness")
        .grow(1.0)
        .min_w(340.0)
        .hover_fill(t.hover)
        .focusable(true)
        .on_press(|st: &mut AppState| st.active_tab = NavTab::Deployments)
        .child(section_title("Workload readiness", t));
    let present: Vec<_> = rows.iter().filter(|row| row.count > 0).collect();
    if present.is_empty() {
        panel = panel.child(empty("No workloads reported yet.", t));
    } else {
        for entry in present {
            let (color, fraction) = if entry.desired == 0 {
                (t.text_secondary, 0.0)
            } else {
                let fraction = (entry.ready as f32 / entry.desired as f32).clamp(0.0, 1.0);
                let color = if entry.ready >= entry.desired {
                    theme::good()
                } else if entry.ready == 0 {
                    theme::bad()
                } else {
                    theme::warn()
                };
                (color, fraction)
            };
            let mut bar = Shape::new().view_box(100.0, 8.0).rounded_rect(
                [0.0, 0.0, 100.0, 8.0],
                4.0,
                t.control_track,
            );
            if entry.ready > 0 {
                bar = bar.rounded_rect([0.0, 0.0, (fraction * 100.0).max(3.0), 8.0], 4.0, color);
            }
            panel = panel.child(
                col()
                    .w_full()
                    .gap(3.0)
                    .child(
                        row()
                            .w_full()
                            .items_center()
                            .gap(tok::space::S2)
                            .child(text(entry.kind).font(type_::LABEL).color(t.text))
                            .child(
                                text(format!("{} objects", entry.count))
                                    .font(type_::LABEL)
                                    .color(t.text_secondary),
                            )
                            .child(el().grow(1.0))
                            .child(
                                text(format!("{} / {}", entry.ready, entry.desired))
                                    .font(type_::LABEL)
                                    .color(color),
                            ),
                    )
                    .child(canvas(bar).w_full().h(8.0)),
            );
        }
    }
    if !s.cron_jobs.is_empty() {
        let suspended = s.cron_jobs.iter().filter(|job| job.suspend).count();
        let active: usize = s.cron_jobs.iter().map(|job| job.active).sum();
        panel = panel.child(
            text(format!(
                "CronJobs: {} schedules · {} suspended · {} active jobs",
                s.cron_jobs.len(),
                suspended,
                active
            ))
            .font(type_::LABEL)
            .color(t.text_secondary),
        );
    }
    panel
}

fn counter(label: &str, value: &str, color: rune::Color, target: NavTab, t: &tok::Theme) -> El {
    card(t)
        .w(178.0)
        .hover_fill(t.hover)
        .focusable(true)
        .on_press(move |st: &mut AppState| st.active_tab = target)
        .child(text(value.to_string()).font(type_::TITLE).color(color))
        .child(
            text(label.to_string())
                .font(type_::LABEL)
                .color(t.text_secondary),
        )
}

fn attention(s: &AppState, t: &tok::Theme) -> El {
    let nodes = s
        .nodes
        .iter()
        .filter(|n| !matches!(n.status, NodeStatus::Ready));
    let rollouts = s.deployments.iter().filter(|d| d.rollout_stalled());
    let warnings = s
        .events
        .iter()
        .filter(|e| e.event_type == EventType::Warning);
    let mut list = card(t).w_full().child(section_title("Needs attention", t));
    let mut has_items = false;
    for node in nodes.take(3) {
        let status = match node.status {
            NodeStatus::Ready => "Ready",
            NodeStatus::NotReady => "Not ready",
            NodeStatus::Unknown => "Status unknown",
            NodeStatus::SchedulingDisabled => "Scheduling disabled",
        };
        list = list.child(
            attention_item(status, node.name.clone(), t)
                .on_press(|st: &mut AppState| st.active_tab = NavTab::Nodes),
        );
        has_items = true;
    }
    for deployment in rollouts.take(3) {
        let namespace = deployment.namespace.clone();
        let name = deployment.name.clone();
        list = list.child(
            attention_item("Rollout stalled", format!("{namespace}/{name}"), t)
                .key(format!("stalled:{namespace}:{name}"))
                .on_press(move |st: &mut AppState| st.open_deployment_detail(&namespace, &name)),
        );
        has_items = true;
    }
    for event in warnings.take(3) {
        list = list.child(
            attention_item(
                &event.reason,
                format!("{} · {}", event.namespace, event.object),
                t,
            )
            .on_press(|st: &mut AppState| {
                st.active_tab = NavTab::Events;
                st.events_warnings_only = true;
            }),
        );
        has_items = true;
    }
    if !has_items {
        let message = if s.last_refresh.is_none() {
            "Checking cluster health…"
        } else if s.refresh_failed {
            "Health checks are incomplete. Some lists could not be refreshed."
        } else {
            "No node issues, stalled rollouts or warning events."
        };
        list = list.child(empty(message, t));
    }
    list
}

fn attention_item(label: &str, resource: String, t: &tok::Theme) -> El {
    row()
        .w_full()
        .gap(tok::space::S2)
        .items_center()
        .padding(tok::space::S2)
        .radius(tok::radius::SM)
        .hover_fill(t.hover)
        .focusable(true)
        .child(
            text(label)
                .font(type_::LABEL)
                .color(theme::warn())
                .w(130.0)
                .truncate(),
        )
        .child(
            text(resource)
                .font(type_::BODY)
                .color(t.text)
                .grow(1.0)
                .min_w(0.0)
                .truncate(),
        )
        .child(text("›").font(type_::BODY).color(t.text_secondary))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kube_client::pods::PodSummary;

    fn pod(name: &str, namespace: &str, status: PodPhase) -> PodSummary {
        PodSummary {
            name: name.to_string(),
            namespace: namespace.to_string(),
            status,
            ready: "1/1".to_string(),
            restarts: 0,
            node: None,
            age_secs: 60,
            containers: Vec::new(),
            init_containers: Vec::new(),
            ip: None,
            labels: Default::default(),
        }
    }

    #[test]
    fn pod_distribution_groups_failures_and_omits_empty_buckets() {
        let pods = vec![
            pod("a", "prod", PodPhase::Running),
            pod("b", "prod", PodPhase::CrashLoopBackOff),
            pod("c", "prod", PodPhase::ImagePullBackOff),
            pod("d", "dev", PodPhase::Completed),
            pod("e", "dev", PodPhase::Pending),
            pod("f", "dev", PodPhase::Other("Paused".into())),
        ];
        let distribution = pod_distribution(&pods);
        assert_eq!(
            distribution,
            vec![
                (PodBucket::Running, 1),
                (PodBucket::Pending, 1),
                (PodBucket::Succeeded, 1),
                (PodBucket::Failing, 2),
                (PodBucket::Other, 1),
            ]
        );

        let namespaces = namespace_distribution(&pods);
        assert_eq!(
            namespaces,
            vec![
                NamespaceCount {
                    namespace: "dev".into(),
                    total: 3,
                    failing: 0
                },
                NamespaceCount {
                    namespace: "prod".into(),
                    total: 3,
                    failing: 2
                },
            ]
        );
    }

    fn deployment(ready: i32, total: i32) -> DeploymentSummary {
        DeploymentSummary {
            name: "d".into(),
            namespace: "default".into(),
            replicas: total,
            ready_replicas: ready,
            available_replicas: ready,
            updated_replicas: ready,
            strategy: "RollingUpdate".into(),
            image: "app".into(),
            age_secs: 1,
            conditions: Vec::new(),
            labels: Default::default(),
        }
    }

    fn stateful_set(ready: i32, total: i32) -> StatefulSetSummary {
        StatefulSetSummary {
            name: "s".into(),
            namespace: "default".into(),
            replicas: total,
            ready_replicas: ready,
            updated_replicas: total,
            available_replicas: ready,
            image: "db".into(),
            service_name: None,
            age_secs: 1,
        }
    }

    fn daemon_set(ready: i32, total: i32) -> DaemonSetSummary {
        DaemonSetSummary {
            name: "ds".into(),
            namespace: "default".into(),
            desired: total,
            ready,
            available: ready,
            updated: total,
            misscheduled: 0,
            image: "agent".into(),
            age_secs: 1,
        }
    }

    fn job(succeeded: i32, completions: i32) -> JobSummary {
        JobSummary {
            name: "j".into(),
            namespace: "default".into(),
            active: 0,
            succeeded,
            failed: 0,
            completions,
            parallelism: 1,
            image: "job".into(),
            condition: None,
            age_secs: 1,
        }
    }

    #[test]
    fn workload_readiness_aggregates_ready_and_desired_counts() {
        let rows = workload_readiness(
            &[deployment(2, 3), deployment(0, 0)],
            &[stateful_set(1, 2)],
            &[daemon_set(4, 5)],
            &[job(2, 4), job(1, 1)],
        );
        assert_eq!(
            rows,
            vec![
                WorkloadReadiness {
                    kind: "Deployments",
                    count: 2,
                    ready: 2,
                    desired: 3
                },
                WorkloadReadiness {
                    kind: "StatefulSets",
                    count: 1,
                    ready: 1,
                    desired: 2
                },
                WorkloadReadiness {
                    kind: "DaemonSets",
                    count: 1,
                    ready: 4,
                    desired: 5
                },
                WorkloadReadiness {
                    kind: "Jobs",
                    count: 2,
                    ready: 3,
                    desired: 5
                },
            ]
        );
    }
}
