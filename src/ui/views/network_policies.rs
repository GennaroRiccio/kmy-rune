//! NetworkPolicy inventory with a readable rule detail.

use rune::tok::{self, type_};
use rune::{El, col, el, row, text};

use crate::kube_client::networkpolicies::NetworkPolicySummary;
use crate::ui::components::{
    age, button, cell, cell_muted, detail_panel, empty, pill, table_header,
};
use crate::ui::state::AppState;
use crate::ui::theme;
use crate::ui::views::table_body;

pub fn view(s: &AppState, t: &tok::Theme) -> El {
    let rows: Vec<El> = s
        .filtered_network_policies()
        .map(|policy| {
            let selected = s
                .selected_network_policy
                .as_ref()
                .is_some_and(|(ns, name)| ns == &policy.namespace && name == &policy.name);
            let namespace = policy.namespace.clone();
            let name = policy.name.clone();

            let mut direction = row().w(110.0).gap(tok::space::S2);
            if policy.covers_ingress() {
                direction = direction.child(pill("ingress", theme::info()));
            }
            if policy.covers_egress() {
                direction = direction.child(pill("egress", theme::warn()));
            }

            let pod_count = s.pods_selected_by_policy(policy).count();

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
                    st.selected_network_policy = Some((namespace.clone(), name.clone()));
                })
                .key(format!("{}/{}", policy.namespace, policy.name))
                .child(cell(&policy.name, 190.0, t))
                .child(cell_muted(&policy.namespace, 120.0, t))
                .child(cell_muted(policy.pod_selector.describe(), 240.0, t))
                .child(direction)
                .child(cell_muted(
                    format!("{} in / {} out", policy.ingress.len(), policy.egress.len()),
                    90.0,
                    t,
                ))
                .child(cell_muted(pod_count.to_string(), 50.0, t))
                .child(cell_muted(age(policy.age_secs), 60.0, t))
        })
        .collect();

    let total = s.network_policies.len();
    let shown = s.filtered_network_policies().count();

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
                .child(
                    text("Network Policies")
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
                ("Name", 190.0),
                ("Namespace", 120.0),
                ("Applies to", 240.0),
                ("Direction", 110.0),
                ("Rules", 90.0),
                ("Pods", 50.0),
                ("Age", 60.0),
            ],
            t,
        ))
        .child(if rows.is_empty() {
            empty(empty_message(s), t)
        } else {
            table_body(rows)
        });

    if let Some(policy) = s.selected_network_policy_summary() {
        root = root.child(detail_panel(policy_detail(policy, s, t)));
    }
    root
}

fn empty_message(s: &AppState) -> &'static str {
    if !s.search_query.trim().is_empty() {
        "No network policies match the search."
    } else if s.selected_namespace.is_some() {
        "No network policies in the selected namespace."
    } else {
        "No network policies visible with the current credentials."
    }
}

/// Rule detail: directions, selectors, ports and the pods the policy covers.
fn policy_detail(policy: &NetworkPolicySummary, s: &AppState, t: &tok::Theme) -> El {
    let pods: Vec<String> = s
        .pods_selected_by_policy(policy)
        .map(|pod| pod.name.clone())
        .collect();
    let pods_line = if pods.is_empty() {
        "Applies to no running pods.".to_string()
    } else {
        let mut shown = pods.iter().take(12).cloned().collect::<Vec<_>>().join(", ");
        if pods.len() > 12 {
            shown.push_str(&format!(", … (+{})", pods.len() - 12));
        }
        format!("Applies to {} pod(s): {shown}", pods.len())
    };

    let mut detail = col()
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
                    text(format!("{}/{}", policy.namespace, policy.name))
                        .font(type_::BODY)
                        .color(t.text),
                )
                .child(pill(&policy.policy_types.join(" + "), theme::info()))
                .child(el().grow(1.0))
                .child(button("Close", t).on_press(|st: &mut AppState| {
                    st.selected_network_policy = None;
                })),
        )
        .child(
            text(pods_line)
                .font(type_::LABEL)
                .color(t.text_secondary)
                .truncate(),
        )
        .child(
            text(format!("Pod selector: {}", policy.pod_selector.describe()))
                .font(type_::LABEL)
                .color(t.text_secondary)
                .truncate(),
        );

    detail = detail.child(direction_rules(
        "Ingress",
        policy.covers_ingress(),
        &policy.ingress,
        t,
    ));
    detail = detail.child(direction_rules(
        "Egress",
        policy.covers_egress(),
        &policy.egress,
        t,
    ));
    detail
}

fn direction_rules(
    label: &str,
    covered: bool,
    rules: &[crate::kube_client::networkpolicies::NetworkPolicyRuleSummary],
    t: &tok::Theme,
) -> El {
    let mut block = col().w_full().gap(2.0).child(
        text(label)
            .font(type_::LABEL)
            .color(t.text_secondary)
            .padding(tok::space::S1),
    );

    if !covered {
        block = block.child(
            text("Not restricted: this policy does not cover this direction.")
                .font(type_::BODY)
                .color(t.text_secondary),
        );
        return block;
    }

    if rules.is_empty() {
        return block.child(
            text("Denies all traffic in this direction.")
                .font(type_::BODY)
                .color(theme::warn()),
        );
    }

    for rule in rules {
        block = block.child(
            text(rule.describe())
                .font(type_::BODY)
                .color(t.text)
                .truncate(),
        );
    }
    block
}
