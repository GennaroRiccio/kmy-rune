//! Node inventory with cordon / uncordon actions and a live inspector.

use rune::tok::{self, type_};
use rune::{El, col, el, row, text};

use crate::kube_client::nodes::{NodeDetail, NodeStatus};
use crate::ui::components::{
    age, button, cell, cell_muted, empty, pill, section_title, table_header,
};
use crate::ui::state::{AppState, ConfirmAction, ConfirmDialogState, InspectorTab};
use crate::ui::theme;
use crate::ui::views::table_body;

pub fn view(s: &AppState, t: &tok::Theme) -> El {
    let inventory = inventory(s, t);
    match node_inspector(s, t) {
        Some(panel) => inspector::layout(s, t, inventory, panel),
        None => inventory,
    }
}

use super::inspector;

fn inventory(s: &AppState, t: &tok::Theme) -> El {
    const HEADERS: &[(&str, f32)] = &[
        ("Name", 260.0),
        ("Status", 130.0),
        ("Roles", 140.0),
        ("Version", 110.0),
        ("CPU", 90.0),
        ("Memory", 100.0),
        ("Age", 70.0),
        ("", 160.0),
    ];
    let rows: Vec<El> = s
        .filtered_nodes()
        .map(|node| {
            let (label, color) = status(&node.status);
            let cordoned = node.status == NodeStatus::SchedulingDisabled;
            let name = node.name.clone();
            let open_name = node.name.clone();
            let selected = s
                .node_inspector
                .as_ref()
                .is_some_and(|i| i.name == node.name);
            row()
                .w_full()
                .gap(tok::space::S3)
                .px(tok::space::S3)
                .py(6.0)
                .items_center()
                .fill(if selected { t.control_track } else { t.bg })
                .hover_fill(t.hover)
                .key(node.name.clone())
                .child(
                    cell(&node.name, HEADERS[0].1, t)
                        .key(format!("node:{}", node.name))
                        .focusable(true)
                        .on_press(move |st: &mut AppState| st.open_node_detail(&open_name)),
                )
                .child(el().w(HEADERS[1].1).child(pill(label, color)))
                .child(cell_muted(roles(&node.roles), HEADERS[2].1, t))
                .child(cell_muted(&node.version, HEADERS[3].1, t))
                .child(cell_muted(&node.cpu_capacity, HEADERS[4].1, t))
                .child(cell_muted(
                    super::metrics::capacity(&node.memory_capacity),
                    HEADERS[5].1,
                    t,
                ))
                .child(cell_muted(age(node.age_secs), HEADERS[6].1, t))
                .child(
                    button(if cordoned { "Uncordon" } else { "Cordon" }, t).on_press(
                        move |st: &mut AppState| {
                            st.confirm_dialog = Some(ConfirmDialogState {
                                title: if cordoned {
                                    "Uncordon node"
                                } else {
                                    "Cordon node"
                                }
                                .to_string(),
                                message: name.clone(),
                                confirm_label: if cordoned { "Uncordon" } else { "Cordon" }
                                    .to_string(),
                                cancel_label: "Cancel".to_string(),
                                action: if cordoned {
                                    ConfirmAction::UncordonNode { name: name.clone() }
                                } else {
                                    ConfirmAction::CordonNode { name: name.clone() }
                                },
                            });
                        },
                    ),
                )
        })
        .collect();
    let minimum_width = HEADERS.iter().map(|(_, w)| w).sum::<f32>()
        + (HEADERS.len() - 1) as f32 * tok::space::S3
        + 2.0 * tok::space::S3
        + 4.0;
    col()
        .w_full()
        .h_full()
        .min_h(0.0)
        .child(
            row()
                .w_full()
                .items_center()
                .gap(tok::space::S2)
                .padding(tok::space::S2)
                .child(text("Nodes").font(type_::TITLE).color(t.text))
                .child(
                    text(format!("{} total", s.filtered_nodes().count()))
                        .font(type_::LABEL)
                        .color(t.text_secondary),
                ),
        )
        .child(if rows.is_empty() {
            let message = if s.search_query.trim().is_empty() {
                "No nodes visible with the current credentials.".to_string()
            } else {
                format!("No nodes match \"{}\".", s.search_query.trim())
            };
            empty(&message, t)
        } else {
            col()
                .w_full()
                .grow(1.0)
                .min_w(0.0)
                .min_h(0.0)
                .scroll_x()
                .child(
                    col()
                        .w_full()
                        .h_full()
                        .min_w(minimum_width)
                        .min_h(0.0)
                        .child(table_header(HEADERS, t))
                        .child(table_body(rows)),
                )
        })
}

fn node_inspector(s: &AppState, t: &tok::Theme) -> Option<El> {
    let state = s.node_inspector.as_ref()?;
    let body = match &state.detail {
        None => empty("Loading node details…", t),
        Some(Err(error)) => empty(&format!("Could not load node: {error}"), t),
        Some(Ok(detail)) => match state.tab {
            InspectorTab::Describe => describe(detail, t),
            InspectorTab::Manifest => inspector::manifest(&detail.yaml, t),
            InspectorTab::Events => inspector::events(
                s,
                "",
                &format!("Node/{}", state.name),
                detail.uid.as_deref(),
                "No recent events for this node.",
                t,
            ),
        },
    };
    Some(inspector::detail_panel(
        "node-inspector",
        "Node inspector",
        &state.name,
        "Cluster-scoped resource",
        inspector::tabs(
            state.tab,
            |st, tab| {
                if let Some(i) = &mut st.node_inspector {
                    i.tab = tab;
                }
            },
            t,
        ),
        body,
        AppState::reload_node_detail,
        |st| st.node_inspector = None,
        t,
    ))
}

fn describe(detail: &NodeDetail, t: &tok::Theme) -> El {
    let node = &detail.summary;
    let (label, color) = status(&node.status);
    let mut body = col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(tok::space::S2)
        .scroll(rune::ScrollSpec::default())
        .child(
            row()
                .w_full()
                .flex_wrap()
                .items_center()
                .gap(tok::space::S2)
                .child(pill(label, color))
                .child(
                    text(format!("{} · {} · {}", node.version, node.os, node.arch))
                        .font(type_::LABEL)
                        .color(t.text_secondary),
                ),
        )
        .child(section_title("Capacity", t));
    for (key, value) in [
        ("CPU", node.cpu_capacity.clone()),
        ("Memory", super::metrics::capacity(&node.memory_capacity)),
        ("Pods", node.pod_capacity.clone()),
        (
            "Internal IP",
            node.internal_ip.clone().unwrap_or_else(|| "—".into()),
        ),
        (
            "External IP",
            node.external_ip.clone().unwrap_or_else(|| "—".into()),
        ),
        ("Roles", roles(&node.roles)),
        ("UID", detail.uid.clone().unwrap_or_else(|| "—".into())),
    ] {
        body = body.child(kv(key, value, t));
    }
    if !detail.allocatable.is_empty() {
        body = body.child(section_title("Allocatable", t));
        for (key, value) in &detail.allocatable {
            let shown = if key == "memory" {
                super::metrics::capacity(value)
            } else {
                value.clone()
            };
            body = body.child(kv(key, shown, t));
        }
    }
    if !detail.taints.is_empty() {
        body = body.child(section_title("Taints", t));
        for taint in &detail.taints {
            body = body.child(
                text(taint.clone())
                    .font(type_::BODY)
                    .color(theme::warn())
                    .w_full()
                    .wrap(),
            );
        }
    }
    body = body.child(section_title("Conditions", t));
    if node.conditions.is_empty() {
        body = body.child(empty("No conditions reported.", t));
    }
    for condition in &node.conditions {
        let color = match condition.status.as_str() {
            "True" => theme::good(),
            "False" => theme::bad(),
            _ => theme::warn(),
        };
        let mut item = col()
            .w_full()
            .gap(3.0)
            .padding(tok::space::S2)
            .radius(tok::radius::SM)
            .fill(t.control_track)
            .child(
                text(format!(
                    "{}: {}",
                    condition.condition_type, condition.status
                ))
                .font(type_::LABEL)
                .color(color)
                .w_full(),
            );
        for value in [condition.reason.as_deref(), condition.message.as_deref()]
            .into_iter()
            .flatten()
        {
            item = item.child(
                text(value)
                    .font(type_::BODY)
                    .color(t.text_secondary)
                    .w_full()
                    .wrap(),
            );
        }
        body = body.child(item);
    }
    if !detail.labels.is_empty() {
        body = body.child(section_title("Labels", t));
        for (key, value) in &detail.labels {
            body = body.child(kv(key, value.clone(), t));
        }
    }
    if !detail.annotations.is_empty() {
        body = body.child(section_title("Annotations", t));
        for (key, value) in &detail.annotations {
            body = body.child(kv(key, value.clone(), t));
        }
    }
    body
}

fn kv(key: &str, value: String, t: &tok::Theme) -> El {
    col()
        .w_full()
        .gap(2.0)
        .child(
            text(key.to_string())
                .font(type_::LABEL)
                .color(t.text_secondary),
        )
        .child(
            text(value)
                .font(type_::BODY)
                .color(t.text)
                .w_full()
                .wrap_anywhere(),
        )
}

fn status(status: &NodeStatus) -> (&'static str, rune::Color) {
    match status {
        NodeStatus::Ready => ("Ready", theme::good()),
        NodeStatus::NotReady => ("NotReady", theme::bad()),
        NodeStatus::Unknown => ("Unknown", theme::warn()),
        NodeStatus::SchedulingDisabled => ("Cordoned", theme::warn()),
    }
}

fn roles(roles: &[String]) -> String {
    if roles.is_empty() {
        "<none>".to_string()
    } else {
        roles.join(",")
    }
}
