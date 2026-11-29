//! View modules and the root layout.

pub mod alerts;
pub mod deployments;
pub mod events;
pub mod logs;
pub mod namespaces;
pub mod nodes;
pub mod overview;
pub mod pods;
pub mod services;
pub mod volumes;

use rune::tok::{self, type_};
use rune::{Cx, El, col, el, row, text};

use super::components::{button, pill};
use super::state::{AppState, NavTab};

/// Root view: top bar, sidebar, and the active tab.
pub fn root_view(s: &AppState, _cx: &mut Cx<AppState>) -> El {
    let t = tok::theme(s.dark);

    let mut root = col()
        .w_full()
        .h_full()
        .fill(t.bg)
        .child(top_bar(s, &t))
        .child(el().w_full().h(1.0).fill(t.separator))
        .child(
            row()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .child(sidebar(s, &t))
                .child(content(s, &t)),
        );

    if let Some(bar) = confirm_bar(s, &t) {
        root = root.child(bar);
    }
    root
}

fn top_bar(s: &AppState, t: &tok::Theme) -> El {
    let title = text(&s.app_title)
        .font(type_::TITLE)
        .color(t.text)
        .truncate();

    let cluster = text(format!(
        "{} nodes · {} pods · {} deployments",
        s.nodes.len(),
        s.pods.len(),
        s.deployments.len()
    ))
    .font(type_::LABEL)
    .color(t.text_secondary);

    let mut bar = row()
        .w_full()
        .padding(tok::space::S3)
        .gap(tok::space::S3)
        .items_center()
        .fill(t.card)
        .child(title)
        .child(cluster)
        .child(el().grow(1.0));

    // Namespace selector row
    let ns_selector = row()
        .items_center()
        .gap(tok::space::S3)
        .child(
            text(
                s.selected_namespace
                    .clone()
                    .unwrap_or_else(|| "all".to_string()),
            )
            .font(type_::LABEL)
            .color(t.text_secondary),
        )
        .child(button("Select Namespace", t).on_press(|st: &mut AppState| {
            // Cycle through available namespaces (default -> first available -> ... -> all).
            st.cycle_namespace();
        }))
        .child(button("Set to default", t).on_press(|st: &mut AppState| {
            st.selected_namespace = None;
        }));
    bar = bar.child(ns_selector);

    if s.loading {
        bar = bar.child(pill("Refreshing…", super::theme::info()));
    }
    if s.critical_alert_count() > 0 {
        bar = bar.child(pill(
            &format!("{} critical", s.critical_alert_count()),
            super::theme::bad(),
        ));
    }
    if let Some(error) = &s.error_message {
        bar = bar.child(
            text(error.clone())
                .font(type_::LABEL)
                .color(super::theme::bad())
                .max_w(420.0)
                .truncate(),
        );
    }

    bar.child(button("Refresh", t).on_press(|st: &mut AppState| {
        st.error_message = None;
        st.dispatch(super::state::UiEvent::RefreshAll);
    }))
}

fn sidebar(s: &AppState, t: &tok::Theme) -> El {
    let mut side = col()
        .w(190.0)
        .h_full()
        .min_h(0.0)
        .padding(tok::space::S3)
        .gap(2.0)
        .fill(t.card);

    for tab in NavTab::ALL {
        side = side.child(nav_item(s, t, tab));
    }

    side.child(el().grow(1.0)).child(
        text(format!(
            "ns: {}",
            s.selected_namespace.as_deref().unwrap_or("all")
        ))
        .font(type_::LABEL)
        .color(t.text_secondary),
    )
}

fn nav_item(s: &AppState, t: &tok::Theme, tab: NavTab) -> El {
    let active = s.active_tab == tab;
    let mut item = el()
        .w_full()
        .px(tok::space::S3)
        .py(6.0)
        .radius(tok::radius::SM)
        .hover_fill(t.hover)
        .focusable(true)
        .on_press(move |st: &mut AppState| st.active_tab = tab)
        .child(text(tab.label()).font(type_::BODY).color(if active {
            t.text
        } else {
            t.text_secondary
        }));

    if active {
        item = item.fill(t.control_track);
    }
    item
}

fn content(s: &AppState, t: &tok::Theme) -> El {
    let view = match s.active_tab {
        NavTab::Overview => overview::view(s, t),
        NavTab::Nodes => nodes::view(s, t),
        NavTab::Namespaces => namespaces::view(s, t),
        NavTab::Pods => pods::view(s, t),
        NavTab::Deployments => deployments::view(s, t),
        NavTab::Services => services::view(s, t),
        NavTab::Volumes => volumes::view(s, t),
        NavTab::Logs => logs::view(s, t),
        NavTab::Events => events::view(s, t),
        NavTab::Alerts => alerts::view(s, t),
    };

    el().grow(1.0)
        .min_h(0.0)
        .min_w(0.0)
        .padding(tok::space::S6)
        .child(view)
}

fn confirm_bar(s: &AppState, t: &tok::Theme) -> Option<El> {
    let dialog = s.confirm_dialog.as_ref()?;
    Some(
        row()
            .w_full()
            .padding(tok::space::S3)
            .gap(tok::space::S3)
            .items_center()
            .fill(t.card)
            .border_sides([1.0, 0.0, 0.0, 0.0], t.separator)
            .child(
                text(format!("{} — {}", dialog.title, dialog.message))
                    .font(type_::BODY)
                    .color(t.text)
                    .truncate(),
            )
            .child(el().grow(1.0))
            .child(
                button(&dialog.confirm_label, t).on_press(|st: &mut AppState| {
                    if let Some(dialog) = st.confirm_dialog.take() {
                        match dialog.action {
                            super::state::ConfirmAction::DeletePod { namespace, name } => {
                                st.dispatch(super::state::UiEvent::DeletePod { namespace, name });
                            }
                            super::state::ConfirmAction::RestartDeployment { namespace, name } => {
                                st.dispatch(super::state::UiEvent::RestartDeployment {
                                    namespace,
                                    name,
                                });
                            }
                            super::state::ConfirmAction::CordonNode { name } => {
                                st.dispatch(super::state::UiEvent::CordonNode { name });
                            }
                            super::state::ConfirmAction::UncordonNode { name } => {
                                st.dispatch(super::state::UiEvent::UncordonNode { name });
                            }
                        }
                    }
                }),
            )
            .child(
                button(&dialog.cancel_label, t).on_press(|st: &mut AppState| {
                    st.confirm_dialog = None;
                }),
            ),
    )
}

/// Shared scrollable table body: a vertical viewport that owns the height.
pub(crate) fn table_body(rows: Vec<El>) -> El {
    let mut body = col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(1.0)
        .scroll(rune::ScrollSpec::default());

    for row in rows {
        body = body.child(row);
    }
    body
}
