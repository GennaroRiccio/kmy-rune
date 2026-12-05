//! Service inventory, cross-linked to the Ingresses that route to it and the
//! endpoints that actually answer.

use rune::tok::{self, type_};
use rune::{El, col, el, row, text};

use crate::ui::components::{age, button, cell, cell_muted, empty, pill, table_header};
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
            let ingress_count = s.ingress_count_for_service(&service.namespace, &service.name);

            // ExternalName Services resolve to a DNS name and have no endpoints
            // by design, so they are not flagged.
            let endpoint = s.endpoints_for_service(&service.namespace, &service.name);
            let (endpoint_label, endpoint_color) = if service.service_type == "ExternalName" {
                ("dns".to_string(), theme::info())
            } else {
                match endpoint {
                    Some(endpoint) if endpoint.ready > 0 => {
                        (format!("{} ready", endpoint.ready), theme::good())
                    }
                    Some(endpoint) if endpoint.total() > 0 => {
                        ("none ready".to_string(), theme::bad())
                    }
                    Some(_) => ("no endpoints".to_string(), theme::bad()),
                    None => ("<unknown>".to_string(), theme::warn()),
                }
            };

            row()
                .w_full()
                .gap(tok::space::S3)
                .px(tok::space::S3)
                .py(6.0)
                .items_center()
                .hover_fill(t.hover)
                .key(format!("{}/{}", service.namespace, service.name))
                .child(cell(&service.name, 220.0, t))
                .child(cell_muted(&service.namespace, 130.0, t))
                .child(el().w(110.0).child(pill(
                    &service.service_type,
                    if external {
                        theme::info()
                    } else {
                        theme::good()
                    },
                )))
                .child(cell_muted(address, 150.0, t))
                .child(cell_muted(ports, 180.0, t))
                .child(el().w(80.0).child(if ingress_count > 0 {
                    let name = service.name.clone();
                    button(&format!("{ingress_count}"), t).on_press(move |st: &mut AppState| {
                        st.show_ingresses_for_service(&name);
                    })
                } else {
                    pill("none", theme::warn())
                }))
                .child(el().w(110.0).child(pill(&endpoint_label, endpoint_color)))
                .child(cell_muted(age(service.age_secs), 60.0, t))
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
                .child(text("Services").font(type_::TITLE).color(t.text))
                .child(
                    text(format!("{} total", s.services.len()))
                        .font(type_::LABEL)
                        .color(t.text_secondary),
                )
                .child(el().grow(1.0)),
        )
        .child(table_header(
            &[
                ("Name", 220.0),
                ("Namespace", 130.0),
                ("Type", 110.0),
                ("Address", 150.0),
                ("Ports", 180.0),
                ("Ingress", 80.0),
                ("Endpoints", 110.0),
                ("Age", 60.0),
            ],
            t,
        ))
        .child(if rows.is_empty() {
            let message = if !s.search_query.trim().is_empty() {
                format!("No services match \"{}\".", s.search_query.trim())
            } else {
                match s.selected_namespace.as_deref() {
                    Some(ns) => format!("No services in namespace {ns}."),
                    None => "No services visible with the current credentials.".to_string(),
                }
            };
            empty(&message, t)
        } else {
            table_body(rows)
        })
}
