//! Service inventory.

use rune::tok::{self, type_};
use rune::{El, col, el, row, text};

use crate::ui::components::{age, cell, cell_muted, empty, pill, table_header};
use crate::ui::state::AppState;
use crate::ui::theme;
use crate::ui::views::table_body;

pub fn view(s: &AppState, t: &tok::Theme) -> El {
    let rows: Vec<El> = s
        .filtered_services()
        .map(|service| {
            let ports = service
                .ports
                .iter()
                .map(|port| match port.node_port {
                    Some(node_port) => format!("{}:{}", port.port, node_port),
                    None => port.port.to_string(),
                })
                .collect::<Vec<_>>()
                .join(", ");

            let external = service.service_type != "ClusterIP";
            let address = service
                .external_ip
                .clone()
                .or_else(|| service.cluster_ip.clone())
                .unwrap_or_else(|| "<none>".to_string());

            row()
                .w_full()
                .gap(tok::space::S3)
                .px(tok::space::S3)
                .py(6.0)
                .items_center()
                .hover_fill(t.hover)
                .child(cell(&service.name, 260.0, t))
                .child(cell_muted(&service.namespace, 150.0, t))
                .child(el().w(130.0).child(pill(
                    &service.service_type,
                    if external {
                        theme::info()
                    } else {
                        theme::good()
                    },
                )))
                .child(cell_muted(address, 180.0, t))
                .child(cell_muted(ports, 220.0, t))
                .child(cell_muted(age(service.age_secs), 70.0, t))
        })
        .collect();

    col()
        .w_full()
        .h_full()
        .min_h(0.0)
        .child(
            text("Services")
                .font(type_::TITLE)
                .color(t.text)
                .padding(tok::space::S2),
        )
        .child(table_header(
            &[
                ("Name", 260.0),
                ("Namespace", 150.0),
                ("Type", 130.0),
                ("Address", 180.0),
                ("Ports", 220.0),
                ("Age", 70.0),
            ],
            t,
        ))
        .child(if rows.is_empty() {
            match s.selected_namespace.as_deref() {
                Some(ns) => empty(&format!("No services in namespace {ns}."), t),
                None => empty("No services visible with the current credentials.", t),
            }
        } else {
            table_body(rows)
        })
}
