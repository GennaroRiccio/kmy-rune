//! Cilium overview: configuration, component pods, diagnostics, nodes/IPAM,
//! endpoints/identities, policies, optional Cilium CRDs, optional Hubble
//! status and recent events. Supported CRDs can be edited through the shared
//! dry-run manifest editor; internal Cilium resources remain read-only.

use rune::tok::{self, type_};
use rune::{El, col, el, row, text};

use crate::kube_client::cilium::{
    CiliumCidrGroupSummary, CiliumEndpointSummary, CiliumL2AnnouncementSummary, CiliumNodeSummary,
    CiliumPolicySummary, CiliumPoolSummary,
};
use crate::kube_client::events::EventType;
use crate::kube_client::manifest::EditableKind;
use crate::ui::components::{
    age, button, card, cell, cell_muted, pill, section_title, table_header,
};
use crate::ui::state::{AppState, CiliumDiagnosticSeverity};
use crate::ui::theme;
use crate::ui::views::manifest::{create_button, delete_button, edit_button};

pub fn view(s: &AppState, t: &tok::Theme) -> El {
    let Some(snapshot) = &s.cilium else {
        return col();
    };

    let mut page = col()
        .w_full()
        .h_full()
        .min_h(0.0)
        .scroll(rune::ScrollSpec::default())
        .gap(tok::space::S3)
        .padding(tok::space::S3)
        .child(
            row()
                .w_full()
                .items_center()
                .gap(tok::space::S3)
                .child(
                    text("Cilium")
                        .font(type_::TITLE)
                        .color(t.text)
                        .padding(tok::space::S2),
                )
                .child(if s.cilium_editing_available() {
                    pill("safe edits · dry-run", theme::good())
                } else {
                    pill("read-only overview", theme::info())
                })
                .child(el().grow(1.0))
                .child(
                    text(format!(
                        "{} nodes · {} endpoints · {} identities · {} policies",
                        snapshot.nodes.len(),
                        snapshot.endpoints.len(),
                        snapshot.identity_count,
                        snapshot.policies.len()
                    ))
                    .font(type_::LABEL)
                    .color(t.text_secondary),
                ),
        );
    if !snapshot.access_warnings.is_empty() {
        page = page.child(access_warnings_notice(&snapshot.access_warnings, t));
    }
    page = page
        .child(config_card(s, t))
        .child(diagnostics_section(s, t))
        .child(nodes_section(s, t))
        .child(endpoints_section(s, t))
        .child(policies_section(s, t))
        .child(cidr_groups_section(s, t))
        .child(lb_pools_section(s, t))
        .child(pod_pools_section(s, t))
        .child(l2_announcements_section(s, t))
        .child(hubble_section(s, t))
        .child(cilium_events_section(s, t));
    page
}

fn access_warnings_notice(warnings: &[String], t: &tok::Theme) -> El {
    let mut block = card(t)
        .w_full()
        .key("cilium-access-warnings")
        .gap(tok::space::S1)
        .child(
            text("Partial Cilium view")
                .font(type_::SECTION)
                .color(theme::warn()),
        )
        .child(
            text("Some Cilium resources could not be read with the current permissions; the view below is incomplete.")
                .font(type_::LABEL)
                .color(t.text_secondary)
                .w_full()
                .wrap(),
        );
    for warning in warnings {
        block = block.child(
            text(warning.clone())
                .font(type_::LABEL)
                .color(t.text)
                .w_full()
                .wrap_anywhere(),
        );
    }
    block
}

fn config_card(s: &AppState, t: &tok::Theme) -> El {
    let snapshot = s.cilium.as_ref().expect("cilium snapshot");
    let mut block = card(t).w_full().child(
        row()
            .w_full()
            .items_center()
            .gap(tok::space::S3)
            .child(section_title("Configuration & components", t))
            .child(el().grow(1.0)),
    );

    if let Some(config) = &snapshot.config {
        block = block.child(
            row()
                .w_full()
                .flex_wrap()
                .gap(tok::space::S6)
                .child(fact("Cluster", value(&config.cluster_name), t))
                .child(fact("Cluster ID", value(&config.cluster_id), t))
                .child(fact("CNI chaining", value(&config.cni_chaining_mode), t))
                .child(fact("Routing", value(&config.routing_mode), t))
                .child(fact("IPAM", value(&config.ipam), t))
                .child(fact(
                    "kube-proxy replacement",
                    value(&config.kube_proxy_replacement),
                    t,
                ))
                .child(fact("Tunnel protocol", value(&config.tunnel_protocol), t))
                .child(fact("Hubble", value(&config.hubble_enabled), t))
                .child(fact("IPv4 masquerade", value(&config.ipv4_masquerade), t)),
        );
    } else {
        block = block.child(
            text("No cilium-config ConfigMap found in kube-system.")
                .font(type_::LABEL)
                .color(t.text_secondary)
                .w_full()
                .wrap(),
        );
    }

    if !snapshot.available_kinds.is_empty() {
        block = block.child(
            text(format!(
                "Available Cilium CRDs: {}",
                snapshot.available_kinds.join(", ")
            ))
            .font(type_::LABEL)
            .color(t.text_secondary)
            .w_full()
            .wrap(),
        );
    }

    let pods: Vec<_> = s.cilium_component_pods().collect();
    if pods.is_empty() {
        block = block.child(
            text("No Cilium component pods in the current pod snapshot.")
                .font(type_::LABEL)
                .color(t.text_secondary)
                .w_full()
                .wrap(),
        );
    } else {
        let mut rows = col().w_full().gap(1.0);
        for pod in pods {
            let phase = pod.status.to_string();
            let healthy = pod.ready == "1/1" || phase == "Running";
            rows = rows.child(
                row()
                    .w_full()
                    .items_center()
                    .gap(tok::space::S3)
                    .px(tok::space::S2)
                    .py(4.0)
                    .key(format!("cilium-pod-{}/{}", pod.namespace, pod.name))
                    .child(cell(&pod.name, 260.0, t))
                    .child(cell_muted(&pod.namespace, 130.0, t))
                    .child(cell_muted(
                        pod.node.as_deref().unwrap_or("<unset>"),
                        130.0,
                        t,
                    ))
                    .child(el().w(70.0).child(pill(
                        &pod.ready,
                        if healthy {
                            theme::good()
                        } else {
                            theme::warn()
                        },
                    )))
                    .child(el().w(100.0).child(pill(
                        &phase,
                        if healthy {
                            theme::good()
                        } else {
                            theme::warn()
                        },
                    )))
                    .child(cell_muted(format!("{} restarts", pod.restarts), 90.0, t))
                    .child(cell_muted(age(pod.age_secs), 60.0, t)),
            );
        }
        block = block.child(rows);
    }
    block
}

fn value(value: &Option<String>) -> String {
    value.clone().unwrap_or_else(|| "unset".into())
}

fn fact(label: &str, value: String, t: &tok::Theme) -> El {
    col()
        .gap(2.0)
        .child(
            text(label.to_string())
                .font(type_::LABEL)
                .color(t.text_secondary),
        )
        .child(text(value).font(type_::BODY).color(t.text))
}

fn diagnostics_section(s: &AppState, t: &tok::Theme) -> El {
    let diagnostics = s.cilium_diagnostics();
    let mut block = card(t).w_full().key("cilium-diagnostics").child(
        row()
            .w_full()
            .items_center()
            .gap(tok::space::S3)
            .child(section_title("Diagnostics", t))
            .child(el().grow(1.0))
            .child(
                text(format!("{} finding(s)", diagnostics.len()))
                    .font(type_::LABEL)
                    .color(t.text_secondary),
            ),
    );
    if diagnostics.is_empty() {
        block = block.child(
            text("No Cilium diagnostics detected.")
                .font(type_::LABEL)
                .color(theme::good()),
        );
        return block;
    }
    let mut rows = col().w_full().gap(tok::space::S1);
    for (index, diagnostic) in diagnostics.iter().enumerate() {
        let color = match diagnostic.severity {
            CiliumDiagnosticSeverity::Critical => theme::bad(),
            CiliumDiagnosticSeverity::Warning => theme::warn(),
            CiliumDiagnosticSeverity::Info => theme::info(),
        };
        rows = rows.child(
            row()
                .w_full()
                .gap(tok::space::S2)
                .items_center()
                .key(format!("cilium-diagnostic-{index}"))
                .child(el().w(80.0).child(pill(diagnostic.severity.label(), color)))
                .child(el().w(70.0).child(cell_muted(diagnostic.category, 70.0, t)))
                .child(
                    text(diagnostic.message.clone())
                        .font(type_::LABEL)
                        .color(t.text)
                        .grow(1.0)
                        .min_w(0.0)
                        .wrap(),
                ),
        );
    }
    block.child(rows)
}

fn hubble_section(s: &AppState, t: &tok::Theme) -> El {
    let enabled = s
        .cilium
        .as_ref()
        .and_then(|snapshot| snapshot.config.as_ref())
        .and_then(|config| config.hubble_enabled.as_deref());
    let (status, color) = match enabled {
        Some(value) if matches!(value.to_ascii_lowercase().as_str(), "true" | "1" | "yes") => {
            ("enabled", theme::good())
        }
        Some("false") | Some("0") | Some("no") => ("disabled", theme::info()),
        Some(value) => (value, theme::info()),
        None => ("unset", theme::info()),
    };
    let relay: Vec<_> = s.cilium_hubble_relay_pods().collect();
    let ui: Vec<_> = s.cilium_hubble_ui_pods().collect();
    let mut block = card(t)
        .w_full()
        .key("cilium-hubble")
        .child(
            row()
                .w_full()
                .items_center()
                .gap(tok::space::S3)
                .child(section_title("Hubble (optional)", t))
                .child(pill(status, color))
                .child(el().grow(1.0))
                .child(
                    text("Observability is optional; missing Relay or UI does not affect Cilium networking or policies.")
                        .font(type_::LABEL)
                        .color(t.text_secondary),
                ),
        );
    for (label, prefix, pods, empty) in [
        (
            "Hubble Relay",
            "cilium-hubble-relay",
            relay,
            "No Hubble Relay pod in the current pod snapshot.",
        ),
        (
            "Hubble UI",
            "cilium-hubble-ui",
            ui,
            "No Hubble UI pod in the current pod snapshot.",
        ),
    ] {
        if pods.is_empty() {
            block = block.child(
                text(format!("{label}: {empty}"))
                    .font(type_::LABEL)
                    .color(t.text_secondary)
                    .w_full()
                    .wrap(),
            );
            continue;
        }
        for pod in pods {
            let healthy =
                pod.status == crate::kube_client::pods::PodPhase::Running && pod.ready == "1/1";
            block = block.child(
                row()
                    .w_full()
                    .items_center()
                    .gap(tok::space::S3)
                    .key(format!("{prefix}-{}/{}", pod.namespace, pod.name))
                    .child(cell(label, 130.0, t))
                    .child(cell_muted(&pod.namespace, 130.0, t))
                    .child(cell(&pod.name, 260.0, t))
                    .child(el().w(80.0).child(pill(
                        &pod.ready,
                        if healthy {
                            theme::good()
                        } else {
                            theme::warn()
                        },
                    )))
                    .child(el().w(110.0).child(pill(
                        &pod.status.to_string(),
                        if healthy {
                            theme::good()
                        } else {
                            theme::warn()
                        },
                    )))
                    .child(cell_muted(age(pod.age_secs), 60.0, t)),
            );
        }
    }
    block
}

fn cilium_events_section(s: &AppState, t: &tok::Theme) -> El {
    let total = s.cilium_events().count();
    let events: Vec<_> = s.cilium_events().take(15).collect();
    let rows: Vec<El> = events
        .iter()
        .map(|event| {
            let (label, color) = match event.event_type {
                EventType::Warning => ("Warning", theme::warn()),
                EventType::Normal => ("Normal", theme::good()),
                EventType::Other(ref other) => (other.as_str(), theme::info()),
            };
            row()
                .w_full()
                .gap(tok::space::S3)
                .px(tok::space::S3)
                .py(6.0)
                .items_center()
                .key(format!("cilium-event-{}/{}", event.namespace, event.name))
                .child(el().w(90.0).child(pill(label, color)))
                .child(cell(&event.reason, 170.0, t))
                .child(cell(&event.object, 220.0, t))
                .child(cell_muted(
                    if event.namespace.is_empty() {
                        "cluster"
                    } else {
                        &event.namespace
                    },
                    120.0,
                    t,
                ))
                .child(cell_muted(age(event.age_secs), 60.0, t))
                .child(
                    text(event.message.clone())
                        .font(type_::LABEL)
                        .color(t.text)
                        .grow(1.0)
                        .min_w(0.0)
                        .wrap(),
                )
        })
        .collect();
    col()
        .w_full()
        .gap(tok::space::S1)
        .child(section_heading(
            "Cilium events",
            events.len(),
            total,
            "Events involving Cilium or Hubble components and resources",
            None,
            t,
        ))
        .child(table_header(
            &[
                ("Type", 90.0),
                ("Reason", 170.0),
                ("Object", 220.0),
                ("Namespace", 120.0),
                ("Age", 60.0),
                ("Message", 360.0),
            ],
            t,
        ))
        .child(if rows.is_empty() {
            empty_line("No recent Cilium events.", t)
        } else {
            stacked(rows)
        })
}

fn nodes_section(s: &AppState, t: &tok::Theme) -> El {
    let nodes = s.cilium.as_ref().map(|c| c.nodes.as_slice()).unwrap_or(&[]);
    let rows: Vec<El> = nodes.iter().map(|node| node_row(node, t)).collect();
    col()
        .w_full()
        .gap(tok::space::S1)
        .child(section_heading(
            "Nodes & IPAM",
            rows.len(),
            rows.len(),
            "CiliumNode allocation state",
            None,
            t,
        ))
        .child(table_header(
            &[
                ("Node", 160.0),
                ("Addresses", 250.0),
                ("Pod CIDRs", 170.0),
                ("IPAM pools", 80.0),
                ("Used IPs", 70.0),
                ("IPAM status", 160.0),
                ("Age", 55.0),
            ],
            t,
        ))
        .child(if rows.is_empty() {
            empty_line("No CiliumNode objects found.", t)
        } else {
            stacked(rows)
        })
}

fn node_row(node: &CiliumNodeSummary, t: &tok::Theme) -> El {
    let ipam_status = if let Some(error) = &node.operator_error {
        format!("error: {error}")
    } else if !node.depleted_pod_cidrs.is_empty() {
        format!("{} depleted", node.depleted_pod_cidrs.len())
    } else if node.pod_cidrs.is_empty() && node.ipam_pools == 0 {
        "no CIDRs or pools".into()
    } else {
        "ok".into()
    };
    row()
        .w_full()
        .gap(tok::space::S3)
        .px(tok::space::S3)
        .py(6.0)
        .items_center()
        .key(format!("cilium-node-{}", node.name))
        .child(cell(&node.name, 160.0, t))
        .child(cell_muted(or_unset(&node.addresses), 250.0, t))
        .child(cell_muted(or_unset(&node.pod_cidrs), 170.0, t))
        .child(cell_muted(node.ipam_pools.to_string(), 80.0, t))
        .child(cell_muted(node.ipam_used.to_string(), 70.0, t))
        .child(cell_muted(ipam_status, 160.0, t))
        .child(cell_muted(age(node.age_secs), 55.0, t))
}

fn endpoints_section(s: &AppState, t: &tok::Theme) -> El {
    let snapshot = s.cilium.as_ref().expect("cilium snapshot");
    let rows: Vec<El> = snapshot
        .endpoints
        .iter()
        .map(|endpoint| endpoint_row(endpoint, t))
        .collect();
    let hint = format!("{} identities", snapshot.identity_count);
    col()
        .w_full()
        .gap(tok::space::S1)
        .child(section_heading(
            "Endpoints",
            rows.len(),
            rows.len(),
            &hint,
            None,
            t,
        ))
        .child(table_header(
            &[
                ("Namespace", 120.0),
                ("Name", 240.0),
                ("ID", 60.0),
                ("Identity", 90.0),
                ("Labels", 70.0),
                ("State", 130.0),
                ("IPv4", 130.0),
                ("Node", 130.0),
                ("Age", 55.0),
            ],
            t,
        ))
        .child(if rows.is_empty() {
            empty_line("No CiliumEndpoint objects found.", t)
        } else {
            stacked(rows)
        })
}

fn endpoint_row(endpoint: &CiliumEndpointSummary, t: &tok::Theme) -> El {
    row()
        .w_full()
        .gap(tok::space::S3)
        .px(tok::space::S3)
        .py(6.0)
        .items_center()
        .key(format!(
            "cilium-endpoint-{}/{}",
            endpoint.namespace, endpoint.name
        ))
        .child(cell_muted(&endpoint.namespace, 120.0, t))
        .child(cell(&endpoint.name, 240.0, t))
        .child(cell_muted(optional_i64(endpoint.id), 60.0, t))
        .child(cell_muted(optional_i64(endpoint.identity_id), 90.0, t))
        .child(cell_muted(endpoint.identity_labels.to_string(), 70.0, t))
        .child(
            el().w(130.0).child(pill(
                &endpoint.state.clone().unwrap_or_else(|| "unset".into()),
                if endpoint
                    .state
                    .as_deref()
                    .is_some_and(|state| state.eq_ignore_ascii_case("ready"))
                {
                    theme::good()
                } else {
                    theme::warn()
                },
            )),
        )
        .child(cell_muted(
            endpoint.ipv4.clone().unwrap_or_else(|| "unset".into()),
            130.0,
            t,
        ))
        .child(cell_muted(
            endpoint.node.clone().unwrap_or_else(|| "unset".into()),
            130.0,
            t,
        ))
        .child(cell_muted(age(endpoint.age_secs), 55.0, t))
}

fn policies_section(s: &AppState, t: &tok::Theme) -> El {
    let policies = s
        .cilium
        .as_ref()
        .map(|c| c.policies.as_slice())
        .unwrap_or(&[]);
    let rows: Vec<El> = s
        .filtered_cilium_policies()
        .map(|policy| policy_row(policy, s, t))
        .collect();
    let mut creates = row().items_center().gap(tok::space::S2);
    let mut has_create = false;
    if s.cilium_kind_editable(EditableKind::CiliumNetworkPolicy) {
        creates = creates.child(create_button(
            EditableKind::CiliumNetworkPolicy,
            s.selected_namespace.as_deref().unwrap_or("default"),
            t,
        ));
        has_create = true;
    }
    if s.cilium_kind_editable(EditableKind::CiliumClusterwideNetworkPolicy) {
        creates = creates.child(create_button(
            EditableKind::CiliumClusterwideNetworkPolicy,
            "",
            t,
        ));
        has_create = true;
    }
    col()
        .w_full()
        .gap(tok::space::S1)
        .child(section_heading(
            "Policies",
            rows.len(),
            policies.len(),
            "Select a policy to inspect rules · Cluster policies remain visible across namespaces",
            has_create.then_some(creates),
            t,
        ))
        .child(table_header(
            &[
                ("Kind", 220.0),
                ("Namespace", 110.0),
                ("Name", 190.0),
                ("Selector", 240.0),
                ("Ingress", 75.0),
                ("Egress", 70.0),
                ("Deny in/out", 100.0),
                ("Age", 55.0),
            ],
            t,
        ))
        .child(if rows.is_empty() {
            empty_line(
                if policies.is_empty() {
                    "No Cilium policies in the current snapshot."
                } else {
                    "No Cilium policies match the current filter."
                },
                t,
            )
        } else {
            stacked(rows)
        })
}

fn policy_row(policy: &CiliumPolicySummary, s: &AppState, t: &tok::Theme) -> El {
    let id = policy.id();
    let selected = s.selected_cilium_policy.as_ref() == Some(&id);
    let line = row()
        .w_full()
        .gap(tok::space::S3)
        .px(tok::space::S3)
        .py(6.0)
        .items_center()
        .key(format!("cilium-policy-{id}"))
        .fill(if selected {
            t.control_track
        } else {
            rune::Color::TRANSPARENT
        })
        .hover_fill(t.hover)
        .focusable(true)
        .on_press(move |st: &mut AppState| st.selected_cilium_policy = Some(id.clone()))
        .child(cell(&policy.kind, 220.0, t))
        .child(cell_muted(
            policy.namespace.as_deref().unwrap_or("cluster"),
            110.0,
            t,
        ))
        .child(cell(&policy.name, 190.0, t))
        .child(cell_muted(
            policy.selector.clone().unwrap_or_else(|| "unset".into()),
            240.0,
            t,
        ))
        .child(cell_muted(policy.ingress.to_string(), 75.0, t))
        .child(cell_muted(policy.egress.to_string(), 70.0, t))
        .child(cell_muted(
            format!("{} / {}", policy.ingress_deny, policy.egress_deny),
            100.0,
            t,
        ))
        .child(cell_muted(age(policy.age_secs), 55.0, t));
    if selected {
        col()
            .w_full()
            .child(line)
            .child(policy_detail(policy, s, t))
    } else {
        line
    }
}

fn policy_detail(policy: &CiliumPolicySummary, s: &AppState, t: &tok::Theme) -> El {
    let note = |message: String, color| {
        text(message)
            .w_full()
            .wrap_anywhere()
            .font(type_::LABEL)
            .color(color)
    };
    let scope = policy
        .namespace
        .as_ref()
        .map(|ns| format!("namespace {ns}"))
        .unwrap_or_else(|| "cluster".into());
    let mut header = row().w_full().items_center().child(
        text(format!("{} · {} · {scope}", policy.kind, policy.name))
            .grow(1.0)
            .min_w(0.0)
            .wrap_anywhere()
            .font(type_::BODY)
            .color(t.text),
    );
    if let Some(kind) = EditableKind::from_cilium_policy_kind(&policy.kind)
        && s.cilium_kind_editable(kind)
    {
        let namespace = policy.namespace.as_deref().unwrap_or("");
        header = header
            .child(edit_button(kind, namespace, &policy.name, t))
            .child(delete_button(kind, namespace, &policy.name, t));
    }
    header = header.child(
        button("Close", t)
            .key("cilium-policy-close")
            .on_press(|st: &mut AppState| st.selected_cilium_policy = None),
    );
    let mut panel = card(t).w_full().key("cilium-policy-detail").gap(tok::space::S2)
        .child(header)
        .child(note("Default-deny requires explicit allows for selected targets. Other policies and agent enforcement settings also affect traffic.".into(),t.text_secondary));
    if policy.ingress_deny + policy.egress_deny > 0 {
        panel = panel.child(note(
            "Matching deny rules override all allows, including Kubernetes NetworkPolicy.".into(),
            theme::warn(),
        ));
    }
    if policy.specs.is_empty() {
        return panel.child(empty_line("No policy specifications available.", t));
    }
    for (i, spec) in policy.specs.iter().enumerate() {
        if policy.specs.len() > 1 {
            panel = panel.child(note(format!("Spec {}", i + 1), t.text));
        }
        if let Some(description) = &spec.description {
            panel = panel.child(note(description.clone(), t.text_secondary));
        }
        let target = match (&spec.endpoint_selector, &spec.node_selector) {
            (Some(selector), _) => format!("endpointSelector: {selector} · {scope}"),
            (_, Some(selector)) => format!("nodeSelector: {selector}"),
            _ => "Missing target selector".into(),
        };
        panel = panel.child(note(target, t.text));
        if spec.has_fqdns {
            panel = panel.child(note(
                "toFQDNs requires allowed DNS queries visible to the Cilium DNS proxy.".into(),
                theme::warn(),
            ));
        }
        if spec.has_l7 {
            panel = panel.child(note(
                "L7 filters can reject requests even with default-deny disabled.".into(),
                theme::warn(),
            ));
        }
        for (name, d) in [("ingress", &spec.ingress), ("egress", &spec.egress)] {
            let mode = if d.default_deny() { "on" } else { "off" };
            let source = if d.enable_default_deny.is_some() {
                "enableDefaultDeny"
            } else {
                "inferred from rules"
            };
            panel = panel.child(note(
                format!("{name} · default-deny: {mode} ({source})"),
                t.text,
            ));
            for (label, rules) in [
                (name.to_owned(), &d.allow),
                (format!("{name}Deny"), &d.deny),
            ] {
                if rules.is_empty() {
                    panel = panel.child(note(
                        format!("{label}: empty or omitted · no rules"),
                        t.text_secondary,
                    ));
                }
                for (index, rule) in rules.iter().enumerate() {
                    panel = panel.child(
                        text(format!("{label}[{index}]  {rule}"))
                            .font(type_::MONO_CAPTION)
                            .color(t.text)
                            .w_full()
                            .wrap_anywhere(),
                    );
                }
            }
        }
    }
    panel
}

fn cidr_groups_section(s: &AppState, t: &tok::Theme) -> El {
    let groups = s
        .cilium
        .as_ref()
        .map(|c| c.cidr_groups.as_slice())
        .unwrap_or(&[]);
    let kind = EditableKind::CiliumCIDRGroup;
    let editable = s.cilium_kind_editable(kind);
    let rows: Vec<El> = groups
        .iter()
        .map(|group| cidr_group_row(group, editable, t))
        .collect();
    col()
        .w_full()
        .gap(tok::space::S1)
        .child(section_heading(
            "CIDR groups",
            rows.len(),
            rows.len(),
            "CiliumCIDRGroup",
            editable.then(|| create_button(kind, "", t)),
            t,
        ))
        .child(table_header_with_actions(
            &[
                ("Name", 200.0),
                ("CIDRs", 500.0),
                ("Count", 70.0),
                ("Age", 60.0),
            ],
            editable,
            t,
        ))
        .child(if rows.is_empty() {
            empty_line("No CiliumCIDRGroup objects found.", t)
        } else {
            stacked(rows)
        })
}

fn cidr_group_row(group: &CiliumCidrGroupSummary, editable: bool, t: &tok::Theme) -> El {
    let mut line = row()
        .w_full()
        .gap(tok::space::S3)
        .px(tok::space::S3)
        .py(6.0)
        .items_center()
        .key(format!("cilium-cidr-group-{}", group.name))
        .child(cell(&group.name, 200.0, t))
        .child(cell_muted(or_unset(&group.cidrs), 500.0, t))
        .child(cell_muted(group.cidrs.len().to_string(), 70.0, t))
        .child(cell_muted(age(group.age_secs), 60.0, t));
    if editable {
        line = line.child(row_actions(
            EditableKind::CiliumCIDRGroup,
            "",
            &group.name,
            t,
        ));
    }
    line
}

fn pool_section(
    s: &AppState,
    kind: EditableKind,
    pools: &[CiliumPoolSummary],
    t: &tok::Theme,
) -> El {
    let (title, hint, key_prefix, empty) = match kind {
        EditableKind::CiliumLoadBalancerIPPool => (
            "Load balancer IP pools",
            "CiliumLoadBalancerIPPool",
            "cilium-lb-pool",
            "No CiliumLoadBalancerIPPool objects found.",
        ),
        EditableKind::CiliumPodIPPool => (
            "Pod IP pools",
            "CiliumPodIPPool (v2alpha1)",
            "cilium-pod-pool",
            "No CiliumPodIPPool objects found.",
        ),
        _ => return col(),
    };
    let editable = s.cilium_kind_editable(kind);
    let rows: Vec<El> = pools
        .iter()
        .map(|pool| pool_row(pool, key_prefix, editable, kind, t))
        .collect();
    let total = rows.len();
    col()
        .w_full()
        .gap(tok::space::S1)
        .child(section_heading(
            title,
            total,
            total,
            hint,
            editable.then(|| create_button(kind, "", t)),
            t,
        ))
        .child(table_header_with_actions(
            &[
                ("Name", 200.0),
                ("CIDRs", 400.0),
                ("Detail", 180.0),
                ("Age", 60.0),
            ],
            editable,
            t,
        ))
        .child(if rows.is_empty() {
            empty_line(empty, t)
        } else {
            stacked(rows)
        })
}

fn lb_pools_section(s: &AppState, t: &tok::Theme) -> El {
    let pools = s
        .cilium
        .as_ref()
        .map(|c| c.lb_ip_pools.as_slice())
        .unwrap_or(&[]);
    pool_section(s, EditableKind::CiliumLoadBalancerIPPool, pools, t)
}

fn pod_pools_section(s: &AppState, t: &tok::Theme) -> El {
    let pools = s
        .cilium
        .as_ref()
        .map(|c| c.pod_ip_pools.as_slice())
        .unwrap_or(&[]);
    pool_section(s, EditableKind::CiliumPodIPPool, pools, t)
}

fn pool_row(
    pool: &CiliumPoolSummary,
    key_prefix: &str,
    editable: bool,
    kind: EditableKind,
    t: &tok::Theme,
) -> El {
    let mut line = row()
        .w_full()
        .gap(tok::space::S3)
        .px(tok::space::S3)
        .py(6.0)
        .items_center()
        .key(format!("{key_prefix}-{}", pool.name))
        .child(cell(&pool.name, 200.0, t))
        .child(cell_muted(or_unset(&pool.cidrs), 400.0, t))
        .child(cell_muted(
            pool.detail.clone().unwrap_or_else(|| "unset".into()),
            180.0,
            t,
        ))
        .child(cell_muted(age(pool.age_secs), 60.0, t));
    if editable {
        line = line.child(row_actions(kind, "", &pool.name, t));
    }
    line
}

fn l2_announcements_section(s: &AppState, t: &tok::Theme) -> El {
    let policies = s
        .cilium
        .as_ref()
        .map(|c| c.l2_announcement_policies.as_slice())
        .unwrap_or(&[]);
    let kind = EditableKind::CiliumL2AnnouncementPolicy;
    let editable = s.cilium_kind_editable(kind);
    let rows: Vec<El> = policies
        .iter()
        .map(|policy| l2_announcement_row(policy, editable, t))
        .collect();
    let total = rows.len();
    col()
        .w_full()
        .gap(tok::space::S1)
        .child(section_heading(
            "L2 announcements",
            total,
            total,
            "CiliumL2AnnouncementPolicy (v2alpha1)",
            editable.then(|| create_button(kind, "", t)),
            t,
        ))
        .child(table_header_with_actions(
            &[
                ("Name", 200.0),
                ("Interfaces", 240.0),
                ("LB IPs", 80.0),
                ("External IPs", 100.0),
                ("Age", 60.0),
            ],
            editable,
            t,
        ))
        .child(if rows.is_empty() {
            empty_line("No CiliumL2AnnouncementPolicy objects found.", t)
        } else {
            stacked(rows)
        })
}

fn l2_announcement_row(policy: &CiliumL2AnnouncementSummary, editable: bool, t: &tok::Theme) -> El {
    let mut line = row()
        .w_full()
        .gap(tok::space::S3)
        .px(tok::space::S3)
        .py(6.0)
        .items_center()
        .key(format!("cilium-l2-announcement-{}", policy.name))
        .child(cell(&policy.name, 200.0, t))
        .child(cell_muted(or_unset(&policy.interfaces), 240.0, t))
        .child(cell_muted(
            if policy.load_balancer_ips {
                "yes"
            } else {
                "no"
            },
            80.0,
            t,
        ))
        .child(cell_muted(
            if policy.external_ips { "yes" } else { "no" },
            100.0,
            t,
        ))
        .child(cell_muted(age(policy.age_secs), 60.0, t));
    if editable {
        line = line.child(row_actions(
            EditableKind::CiliumL2AnnouncementPolicy,
            "",
            &policy.name,
            t,
        ));
    }
    line
}

fn row_actions(kind: EditableKind, namespace: &str, name: &str, t: &tok::Theme) -> El {
    row()
        .w(200.0)
        .items_center()
        .gap(tok::space::S2)
        .child(edit_button(kind, namespace, name, t))
        .child(delete_button(kind, namespace, name, t))
}

fn table_header_with_actions(columns: &[(&str, f32)], actions: bool, t: &tok::Theme) -> El {
    if actions {
        let mut columns = columns.to_vec();
        columns.push(("Actions", 200.0));
        table_header(&columns, t)
    } else {
        table_header(columns, t)
    }
}

fn section_heading(
    title: &str,
    shown: usize,
    total: usize,
    hint: &str,
    action: Option<El>,
    t: &tok::Theme,
) -> El {
    let mut heading = row()
        .w_full()
        .items_center()
        .gap(tok::space::S3)
        .child(
            text(title.to_string())
                .font(type_::SECTION)
                .color(t.text)
                .padding(tok::space::S2),
        )
        .child(
            text(format!("{shown} of {total}"))
                .font(type_::LABEL)
                .color(t.text_secondary),
        )
        .child(el().grow(1.0))
        .child(
            text(hint.to_string())
                .font(type_::LABEL)
                .color(t.text_secondary),
        );
    if let Some(action) = action {
        heading = heading.child(action);
    }
    heading
}

fn stacked(rows: Vec<El>) -> El {
    let mut column = col().w_full().gap(1.0);
    for row in rows {
        column = column.child(row);
    }
    column
}

fn empty_line(message: &str, t: &tok::Theme) -> El {
    el().w_full().py(tok::space::S3).px(tok::space::S3).child(
        text(message.to_string())
            .font(type_::LABEL)
            .color(t.text_secondary),
    )
}

fn or_unset(values: &[String]) -> String {
    if values.is_empty() {
        "unset".into()
    } else {
        values.join(", ")
    }
}

fn optional_i64(value: Option<i64>) -> String {
    value
        .map(|value| value.to_string())
        .unwrap_or_else(|| "unset".into())
}
