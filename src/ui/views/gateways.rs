//! Gateway API gateways, shown only when the CRDs are installed.

use rune::tok::{self, type_};
use rune::{El, col, el, row, text};

use crate::ui::components::{age, cell, cell_muted, empty, pill, table_header};
use crate::ui::state::AppState;
use crate::ui::theme;
use crate::ui::views::table_body;

pub fn view(s: &AppState, t: &tok::Theme) -> El {
    let rows: Vec<El> = s
        .filtered_gateways()
        .map(|gateway| {
            let routes = s.route_count_for_gateway(&gateway.namespace, &gateway.name);
            let listeners = if gateway.listeners.is_empty() {
                "<none>".to_string()
            } else {
                gateway.listeners.join(", ")
            };
            let addresses = if gateway.addresses.is_empty() {
                "<pending>".to_string()
            } else {
                gateway.addresses.join(", ")
            };

            row()
                .w_full()
                .gap(tok::space::S3)
                .px(tok::space::S3)
                .py(6.0)
                .items_center()
                .hover_fill(t.hover)
                .key(format!("{}/{}", gateway.namespace, gateway.name))
                .child(cell(&gateway.name, 200.0, t))
                .child(cell_muted(&gateway.namespace, 130.0, t))
                .child(match &gateway.class {
                    Some(class) => el().w(110.0).child(pill(class, theme::info())),
                    None => el().w(110.0).child(pill("default", theme::warn())),
                })
                .child(cell_muted(listeners, 260.0, t))
                .child(cell_muted(addresses, 170.0, t))
                .child(cell_muted(routes.to_string(), 60.0, t))
                .child(cell_muted(age(gateway.age_secs), 60.0, t))
        })
        .collect();

    let total = s.gateways.len();
    let shown = s.filtered_gateways().count();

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
                    text("Gateways")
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
                ("Class", 110.0),
                ("Listeners", 260.0),
                ("Addresses", 170.0),
                ("Routes", 60.0),
                ("Age", 60.0),
            ],
            t,
        ))
        .child(if rows.is_empty() {
            empty(
                "No gateways found. The Gateway API is installed but no Gateway exists.",
                t,
            )
        } else {
            table_body(rows)
        })
}
