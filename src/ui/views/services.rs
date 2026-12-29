//! Service inventory, cross-linked to Ingresses, Endpoints and a live inspector.

use rune::tok::{self, type_};
use rune::{El, col, el, row, text};

use crate::kube_client::services::ServiceDetail;
use crate::ui::components::{
    age, button, cell, cell_muted, empty, pill, section_title, table_header,
};
use crate::ui::state::{AppState, InspectorTab};
use crate::ui::theme;
use crate::ui::views::table_body;

use super::inspector;

pub fn view(s: &AppState, t: &tok::Theme) -> El {
    let inventory = inventory(s, t);
    match service_inspector(s, t) {
        Some(panel) => inspector::layout(s, t, inventory, panel),
        None => inventory,
    }
}

fn inventory(s: &AppState, t: &tok::Theme) -> El {
    const HEADERS: &[(&str, f32)] = &[
        ("Name", 220.0),
        ("Namespace", 130.0),
        ("Type", 110.0),
        ("Address", 150.0),
        ("Ports", 180.0),
        ("Ingress", 80.0),
        ("Endpoints", 110.0),
        ("Age", 60.0),
    ];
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
            let namespace = service.namespace.clone();
            let name = service.name.clone();
            let selected = s
                .service_inspector
                .as_ref()
                .is_some_and(|i| i.namespace == namespace && i.name == name);
            row()
                .w_full()
                .gap(tok::space::S3)
                .px(tok::space::S3)
                .py(6.0)
                .items_center()
                .fill(if selected { t.control_track } else { t.bg })
                .hover_fill(t.hover)
                .key(format!("{}/{}", service.namespace, service.name))
                .child(
                    cell(&service.name, HEADERS[0].1, t)
                        .key(format!("service:{}:{}", service.namespace, service.name))
                        .focusable(true)
                        .on_press(move |st: &mut AppState| {
                            st.open_service_detail(&namespace, &name)
                        }),
                )
                .child(cell_muted(&service.namespace, HEADERS[1].1, t))
                .child(el().w(HEADERS[2].1).child(pill(
                    &service.service_type,
                    if external {
                        theme::info()
                    } else {
                        theme::good()
                    },
                )))
                .child(cell_muted(address, HEADERS[3].1, t))
                .child(cell_muted(ports, HEADERS[4].1, t))
                .child(el().w(HEADERS[5].1).child(if ingress_count > 0 {
                    let name = service.name.clone();
                    button(&format!("{ingress_count}"), t)
                        .on_press(move |st: &mut AppState| st.show_ingresses_for_service(&name))
                } else {
                    pill("none", theme::warn())
                }))
                .child(
                    el().w(HEADERS[6].1)
                        .child(pill(&endpoint_label, endpoint_color)),
                )
                .child(cell_muted(age(service.age_secs), HEADERS[7].1, t))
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

fn service_inspector(s: &AppState, t: &tok::Theme) -> Option<El> {
    let state = s.service_inspector.as_ref()?;
    let body = match &state.detail {
        None => empty("Loading service details…", t),
        Some(Err(error)) => empty(&format!("Could not load service: {error}"), t),
        Some(Ok(detail)) => match state.tab {
            InspectorTab::Describe => describe(detail, t),
            InspectorTab::Manifest => super::manifest::panel(
                crate::kube_client::manifest::EditableKind::Service,
                &state.namespace,
                &state.name,
                &detail.yaml,
                t,
            ),
            InspectorTab::Events => inspector::events(
                s,
                &state.namespace,
                &format!("Service/{}", state.name),
                detail.uid.as_deref(),
                "No recent events for this service.",
                t,
            ),
        },
    };
    Some(inspector::detail_panel(
        "service-inspector",
        "Service inspector",
        &state.name,
        &state.namespace,
        inspector::tabs(
            state.tab,
            |st, tab| {
                if let Some(i) = &mut st.service_inspector {
                    i.tab = tab;
                }
            },
            t,
        ),
        body,
        AppState::reload_service_detail,
        |st| st.service_inspector = None,
        t,
    ))
}

fn describe(detail: &ServiceDetail, t: &tok::Theme) -> El {
    let svc = &detail.summary;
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
                    &svc.service_type,
                    if svc.service_type == "ClusterIP" {
                        theme::good()
                    } else {
                        theme::info()
                    },
                ))
                .child(
                    text(format!("UID: {}", detail.uid.as_deref().unwrap_or("—")))
                        .font(type_::LABEL)
                        .color(t.text_secondary),
                ),
        )
        .child(section_title("Networking", t));
    for (key, value) in [
        (
            "Cluster IP",
            svc.cluster_ip.clone().unwrap_or_else(|| "—".into()),
        ),
        (
            "External IP",
            svc.external_ip.clone().unwrap_or_else(|| "—".into()),
        ),
        ("Age", age(svc.age_secs).to_string()),
    ] {
        body = body.child(kv(key, value, t));
    }
    body = body.child(section_title("Ports", t));
    if svc.ports.is_empty() {
        body = body.child(empty("This service publishes no ports.", t));
    }
    for port in &svc.ports {
        let mut label = format!(
            "{} / {} → {}",
            port.port,
            port.protocol,
            port.target_port.as_deref().unwrap_or("same")
        );
        if let Some(name) = &port.name {
            label = format!("{name}: {label}");
        }
        if let Some(node_port) = port.node_port {
            label.push_str(&format!(" · nodePort {node_port}"));
        }
        body = body.child(text(label).font(type_::BODY).color(t.text).w_full().wrap());
    }
    body = body.child(section_title("Selector", t));
    if svc.selector.is_empty() {
        body = body.child(
            text("No selector (endpoints are managed manually or by DNS).")
                .font(type_::BODY)
                .color(t.text_secondary)
                .w_full()
                .wrap(),
        );
    }
    for (key, value) in &svc.selector {
        body = body.child(kv(key, value.clone(), t));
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
