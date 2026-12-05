//! Node inventory with cordon / uncordon actions.

use rune::tok::{self, type_};
use rune::{El, col, el, row, text};

use crate::kube_client::nodes::NodeStatus;
use crate::ui::components::{age, button, cell, cell_muted, empty, pill, table_header};
use crate::ui::state::{AppState, ConfirmAction, ConfirmDialogState};
use crate::ui::theme;
use crate::ui::views::table_body;

pub fn view(s: &AppState, t: &tok::Theme) -> El {
    let rows: Vec<El> = s
        .filtered_nodes()
        .map(|node| {
            let (label, color) = status(&node.status);
            let cordoned = node.status == NodeStatus::SchedulingDisabled;
            let name = node.name.clone();

            row()
                .w_full()
                .gap(tok::space::S3)
                .px(tok::space::S3)
                .py(6.0)
                .items_center()
                .hover_fill(t.hover)
                .key(node.name.clone())
                .child(cell(&node.name, 260.0, t))
                .child(el().w(130.0).child(pill(label, color)))
                .child(cell_muted(roles(&node.roles), 140.0, t))
                .child(cell_muted(&node.version, 110.0, t))
                .child(cell_muted(&node.cpu_capacity, 90.0, t))
                .child(cell_muted(&node.memory_capacity, 100.0, t))
                .child(cell_muted(age(node.age_secs), 70.0, t))
                .child(
                    button(if cordoned { "Uncordon" } else { "Cordon" }, t).on_press(
                        move |st: &mut AppState| {
                            st.confirm_dialog = Some(ConfirmDialogState {
                                title: if cordoned {
                                    "Uncordon node".to_string()
                                } else {
                                    "Cordon node".to_string()
                                },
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

    col()
        .w_full()
        .h_full()
        .min_h(0.0)
        .child(
            text("Nodes")
                .font(type_::TITLE)
                .color(t.text)
                .padding(tok::space::S2),
        )
        .child(table_header(
            &[
                ("Name", 260.0),
                ("Status", 130.0),
                ("Roles", 140.0),
                ("Version", 110.0),
                ("CPU", 90.0),
                ("Memory", 100.0),
                ("Age", 70.0),
                ("", 160.0),
            ],
            t,
        ))
        .child(if rows.is_empty() {
            let message = if s.search_query.trim().is_empty() {
                "No nodes visible with the current credentials.".to_string()
            } else {
                format!("No nodes match \"{}\".", s.search_query.trim())
            };
            empty(&message, t)
        } else {
            table_body(rows)
        })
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
