//! Ingress inventory with a rule-by-rule detail panel.

use rune::tok::{self, type_};
use rune::{El, col, el, row, text};

use crate::kube_client::networking::{IngressBackend, IngressSummary};
use crate::ui::components::{
    age, button, cell, cell_muted, detail_panel, empty, pill, table_header,
};
use crate::ui::state::AppState;
use crate::ui::theme;
use crate::ui::views::table_body;

pub fn view(s: &AppState, t: &tok::Theme) -> El {
    let rows: Vec<El> = s
        .filtered_ingresses()
        .map(|ingress| ingress_row(s, ingress, t))
        .collect();

    let table = col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .child(table_header(
            &[
                ("Name", 190.0),
                ("Namespace", 120.0),
                ("Class", 80.0),
                ("Hosts", 200.0),
                ("Paths", 50.0),
                ("Backends", 230.0),
                ("TLS", 55.0),
                ("Address", 130.0),
                ("Age", 60.0),
            ],
            t,
        ))
        .child(if rows.is_empty() {
            let message = if s.search_query.trim().is_empty() {
                match s.selected_namespace.as_deref() {
                    Some(ns) => format!("No ingresses in namespace {ns}."),
                    None => "No ingresses visible with the current credentials.".to_string(),
                }
            } else {
                format!("No ingresses match \"{}\".", s.search_query.trim())
            };
            empty(&message, t)
        } else {
            table_body(rows)
        });

    let mut root = col()
        .w_full()
        .h_full()
        .min_h(0.0)
        .gap(tok::space::S2)
        .child(
            row()
                .w_full()
                .items_center()
                .gap(tok::space::S3)
                .child(text("Ingresses").font(type_::TITLE).color(t.text))
                .child(
                    text(format!("{} total", s.ingresses.len()))
                        .font(type_::LABEL)
                        .color(t.text_secondary),
                )
                .child(el().grow(1.0)),
        )
        .child(table);

    if let Some(selected) = s.selected_ingress_summary() {
        root = root.child(detail_panel(ingress_detail(selected, s, t)));
    }

    root
}

fn ingress_row(s: &AppState, ingress: &IngressSummary, t: &tok::Theme) -> El {
    let selected = s
        .selected_ingress
        .as_ref()
        .is_some_and(|(ns, name)| ns == &ingress.namespace && name == &ingress.name);
    let namespace = ingress.namespace.clone();
    let name = ingress.name.clone();
    let dangling = ingress
        .backends()
        .any(|backend| s.backend_is_dangling(&ingress.namespace, backend));

    let backends = ingress
        .backends()
        .map(format_backend)
        .collect::<Vec<_>>()
        .join(", ");

    let mut line = row()
        .w_full()
        .gap(tok::space::S3)
        .px(tok::space::S3)
        .py(6.0)
        .items_center()
        .hover_fill(t.hover)
        .fill(if selected {
            t.control_track
        } else {
            rune::Color::TRANSPARENT
        })
        .focusable(true)
        .on_press(move |st: &mut AppState| {
            let key = (namespace.clone(), name.clone());
            st.selected_ingress = if st.selected_ingress.as_ref() == Some(&key) {
                None
            } else {
                Some(key)
            };
        })
        .key(format!("{}/{}", ingress.namespace, ingress.name))
        .child(cell(&ingress.name, 190.0, t))
        .child(cell_muted(&ingress.namespace, 120.0, t))
        .child(cell_muted(
            ingress
                .class
                .clone()
                .unwrap_or_else(|| "<none>".to_string()),
            80.0,
            t,
        ))
        .child(cell_muted(ingress.hosts.join(", "), 200.0, t))
        .child(cell_muted(ingress.path_count().to_string(), 50.0, t));

    line = if dangling {
        line.child(
            row()
                .w(230.0)
                .gap(tok::space::S2)
                .items_center()
                .child(el().w(78.0).child(pill("dangling", theme::bad()))),
        )
    } else {
        line.child(cell_muted(backends, 230.0, t))
    };

    line.child(el().w(55.0).child(pill(
        if ingress.tls_hosts.is_empty() {
            "no"
        } else {
            "yes"
        },
        if ingress.tls_hosts.is_empty() {
            theme::warn()
        } else {
            theme::good()
        },
    )))
    .child(cell_muted(
        ingress
            .address
            .clone()
            .unwrap_or_else(|| "<pending>".to_string()),
        130.0,
        t,
    ))
    .child(cell_muted(age(ingress.age_secs), 60.0, t))
}

/// Expanded panel: rules, default backend, TLS hosts and annotations.
fn ingress_detail(ingress: &IngressSummary, s: &AppState, t: &tok::Theme) -> El {
    let mut rules = col().w_full().gap(2.0);
    for rule in &ingress.rules {
        let dangling = s.backend_is_dangling(&ingress.namespace, &rule.backend);
        rules = rules.child(
            row()
                .w_full()
                .gap(tok::space::S3)
                .items_center()
                .child(cell(&rule.host, 200.0, t))
                .child(cell_muted(&rule.path, 220.0, t))
                .child(cell_muted(&rule.path_type, 110.0, t))
                .child(cell_muted(format_backend(&rule.backend), 200.0, t))
                .child(if dangling {
                    pill("service or port missing", theme::bad())
                } else {
                    pill("ok", theme::good())
                })
                .child(rule.backend.service.clone().map_or_else(el, |service| {
                    button("Open", t).on_press(move |st: &mut AppState| {
                        st.show_service(&service);
                    })
                })),
        );
    }

    if let Some(backend) = &ingress.default_backend {
        rules = rules.child(
            row()
                .w_full()
                .gap(tok::space::S3)
                .items_center()
                .child(cell("(default)", 200.0, t))
                .child(cell_muted("/", 220.0, t))
                .child(cell_muted("*", 110.0, t))
                .child(cell_muted(format_backend(backend), 200.0, t))
                .child(if s.backend_is_dangling(&ingress.namespace, backend) {
                    pill("service or port missing", theme::bad())
                } else {
                    pill("ok", theme::good())
                })
                .child(backend.service.clone().map_or_else(el, |service| {
                    button("Open", t).on_press(move |st: &mut AppState| {
                        st.show_service(&service);
                    })
                })),
        );
    }

    let mut panel = col()
        .w_full()
        .gap(tok::space::S2)
        .padding(tok::space::S3)
        .radius(tok::radius::SM)
        .fill(t.card)
        .border(1.0, t.card_border)
        .child(
            row()
                .w_full()
                .items_center()
                .gap(tok::space::S3)
                .child(
                    text(format!("{}/{}", ingress.namespace, ingress.name))
                        .font(type_::SECTION)
                        .color(t.text),
                )
                .child(el().grow(1.0))
                .child(button("Close", t).on_press(|st: &mut AppState| {
                    st.selected_ingress = None;
                })),
        )
        .child(rules);

    if !ingress.tls_hosts.is_empty() {
        panel = panel.child(
            text(format!("TLS: {}", ingress.tls_hosts.join(", ")))
                .font(type_::LABEL)
                .color(t.text_secondary),
        );
    }

    if !ingress.annotations.is_empty() {
        let text_value = ingress
            .annotations
            .iter()
            .map(|(key, value)| format!("{key}={value}"))
            .collect::<Vec<_>>()
            .join("  ·  ");
        panel = panel.child(
            text(text_value)
                .font(type_::LABEL)
                .color(t.text_secondary)
                .truncate(),
        );
    }

    panel
}

fn format_backend(backend: &IngressBackend) -> String {
    match (&backend.service, backend.port.as_str()) {
        (Some(service), "") => service.clone(),
        (Some(service), port) => format!("{service}:{port}"),
        (None, _) => "<resource>".to_string(),
    }
}
