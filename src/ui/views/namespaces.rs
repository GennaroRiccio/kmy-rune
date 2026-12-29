//! Namespace browser: select a namespace to inspect its pods, or open a live
//! namespace inspector (describe, conditions, events and manifest).

use rune::tok::{self, type_};
use rune::{El, TextStyle, col, el, row, text, text_input};

use crate::kube_client::namespaces::NamespaceDetail;
use crate::ui::components::{
    age, button, cell, cell_muted, empty, pill, section_title, table_header,
};
use crate::ui::state::{AppState, ConfirmAction, ConfirmDialogState, InspectorTab, NavTab};
use crate::ui::theme;
use crate::ui::views::pods::pod_table;
use crate::ui::views::table_body;

use super::inspector;

pub fn view(s: &AppState, t: &tok::Theme) -> El {
    if let Some(panel) = namespace_inspector(s, t) {
        let mut inventory = col()
            .w_full()
            .h_full()
            .min_h(0.0)
            .gap(tok::space::S3)
            .child(header(s, t));
        if let Some(form) = create_form(s, t) {
            inventory = inventory.child(form);
        }
        let inventory = inventory.child(namespace_list(s, true, t));
        return inspector::layout(s, t, inventory, panel);
    }

    let right_pane = match s.selected_namespace.as_deref() {
        Some(selected) => {
            let pods: Vec<_> = s.pods_in_namespace(selected).collect();
            let count = pods.len();
            col()
                .grow(1.0)
                .min_w(0.0)
                .h_full()
                .min_h(0.0)
                .gap(tok::space::S2)
                .child(
                    row()
                        .w_full()
                        .items_center()
                        .gap(tok::space::S3)
                        .child(
                            text(format!("Pods in {selected}"))
                                .font(type_::SECTION)
                                .color(t.text),
                        )
                        .child(
                            text(format!("{count} pods"))
                                .font(type_::LABEL)
                                .color(t.text_secondary),
                        )
                        .child(el().grow(1.0))
                        .child(
                            button("Open Pods tab", t)
                                .on_press(|st: &mut AppState| st.active_tab = NavTab::Pods),
                        )
                        .child(
                            button("Clear", t)
                                .on_press(|st: &mut AppState| st.selected_namespace = None),
                        ),
                )
                .child(pod_table(
                    pods,
                    false,
                    false,
                    &format!("No pods in namespace \"{selected}\"."),
                    t,
                ))
        }
        None => col()
            .grow(1.0)
            .min_w(0.0)
            .h_full()
            .min_h(0.0)
            .child(empty("Select a namespace to view its pods.", t)),
    };

    let mut root = col()
        .w_full()
        .h_full()
        .min_h(0.0)
        .gap(tok::space::S3)
        .child(header(s, t));
    if let Some(form) = create_form(s, t) {
        root = root.child(form);
    }
    let left = namespace_list(s, false, t);
    root.child(
        row()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .gap(tok::space::S3)
            .child(left)
            .child(el().w(1.0).h_full().fill(t.separator))
            .child(right_pane),
    )
}

fn header(s: &AppState, t: &tok::Theme) -> El {
    row()
        .w_full()
        .items_center()
        .gap(tok::space::S3)
        .child(text("Namespaces").font(type_::TITLE).color(t.text))
        .child(
            text(format!("{} total", s.namespaces.len()))
                .font(type_::LABEL)
                .color(t.text_secondary),
        )
        .child(el().grow(1.0))
        .child(button("New namespace", t).on_press(|st: &mut AppState| st.open_namespace_form()))
}

fn create_form(s: &AppState, t: &tok::Theme) -> Option<El> {
    if !s.ns_create_open {
        return None;
    }
    Some(
        row()
            .w_full()
            .items_center()
            .gap(tok::space::S3)
            .padding(tok::space::S3)
            .radius(tok::radius::SM)
            .fill(t.card)
            .border(1.0, t.card_border)
            .child(
                text("New namespace")
                    .font(type_::LABEL)
                    .color(t.text_secondary),
            )
            .child(
                text_input(&s.ns_name_edit, TextStyle::new(13.0, 400.0))
                    .single_line()
                    .label("Namespace name")
                    .placeholder("e.g. staging", t.text_secondary)
                    .w(240.0)
                    .px(tok::space::S2)
                    .py(5.0)
                    .radius(tok::radius::SM)
                    .fill(t.control_track)
                    .on_edit(|st: &mut AppState| &mut st.ns_name_edit),
            )
            .child(button("Create", t).on_press(|st: &mut AppState| st.create_namespace()))
            .child(button("Cancel", t).on_press(|st: &mut AppState| st.close_namespace_form())),
    )
}

fn namespace_list(s: &AppState, grow: bool, t: &tok::Theme) -> El {
    let ns_rows: Vec<El> = s
        .filtered_namespaces()
        .map(|ns| {
            let selected = s.selected_namespace.as_deref() == Some(ns.name.as_str());
            let pod_count = s.pods_in_namespace(&ns.name).count();
            let status_color = if ns.status == "Active" {
                theme::good()
            } else {
                theme::warn()
            };
            let ns_name = ns.name.clone();
            let open_name = ns.name.clone();
            let delete_name = ns.name.clone();
            let delete_message = format!(
                "Delete namespace \"{}\" and every resource inside it?",
                ns.name
            );

            let mut item = row()
                .key(ns.name.clone())
                .w_full()
                .gap(tok::space::S3)
                .px(tok::space::S3)
                .py(6.0)
                .items_center()
                .radius(tok::radius::SM)
                .hover_fill(t.hover)
                .focusable(true)
                .on_press(move |st: &mut AppState| st.selected_namespace = Some(ns_name.clone()))
                .child(
                    cell(&ns.name, 120.0, t)
                        .key(format!("namespace:{}", ns.name))
                        .focusable(true)
                        .on_press(move |st: &mut AppState| st.open_namespace_detail(&open_name)),
                )
                .child(el().w(75.0).child(pill(&ns.status, status_color)))
                .child(cell_muted(pod_count.to_string(), 40.0, t))
                .child(cell_muted(age(ns.age_secs), 40.0, t))
                .child(el().w(60.0).child(button("Delete", t).on_press(
                    move |st: &mut AppState| {
                        st.confirm_dialog = Some(ConfirmDialogState {
                            title: "Delete namespace".to_string(),
                            message: delete_message.clone(),
                            confirm_label: "Delete".to_string(),
                            cancel_label: "Cancel".to_string(),
                            action: ConfirmAction::DeleteNamespace {
                                name: delete_name.clone(),
                            },
                        });
                    },
                )));
            if selected {
                item = item.fill(t.control_track);
            }
            item
        })
        .collect();

    let mut pane = col();
    if grow {
        pane = pane.grow(1.0).min_w(0.0);
    } else {
        pane = pane.w(480.0);
    }
    pane.h_full()
        .min_h(0.0)
        .child(table_header(
            &[
                ("Name", 120.0),
                ("Status", 75.0),
                ("Pods", 40.0),
                ("Age", 40.0),
                ("", 60.0),
            ],
            t,
        ))
        .child(if ns_rows.is_empty() {
            let message = if s.search_query.trim().is_empty() {
                "No namespaces visible with the current credentials."
            } else {
                "No namespaces match the search."
            };
            empty(message, t)
        } else {
            table_body(ns_rows)
        })
}

fn namespace_inspector(s: &AppState, t: &tok::Theme) -> Option<El> {
    let state = s.namespace_inspector.as_ref()?;
    let body = match &state.detail {
        None => empty("Loading namespace details…", t),
        Some(Err(error)) => empty(&format!("Could not load namespace: {error}"), t),
        Some(Ok(detail)) => match state.tab {
            InspectorTab::Describe => describe(s, detail, t),
            InspectorTab::Manifest => inspector::manifest(&detail.yaml, t),
            InspectorTab::Events => inspector::events(
                s,
                "",
                &format!("Namespace/{}", state.name),
                detail.uid.as_deref(),
                "No recent events for this namespace.",
                t,
            ),
        },
    };
    Some(inspector::detail_panel(
        "namespace-inspector",
        "Namespace inspector",
        &state.name,
        "Cluster-scoped resource",
        inspector::tabs(
            state.tab,
            |st, tab| {
                if let Some(i) = &mut st.namespace_inspector {
                    i.tab = tab;
                }
            },
            t,
        ),
        body,
        AppState::reload_namespace_detail,
        |st| st.namespace_inspector = None,
        t,
    ))
}

fn describe(s: &AppState, detail: &NamespaceDetail, t: &tok::Theme) -> El {
    let ns = &detail.summary;
    let pod_count = s.pods_in_namespace(&ns.name).count();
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
                .child(pill(
                    &ns.status,
                    if ns.status == "Active" {
                        theme::good()
                    } else {
                        theme::warn()
                    },
                ))
                .child(
                    text(format!("{pod_count} pods · age {}", age(ns.age_secs)))
                        .font(type_::LABEL)
                        .color(t.text_secondary),
                ),
        )
        .child(section_title("Metadata", t));
    for (key, value) in [
        ("Name", ns.name.clone()),
        ("UID", detail.uid.clone().unwrap_or_else(|| "—".into())),
    ] {
        body = body.child(kv(key, value, t));
    }
    if !detail.conditions.is_empty() {
        body = body.child(section_title("Conditions", t));
        for (condition, status) in &detail.conditions {
            let color = if status == "True" {
                theme::good()
            } else {
                theme::warn()
            };
            body = body.child(
                text(format!("{condition}: {status}"))
                    .font(type_::BODY)
                    .color(color)
                    .w_full(),
            );
        }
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
