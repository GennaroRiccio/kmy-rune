//! Namespace browser: select a namespace to inspect its pods.

use rune::tok::{self, type_};
use rune::{El, col, el, row, text};

use crate::ui::components::{age, button, cell, cell_muted, empty, pill, table_header};
use crate::ui::state::{AppState, NavTab};
use crate::ui::theme;
use crate::ui::views::pods::pod_table;
use crate::ui::views::table_body;

pub fn view(s: &AppState, t: &tok::Theme) -> El {
    let ns_rows: Vec<El> = s
        .namespaces
        .iter()
        .map(|ns| {
            let selected = s.selected_namespace.as_deref() == Some(ns.name.as_str());
            let pod_count = s.pods_in_namespace(&ns.name).count();
            let status_color = if ns.status == "Active" {
                theme::good()
            } else {
                theme::warn()
            };
            let ns_name = ns.name.clone();

            let mut item = row()
                .w_full()
                .gap(tok::space::S3)
                .px(tok::space::S3)
                .py(6.0)
                .items_center()
                .radius(tok::radius::SM)
                .hover_fill(t.hover)
                .focusable(true)
                .on_press(move |st: &mut AppState| {
                    st.selected_namespace = Some(ns_name.clone());
                })
                .child(cell(&ns.name, 140.0, t))
                .child(el().w(75.0).child(pill(&ns.status, status_color)))
                .child(cell_muted(pod_count.to_string(), 40.0, t))
                .child(cell_muted(age(ns.age_secs), 40.0, t));

            if selected {
                item = item.fill(t.control_track);
            }
            item
        })
        .collect();

    let left_pane = col()
        .w(360.0)
        .h_full()
        .min_h(0.0)
        .child(table_header(
            &[
                ("Name", 140.0),
                ("Status", 75.0),
                ("Pods", 40.0),
                ("Age", 40.0),
            ],
            t,
        ))
        .child(if ns_rows.is_empty() {
            empty("No namespaces visible with the current credentials.", t)
        } else {
            table_body(ns_rows)
        });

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
                        .child(button("Open Pods tab", t).on_press(|st: &mut AppState| {
                            st.active_tab = NavTab::Pods;
                        }))
                        .child(button("Clear", t).on_press(|st: &mut AppState| {
                            st.selected_namespace = None;
                        })),
                )
                .child(pod_table(
                    pods,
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

    col()
        .w_full()
        .h_full()
        .min_h(0.0)
        .gap(tok::space::S3)
        .child(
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
                .child(el().grow(1.0)),
        )
        .child(
            row()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .gap(tok::space::S3)
                .child(left_pane)
                .child(el().w(1.0).h_full().fill(t.separator))
                .child(right_pane),
        )
}
