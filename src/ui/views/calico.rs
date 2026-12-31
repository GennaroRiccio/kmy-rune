//! Calico overview with safe dry-run edits through projectcalico.org/v3.
//! Internal IPAM blocks and operator-managed installation details stay read-only;
//! when v3 is unavailable the overview remains readable and edits are disabled.

use rune::tok::{self, type_};
use rune::{El, col, el, row, text};

use crate::kube_client::calico::{
    CalicoBgpConfig, CalicoBgpPeer, CalicoIpPool, CalicoIpamBlock, CalicoPolicy,
    CalicoResourceSummary,
};
use crate::kube_client::manifest::EditableKind;
use crate::ui::components::{
    age, button, card, cell, cell_muted, detail_panel, pill, section_title, table_header,
};
use crate::ui::state::AppState;
use crate::ui::theme;
use crate::ui::views::manifest::{create_button, delete_button, edit_button};

pub fn view(s: &AppState, t: &tok::Theme) -> El {
    let Some(snapshot) = &s.calico else {
        return col();
    };
    let editable = snapshot.v3.is_available();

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
                    text("Calico")
                        .font(type_::TITLE)
                        .color(t.text)
                        .padding(tok::space::S2),
                )
                .child(pill(
                    if editable {
                        "safe edits · dry-run"
                    } else {
                        "read-only · v3 unavailable"
                    },
                    theme::info(),
                ))
                .child(el().grow(1.0))
                .child(
                    text(format!(
                        "{} pools · {} blocks · {} policies · {} BGP peers · {} other resources",
                        snapshot.pools.len(),
                        snapshot.ipam_blocks.len(),
                        snapshot.policies.len(),
                        snapshot.bgp_peers.len(),
                        snapshot.resources.len()
                    ))
                    .font(type_::LABEL)
                    .color(t.text_secondary),
                ),
        );
    if let Some(notice) = snapshot.v3.notice() {
        page = page.child(v3_notice(&notice, t));
    }
    page = page
        .child(status_card(s, t))
        .child(pools_section(s, t, editable))
        .child(ipam_section(s, t))
        .child(policies_section(s, t, editable))
        .child(bgp_section(s, t, editable))
        .child(resources_section(s, t, editable));

    if let Some(policy) = s.selected_calico_policy_summary() {
        page = page.child(detail_panel(policy_detail(policy, editable, t)));
    }
    page
}

fn v3_notice(message: &str, t: &tok::Theme) -> El {
    card(t).w_full().child(
        text(message.to_string())
            .font(type_::BODY)
            .color(theme::warn())
            .w_full()
            .wrap(),
    )
}

fn status_card(s: &AppState, t: &tok::Theme) -> El {
    let mut block = card(t).w_full().child(
        row()
            .w_full()
            .items_center()
            .gap(tok::space::S3)
            .child(section_title("Installation & components", t))
            .child(el().grow(1.0)),
    );

    if let Some(installation) = s.calico_installation() {
        block = block.child(
            row()
                .w_full()
                .flex_wrap()
                .gap(tok::space::S6)
                .child(fact("Installation", installation.name.clone(), t))
                .child(fact(
                    "Variant",
                    installation
                        .variant
                        .clone()
                        .unwrap_or_else(|| "unset".into()),
                    t,
                ))
                .child(fact(
                    "BGP",
                    installation.bgp.clone().unwrap_or_else(|| "unset".into()),
                    t,
                ))
                .child(fact(
                    "Encapsulation",
                    installation
                        .encapsulation
                        .clone()
                        .unwrap_or_else(|| "unset".into()),
                    t,
                )),
        );
    } else {
        block = block.child(
            text("Calico CRDs detected, but no operator Installation object was found.")
                .font(type_::LABEL)
                .color(t.text_secondary)
                .w_full()
                .wrap(),
        );
    }

    let pods: Vec<_> = s.calico_component_pods().collect();
    if pods.is_empty() {
        block = block.child(
            text("No Calico component pods in the current pod snapshot.")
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
                    .key(format!("calico-pod-{}/{}", pod.namespace, pod.name))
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
                    .child(cell_muted(age(pod.age_secs), 60.0, t)),
            );
        }
        block = block.child(rows);
    }
    block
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

fn row_actions(kind: EditableKind, namespace: &str, name: &str, t: &tok::Theme) -> El {
    row()
        .w(200.0)
        .items_center()
        .gap(tok::space::S2)
        .child(edit_button(kind, namespace, name, t))
        .child(delete_button(kind, namespace, name, t))
}

fn pools_section(s: &AppState, t: &tok::Theme, editable: bool) -> El {
    let rows: Vec<El> = s
        .filtered_calico_pools()
        .map(|pool| pool_row(pool, editable, t))
        .collect();
    let total = s.calico.as_ref().map(|c| c.pools.len()).unwrap_or(0);
    let mut headers = vec![
        ("Name", 180.0),
        ("CIDR", 130.0),
        ("Block", 55.0),
        ("NAT", 55.0),
        ("Assignment", 100.0),
        ("Allowed uses", 150.0),
        ("Node selector", 110.0),
        ("Encapsulation", 120.0),
        ("Age", 55.0),
    ];
    if editable {
        headers.push(("Actions", 200.0));
    }

    col()
        .w_full()
        .gap(tok::space::S1)
        .child(section_heading(
            "IP pools",
            rows.len(),
            total,
            "Encapsulation is shown as configured; unset is not inferred",
            editable.then(|| create_button(EditableKind::IpPool, "", t)),
            t,
        ))
        .child(table_header(&headers, t))
        .child(if rows.is_empty() {
            empty_line("No Calico IP pools match the current filter.", t)
        } else {
            stacked(rows)
        })
}

fn pool_row(pool: &CalicoIpPool, editable: bool, t: &tok::Theme) -> El {
    let name = if pool.disabled {
        format!("{} · disabled", pool.name)
    } else {
        pool.name.clone()
    };
    let mut row = row()
        .w_full()
        .gap(tok::space::S3)
        .px(tok::space::S3)
        .py(6.0)
        .items_center()
        .key(format!("calico-pool-{}", pool.name))
        .child(cell(name, 180.0, t))
        .child(cell_muted(
            if pool.cidr.is_empty() {
                "<unset>".into()
            } else {
                pool.cidr.clone()
            },
            130.0,
            t,
        ))
        .child(cell_muted(
            pool.block_size
                .map(|value| value.to_string())
                .unwrap_or_else(|| "unset".into()),
            55.0,
            t,
        ))
        .child(cell_muted(
            pool.nat_outgoing
                .map(|value| if value { "yes" } else { "no" }.to_string())
                .unwrap_or_else(|| "unset".into()),
            55.0,
            t,
        ))
        .child(cell_muted(
            pool.assignment_mode
                .clone()
                .unwrap_or_else(|| "unset".into()),
            100.0,
            t,
        ))
        .child(cell_muted(
            if pool.allowed_uses.is_empty() {
                "<unset>".into()
            } else {
                pool.allowed_uses.join(", ")
            },
            150.0,
            t,
        ))
        .child(cell_muted(
            pool.node_selector.clone().unwrap_or_else(|| "unset".into()),
            110.0,
            t,
        ))
        .child(cell_muted(
            pool.encapsulation.clone().unwrap_or_else(|| "unset".into()),
            120.0,
            t,
        ))
        .child(cell_muted(age(pool.age_secs), 55.0, t));
    if editable {
        row = row.child(row_actions(EditableKind::IpPool, "", &pool.name, t));
    }
    row
}

fn ipam_section(s: &AppState, t: &tok::Theme) -> El {
    let rows: Vec<El> = s
        .filtered_calico_ipam_blocks()
        .map(|block| ipam_row(block, t))
        .collect();
    let total = s.calico.as_ref().map(|c| c.ipam_blocks.len()).unwrap_or(0);

    col()
        .w_full()
        .gap(tok::space::S1)
        .child(section_heading(
            "IPAM blocks",
            rows.len(),
            total,
            "",
            None,
            t,
        ))
        .child(table_header(
            &[
                ("CIDR", 180.0),
                ("Node", 180.0),
                ("State", 120.0),
                ("Allocated", 100.0),
                ("Age", 60.0),
            ],
            t,
        ))
        .child(if rows.is_empty() {
            empty_line("No Calico IPAM blocks found.", t)
        } else {
            stacked(rows)
        })
}

fn ipam_row(block: &CalicoIpamBlock, t: &tok::Theme) -> El {
    row()
        .w_full()
        .gap(tok::space::S3)
        .px(tok::space::S3)
        .py(6.0)
        .items_center()
        .key(format!("calico-block-{}", block.cidr))
        .child(cell(
            if block.cidr.is_empty() {
                "<unset>".into()
            } else {
                block.cidr.clone()
            },
            180.0,
            t,
        ))
        .child(cell_muted(
            block.node.clone().unwrap_or_else(|| "unset".into()),
            180.0,
            t,
        ))
        .child(cell_muted(
            block.state.clone().unwrap_or_else(|| "unset".into()),
            120.0,
            t,
        ))
        .child(cell_muted(
            format!("{} / {}", block.allocated, block.total),
            100.0,
            t,
        ))
        .child(cell_muted(age(block.age_secs), 60.0, t))
}

fn policies_section(s: &AppState, t: &tok::Theme, editable: bool) -> El {
    let rows: Vec<El> = s
        .filtered_calico_policies()
        .map(|policy| policy_row(policy, s, t))
        .collect();
    let total = s.calico.as_ref().map(|c| c.policies.len()).unwrap_or(0);

    col()
        .w_full()
        .gap(tok::space::S1)
        .child(section_heading(
            "Policies",
            rows.len(),
            total,
            "Click a policy to inspect its rules",
            editable.then(|| {
                row()
                    .gap(tok::space::S2)
                    .items_center()
                    .child(create_button(
                        EditableKind::NetworkPolicy,
                        s.selected_namespace.as_deref().unwrap_or("default"),
                        t,
                    ))
                    .child(create_button(EditableKind::GlobalNetworkPolicy, "", t))
            }),
            t,
        ))
        .child(table_header(
            &[
                ("Kind", 170.0),
                ("Namespace", 100.0),
                ("Name", 170.0),
                ("Tier", 90.0),
                ("Order", 55.0),
                ("Selector", 220.0),
                ("Rules", 100.0),
                ("Age", 55.0),
            ],
            t,
        ))
        .child(if rows.is_empty() {
            empty_line("No Calico policies match the current filter.", t)
        } else {
            stacked(rows)
        })
}

fn policy_row(policy: &CalicoPolicy, s: &AppState, t: &tok::Theme) -> El {
    let id = policy.id();
    let selected = s.selected_calico_policy.as_deref() == Some(id.as_str());
    row()
        .w_full()
        .gap(tok::space::S3)
        .px(tok::space::S3)
        .py(6.0)
        .items_center()
        .radius(tok::radius::SM)
        .fill(if selected {
            t.control_track
        } else {
            rune::Color::TRANSPARENT
        })
        .hover_fill(t.hover)
        .focusable(true)
        .on_press(move |st: &mut AppState| {
            st.selected_calico_policy = Some(id.clone());
        })
        .key(format!("calico-policy-{}", policy.id()))
        .child(cell(&policy.kind, 170.0, t))
        .child(cell_muted(
            policy.namespace.as_deref().unwrap_or("global"),
            100.0,
            t,
        ))
        .child(cell(&policy.name, 170.0, t))
        .child(cell_muted(&policy.tier, 90.0, t))
        .child(cell_muted(
            policy
                .order
                .map(|order| order.to_string())
                .unwrap_or_else(|| "unset".into()),
            55.0,
            t,
        ))
        .child(cell_muted(
            policy.selector.clone().unwrap_or_else(|| "unset".into()),
            220.0,
            t,
        ))
        .child(cell_muted(
            format!("{} in / {} out", policy.ingress.len(), policy.egress.len()),
            100.0,
            t,
        ))
        .child(cell_muted(age(policy.age_secs), 55.0, t))
}

fn policy_detail(policy: &CalicoPolicy, editable: bool, t: &tok::Theme) -> El {
    let title = match &policy.namespace {
        Some(namespace) => format!("{} · {namespace}/{}", policy.kind, policy.name),
        None => format!("{} · {}", policy.kind, policy.name),
    };
    let mut header = row()
        .w_full()
        .items_center()
        .gap(tok::space::S3)
        .child(text(title).font(type_::BODY).color(t.text))
        .child(pill(&policy.tier, theme::info()))
        .child(el().grow(1.0));
    if editable && let Some(kind) = EditableKind::from_calico_policy_kind(&policy.kind) {
        let namespace = policy.namespace.as_deref().unwrap_or("");
        header = header
            .child(edit_button(kind, namespace, &policy.name, t))
            .child(delete_button(kind, namespace, &policy.name, t));
    }
    header = header.child(button("Close", t).on_press(|st: &mut AppState| {
        st.selected_calico_policy = None;
    }));
    let mut detail = col()
        .w_full()
        .gap(tok::space::S2)
        .padding(tok::space::S3)
        .radius(tok::radius::SM)
        .fill(t.card)
        .border(1.0, t.card_border)
        .child(header)
        .child(
            text(format!(
                "Selector: {}",
                policy.selector.as_deref().unwrap_or("unset")
            ))
            .font(type_::LABEL)
            .color(t.text_secondary)
            .w_full()
            .wrap(),
        );
    if let Some(namespace_selector) = &policy.namespace_selector {
        detail = detail.child(
            text(format!("Namespace selector: {namespace_selector}"))
                .font(type_::LABEL)
                .color(t.text_secondary)
                .w_full()
                .wrap(),
        );
    }
    detail = detail.child(
        text(format!(
            "Policy types: {}",
            if policy.policy_types.is_empty() {
                "unset".into()
            } else {
                policy.policy_types.join(", ")
            }
        ))
        .font(type_::LABEL)
        .color(t.text_secondary),
    );
    detail = detail.child(rule_block(
        "Ingress",
        policy.covers_ingress(),
        &policy.ingress,
        t,
    ));
    detail.child(rule_block(
        "Egress",
        policy.covers_egress(),
        &policy.egress,
        t,
    ))
}

fn rule_block(label: &str, covered: bool, rules: &[String], t: &tok::Theme) -> El {
    let mut block = col().w_full().gap(2.0).child(
        text(label.to_string())
            .font(type_::LABEL)
            .color(t.text_secondary)
            .padding(tok::space::S1),
    );
    if !covered {
        return block.child(
            text("Not covered by this policy's types.")
                .font(type_::BODY)
                .color(t.text_secondary),
        );
    }
    if rules.is_empty() {
        return block.child(
            text("No rules specified in this direction.")
                .font(type_::BODY)
                .color(t.text_secondary),
        );
    }
    for rule in rules {
        block = block.child(
            row()
                .w_full()
                .gap(tok::space::S2)
                .child(text("•").font(type_::BODY).color(t.text_secondary))
                .child(
                    text(rule.clone())
                        .font(type_::MONO_CAPTION)
                        .color(t.text)
                        .grow(1.0)
                        .min_w(0.0)
                        .wrap_anywhere(),
                ),
        );
    }
    block
}

fn bgp_section(s: &AppState, t: &tok::Theme, editable: bool) -> El {
    let configs: Vec<El> = s
        .filtered_calico_bgp_configs()
        .map(|config| bgp_config_row(config, editable, t))
        .collect();
    let peers: Vec<El> = s
        .filtered_calico_bgp_peers()
        .map(|peer| bgp_peer_row(peer, editable, t))
        .collect();
    let total_configs = s.calico.as_ref().map(|c| c.bgp_configs.len()).unwrap_or(0);
    let total_peers = s.calico.as_ref().map(|c| c.bgp_peers.len()).unwrap_or(0);

    let mut config_headers = vec![
        ("Name", 180.0),
        ("AS number", 100.0),
        ("Node-to-node mesh", 140.0),
        ("Log level", 110.0),
        ("Age", 60.0),
    ];
    if editable {
        config_headers.push(("Actions", 200.0));
    }
    let mut peer_headers = vec![
        ("Name", 160.0),
        ("Node", 120.0),
        ("Peer IP", 130.0),
        ("ASN", 70.0),
        ("Source", 130.0),
        ("Node selector", 150.0),
        ("Peer selector", 150.0),
        ("Age", 55.0),
    ];
    if editable {
        peer_headers.push(("Actions", 200.0));
    }
    let mut peers_heading = row()
        .w_full()
        .items_center()
        .gap(tok::space::S3)
        .child(
            text("BGP peers")
                .font(type_::SECTION)
                .color(t.text)
                .padding(tok::space::S2),
        )
        .child(
            text(format!("{} of {}", peers.len(), total_peers))
                .font(type_::LABEL)
                .color(t.text_secondary),
        )
        .child(el().grow(1.0));
    if editable {
        peers_heading = peers_heading.child(create_button(EditableKind::BgpPeer, "", t));
    }

    col()
        .w_full()
        .gap(tok::space::S1)
        .child(section_heading(
            "BGP configurations",
            configs.len(),
            total_configs,
            "Read directly from BGPConfiguration objects",
            editable.then(|| create_button(EditableKind::BgpConfiguration, "", t)),
            t,
        ))
        .child(table_header(&config_headers, t))
        .child(if configs.is_empty() {
            empty_line("No Calico BGP configurations found.", t)
        } else {
            stacked(configs)
        })
        .child(peers_heading)
        .child(table_header(&peer_headers, t))
        .child(if peers.is_empty() {
            empty_line("No Calico BGP peers found.", t)
        } else {
            stacked(peers)
        })
}

fn resources_section(s: &AppState, t: &tok::Theme, editable: bool) -> El {
    let rows: Vec<El> = s
        .filtered_calico_resources()
        .map(|resource| resource_row(resource, editable, t))
        .collect();
    let total = s.calico.as_ref().map(|c| c.resources.len()).unwrap_or(0);
    let mut headers = vec![
        ("Kind", 210.0),
        ("Namespace", 100.0),
        ("Name", 170.0),
        ("Details", 300.0),
        ("Age", 55.0),
    ];
    if editable {
        headers.push(("Actions", 200.0));
    }
    let action = editable.then(|| {
        col()
            .gap(tok::space::S2)
            .child(
                row()
                    .gap(tok::space::S2)
                    .items_center()
                    .child(create_button(EditableKind::HostEndpoint, "", t))
                    .child(create_button(
                        EditableKind::NetworkSet,
                        s.selected_namespace.as_deref().unwrap_or("default"),
                        t,
                    ))
                    .child(create_button(EditableKind::GlobalNetworkSet, "", t))
                    .child(create_button(EditableKind::FelixConfiguration, "", t)),
            )
            .child(
                row()
                    .gap(tok::space::S2)
                    .items_center()
                    .child(create_button(
                        EditableKind::KubeControllersConfiguration,
                        "",
                        t,
                    ))
                    .child(create_button(EditableKind::IpamConfig, "", t))
                    .child(create_button(EditableKind::IpReservation, "", t))
                    .child(create_button(EditableKind::Tier, "", t)),
            )
    });
    col()
        .w_full()
        .gap(tok::space::S1)
        .child(section_heading(
            "Other Calico resources",
            rows.len(),
            total,
            "Host endpoints, network sets, Felix, controllers, IPAM configs and tiers",
            action,
            t,
        ))
        .child(table_header(&headers, t))
        .child(if rows.is_empty() {
            empty_line("No other Calico resources found.", t)
        } else {
            stacked(rows)
        })
}

fn resource_row(resource: &CalicoResourceSummary, editable: bool, t: &tok::Theme) -> El {
    let scope = resource.namespace.as_deref().unwrap_or("cluster");
    let mut row = row()
        .w_full()
        .gap(tok::space::S3)
        .px(tok::space::S3)
        .py(6.0)
        .items_center()
        .key(format!(
            "calico-resource-{}:{}/{}",
            resource.kind, scope, resource.name
        ))
        .child(cell(&resource.kind, 210.0, t))
        .child(cell_muted(scope, 100.0, t))
        .child(cell(&resource.name, 170.0, t))
        .child(cell_muted(
            resource.detail.clone().unwrap_or_else(|| "unset".into()),
            300.0,
            t,
        ))
        .child(cell_muted(age(resource.age_secs), 55.0, t));
    if editable && let Some(kind) = EditableKind::from_calico_kind(&resource.kind) {
        row = row.child(row_actions(
            kind,
            resource.namespace.as_deref().unwrap_or(""),
            &resource.name,
            t,
        ));
    }
    row
}

fn bgp_config_row(config: &CalicoBgpConfig, editable: bool, t: &tok::Theme) -> El {
    let mut row = row()
        .w_full()
        .gap(tok::space::S3)
        .px(tok::space::S3)
        .py(6.0)
        .items_center()
        .key(format!("calico-bgp-config-{}", config.name))
        .child(cell(&config.name, 180.0, t))
        .child(cell_muted(
            config
                .as_number
                .map(|value| value.to_string())
                .unwrap_or_else(|| "unset".into()),
            100.0,
            t,
        ))
        .child(cell_muted(
            config
                .node_to_node_mesh_enabled
                .map(|value| if value { "enabled" } else { "disabled" }.to_string())
                .unwrap_or_else(|| "unset".into()),
            140.0,
            t,
        ))
        .child(cell_muted(
            config.log_level.clone().unwrap_or_else(|| "unset".into()),
            110.0,
            t,
        ))
        .child(cell_muted(age(config.age_secs), 60.0, t));
    if editable {
        row = row.child(row_actions(
            EditableKind::BgpConfiguration,
            "",
            &config.name,
            t,
        ));
    }
    row
}

fn bgp_peer_row(peer: &CalicoBgpPeer, editable: bool, t: &tok::Theme) -> El {
    let mut row = row()
        .w_full()
        .gap(tok::space::S3)
        .px(tok::space::S3)
        .py(6.0)
        .items_center()
        .key(format!("calico-bgp-peer-{}", peer.name))
        .child(cell(&peer.name, 160.0, t))
        .child(cell_muted(
            peer.node.clone().unwrap_or_else(|| "unset".into()),
            120.0,
            t,
        ))
        .child(cell_muted(
            peer.peer_ip.clone().unwrap_or_else(|| "unset".into()),
            130.0,
            t,
        ))
        .child(cell_muted(
            peer.as_number
                .map(|value| value.to_string())
                .unwrap_or_else(|| "unset".into()),
            70.0,
            t,
        ))
        .child(cell_muted(
            peer.source_address
                .clone()
                .unwrap_or_else(|| "unset".into()),
            130.0,
            t,
        ))
        .child(cell_muted(
            peer.node_selector.clone().unwrap_or_else(|| "unset".into()),
            150.0,
            t,
        ))
        .child(cell_muted(
            peer.peer_selector.clone().unwrap_or_else(|| "unset".into()),
            150.0,
            t,
        ))
        .child(cell_muted(age(peer.age_secs), 55.0, t));
    if editable {
        row = row.child(row_actions(EditableKind::BgpPeer, "", &peer.name, t));
    }
    row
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
