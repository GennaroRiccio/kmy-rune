//! Cluster overview: headline counters and the most recent alerts.

use rune::tok::{self, type_};
use rune::{El, col, el, row, text};

use crate::kube_client::pods::PodPhase;
use crate::ui::components::{age, card, empty, section_title};
use crate::ui::state::AppState;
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
        .child(section_title("Cluster", t))
        .child(
            row()
                .w_full()
                .gap(tok::space::S3)
                .child(counter(
                    "Nodes ready",
                    &format!("{} / {}", s.healthy_node_count(), s.nodes.len()),
                    theme::health(s.healthy_node_count() == s.nodes.len() && !s.nodes.is_empty()),
                    t,
                ))
                .child(counter(
                    "Pods running",
                    &format!("{running} / {}", s.pods.len()),
                    theme::good(),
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
                    t,
                ))
                .child(counter(
                    "Deployments ready",
                    &format!("{ready_deployments} / {}", s.deployments.len()),
                    theme::good(),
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
                    t,
                )),
        )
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

fn counter(label: &str, value: &str, color: rune::Color, t: &tok::Theme) -> El {
    card(t)
        .w(190.0)
        .child(text(value.to_string()).font(type_::TITLE).color(color))
        .child(
            text(label.to_string())
                .font(type_::LABEL)
                .color(t.text_secondary),
        )
}
