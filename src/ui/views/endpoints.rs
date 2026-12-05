//! Ready / not-ready endpoints behind each Service.
//!
//! The usual "the Service exists but nothing answers" question is answered
//! here: a Service with zero ready endpoints has no pod to send traffic to.

use rune::tok::{self, type_};
use rune::{El, col, el, row, text};

use crate::ui::components::{age, cell, cell_muted, empty, pill, table_header};
use crate::ui::state::AppState;
use crate::ui::theme;
use crate::ui::views::table_body;

pub fn view(s: &AppState, t: &tok::Theme) -> El {
    let rows: Vec<El> = s
        .filtered_endpoints()
        .map(|endpoint| {
            let (label, color) = if endpoint.ready > 0 {
                ("ready", theme::good())
            } else {
                ("no ready pods", theme::bad())
            };
            let ports = if endpoint.ports.is_empty() {
                "<none>".to_string()
            } else {
                endpoint.ports.join(", ")
            };

            row()
                .w_full()
                .gap(tok::space::S3)
                .px(tok::space::S3)
                .py(6.0)
                .items_center()
                .hover_fill(t.hover)
                .key(format!("{}/{}", endpoint.namespace, endpoint.service))
                .child(cell(&endpoint.service, 260.0, t))
                .child(cell_muted(&endpoint.namespace, 150.0, t))
                .child(el().w(120.0).child(pill(label, color)))
                .child(cell_muted(endpoint.ready.to_string(), 90.0, t))
                .child(cell_muted(endpoint.not_ready.to_string(), 100.0, t))
                .child(cell_muted(ports, 220.0, t))
                .child(cell_muted(age(endpoint.age_secs), 70.0, t))
        })
        .collect();

    col()
        .w_full()
        .h_full()
        .min_h(0.0)
        .child(
            row()
                .w_full()
                .items_center()
                .gap(tok::space::S3)
                .padding(tok::space::S2)
                .child(text("Endpoints").font(type_::TITLE).color(t.text))
                .child(
                    text(format!("{} services", s.endpoints.len()))
                        .font(type_::LABEL)
                        .color(t.text_secondary),
                )
                .child(el().grow(1.0)),
        )
        .child(table_header(
            &[
                ("Service", 260.0),
                ("Namespace", 150.0),
                ("State", 120.0),
                ("Ready", 90.0),
                ("Not ready", 100.0),
                ("Ports", 220.0),
                ("Age", 70.0),
            ],
            t,
        ))
        .child(if rows.is_empty() {
            let message = if s.search_query.trim().is_empty() {
                match s.selected_namespace.as_deref() {
                    Some(ns) => format!("No endpoints in namespace {ns}."),
                    None => "No endpoints visible with the current credentials.".to_string(),
                }
            } else {
                format!("No endpoints match \"{}\".", s.search_query.trim())
            };
            empty(&message, t)
        } else {
            table_body(rows)
        })
}
