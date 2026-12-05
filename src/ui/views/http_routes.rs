//! Gateway API HTTPRoutes, shown only when the CRDs are installed.

use rune::tok::{self, type_};
use rune::{El, col, el, row, text};

use crate::ui::components::{age, cell, cell_muted, empty, table_header};
use crate::ui::state::AppState;
use crate::ui::views::table_body;

pub fn view(s: &AppState, t: &tok::Theme) -> El {
    let rows: Vec<El> = s
        .filtered_http_routes()
        .map(|route| {
            let hostnames = if route.hostnames.is_empty() {
                "<any host>".to_string()
            } else {
                route.hostnames.join(", ")
            };
            let parents = if route.parents.is_empty() {
                "<none>".to_string()
            } else {
                route.parents.join(", ")
            };
            let backends = if route.backends.is_empty() {
                "<none>".to_string()
            } else {
                route.backends.join(", ")
            };

            row()
                .w_full()
                .gap(tok::space::S3)
                .px(tok::space::S3)
                .py(6.0)
                .items_center()
                .hover_fill(t.hover)
                .key(format!("{}/{}", route.namespace, route.name))
                .child(cell(&route.name, 200.0, t))
                .child(cell_muted(&route.namespace, 130.0, t))
                .child(cell_muted(hostnames, 220.0, t))
                .child(cell_muted(parents, 180.0, t))
                .child(cell_muted(backends, 220.0, t))
                .child(cell_muted(route.rule_count.to_string(), 55.0, t))
                .child(cell_muted(age(route.age_secs), 60.0, t))
        })
        .collect();

    let total = s.http_routes.len();
    let shown = s.filtered_http_routes().count();

    col()
        .w_full()
        .h_full()
        .min_h(0.0)
        .gap(tok::space::S2)
        .child(
            row()
                .w_full()
                .items_center()
                .gap(tok::space::S3)
                .child(
                    text("HTTP Routes")
                        .font(type_::TITLE)
                        .color(t.text)
                        .padding(tok::space::S2),
                )
                .child(
                    text(format!("{shown} of {total}"))
                        .font(type_::LABEL)
                        .color(t.text_secondary),
                )
                .child(el().grow(1.0)),
        )
        .child(table_header(
            &[
                ("Name", 200.0),
                ("Namespace", 130.0),
                ("Hostnames", 220.0),
                ("Parents", 180.0),
                ("Backends", 220.0),
                ("Rules", 55.0),
                ("Age", 60.0),
            ],
            t,
        ))
        .child(if rows.is_empty() {
            empty(
                "No HTTP routes found. The Gateway API is installed but no HTTPRoute exists.",
                t,
            )
        } else {
            table_body(rows)
        })
}
