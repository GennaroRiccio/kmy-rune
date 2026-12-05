//! View modules and the root layout.

pub mod alerts;
pub mod app_logs;
pub mod deployments;
pub mod endpoints;
pub mod events;
pub mod gateways;
pub mod http_routes;
pub mod ingress;
pub mod logs;
pub mod metrics;
pub mod namespaces;
pub mod network_policies;
pub mod nodes;
pub mod overview;
pub mod pods;
pub mod services;
pub mod volumes;

use rune::tok::{self, type_};
use rune::{
    Cx, El, LoopSpec, SpringPair, TextStyle, Transition, Vec2, col, el, row, text, text_input,
};
use rune_kit::{Sidebar, SidebarRow, SidebarSection, Toolbar};

use super::components::{button, pill};
use super::state::{AppState, NavTab};
use super::theme;

/// Root view: top bar, sidebar, and the active tab.
pub fn root_view(s: &AppState, _cx: &mut Cx<AppState>) -> El {
    let t = theme::theme(s.dark);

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
                .child(el().w(1.0).h_full().fill(t.separator))
                .child(content(s, &t)),
        );

    for overlay in confirm_overlays(s, &t) {
        root = root.child(overlay);
    }
    if s.ns_menu_open {
        root = root.child(ns_menu(s, &t));
    }
    if let Some(toasts) = toast_layer(s) {
        root = root.child(toasts);
    }
    root
}

/// Floating namespace picker drawn above the content area.
fn ns_menu(s: &AppState, t: &tok::Theme) -> El {
    let mut list = col().w_full().gap(1.0).child(ns_menu_item(s, t, None));
    for namespace in &s.available_namespaces {
        list = list.child(ns_menu_item(s, t, Some(namespace.clone())));
    }

    col()
        .key("ns-menu")
        .pin(None, Some(52.0), Some(100.0), None)
        .w(260.0)
        .max_h(380.0)
        // Pops out of the toolbar button's corner, the way a menu should.
        .motion(tok::motion::SNAP)
        .transition(
            Transition::scale_anchor(0.96, Vec2::new(1.0, 0.0)).combined(Transition::opacity()),
        )
        .padding(tok::space::S2)
        .gap(tok::space::S2)
        .radius(tok::radius::SM)
        .fill(t.card)
        .border(1.0, t.card_border)
        .shadow(8.0, 24.0, t.shadow)
        .scroll(rune::ScrollSpec::default())
        .child(
            text("Namespace filter")
                .font(type_::LABEL)
                .color(t.text_secondary),
        )
        .child(list)
}

fn ns_menu_item(s: &AppState, t: &tok::Theme, namespace: Option<String>) -> El {
    let active = s.selected_namespace == namespace;
    let label = namespace
        .clone()
        .unwrap_or_else(|| "All namespaces".to_string());

    let mut item = el()
        .w_full()
        .px(tok::space::S2)
        .py(6.0)
        .radius(tok::radius::SM)
        .hover_fill(t.hover)
        .focusable(true)
        .on_press(move |st: &mut AppState| st.select_namespace(namespace.clone()))
        .child(
            text(label)
                .font(type_::BODY)
                .color(if active { t.text } else { t.text_secondary }),
        );

    if active {
        item = item.fill(t.control_track);
    }
    item
}

fn top_bar(s: &AppState, t: &tok::Theme) -> El {
    let kit = rune_theme_opencode::kit(s.dark);

    let mut bar = Toolbar::new()
        .leading(
            text(&s.app_title)
                .font(type_::TITLE)
                .color(t.text)
                .truncate(),
        )
        .leading(
            text(format!(
                "{} nodes · {} pods · {} deployments",
                s.nodes.len(),
                s.pods.len(),
                s.deployments.len()
            ))
            .font(type_::LABEL)
            .color(t.text_secondary),
        );

    // Search box: filters pods and events by name/reason/message.
    let search = text_input(&s.search_edit, TextStyle::new(13.0, 400.0))
        .single_line()
        .label("Search")
        .placeholder("Search resources…", t.text_secondary)
        .w(200.0)
        .px(tok::space::S2)
        .py(5.0)
        .radius(tok::radius::SM)
        .fill(t.control_track)
        .on_edit(|st: &mut AppState| &mut st.search_edit)
        .on_input_change(|st: &mut AppState, _tx| {
            st.search_query = st.search_edit.text.clone();
        });
    bar = bar.trailing(search);

    // Namespace picker: toggles an overlay listing every available namespace.
    let ns_label = format!("ns: {} ▾", s.selected_namespace.as_deref().unwrap_or("all"));
    bar = bar.trailing(button(&ns_label, t).on_press(|st: &mut AppState| {
        st.ns_menu_open = !st.ns_menu_open;
    }));

    if s.loading {
        // A slow pulse, so a refresh that takes a moment reads as work in
        // progress instead of a frozen screen. Loops keep running across
        // poll-driven commits, unlike transitions.
        bar = bar.trailing(
            pill("Refreshing…", super::theme::info())
                .looping(LoopSpec::opacity(1.2, 0.0, 0.55, 1.0)),
        );
    }
    if s.critical_alert_count() > 0 {
        bar = bar.trailing(pill(
            &format!("{} critical", s.critical_alert_count()),
            super::theme::bad(),
        ));
    }
    if let Some(error) = &s.error_message {
        bar = bar.trailing(
            text(error.clone())
                .font(type_::LABEL)
                .color(super::theme::bad())
                .max_w(260.0)
                .truncate(),
        );
    }

    // Theme toggle: shows the palette it switches to.
    let theme_label = if s.dark { "☀ Light" } else { "☾ Dark" };
    bar = bar.trailing(button(theme_label, t).on_press(|st: &mut AppState| st.toggle_theme()));

    bar.trailing(button("Refresh", t).on_press(|st: &mut AppState| {
        st.error_message = None;
        st.ns_menu_open = false;
        st.dispatch(super::state::UiEvent::RefreshAll);
    }))
    .build(kit)
}

fn sidebar(s: &AppState, t: &tok::Theme) -> El {
    let kit = rune_theme_opencode::kit(s.dark);

    let mut section = SidebarSection::new("Cluster");
    for tab in NavTab::ALL {
        // Gateway API tabs only exist on clusters that serve the CRDs.
        if tab.needs_gateway_api() && !s.gateway_api {
            continue;
        }
        let row = SidebarRow::new(tab.label())
            .selected(s.active_tab == tab)
            .on_select(move |st: &mut AppState, _tx: &mut rune::Tx| {
                st.active_tab = tab;
                st.ns_menu_open = false;
            })
            .build(kit);
        section = section.row(row);
    }

    let footer = text(format!(
        "ns: {}",
        s.selected_namespace.as_deref().unwrap_or("all")
    ))
    .font(type_::LABEL)
    .color(t.text_secondary);

    el().w(210.0).h_full().min_h(0.0).fill(t.card).child(
        Sidebar::new()
            .label("Navigation")
            .inset(10.0)
            .section(section)
            .footer(footer)
            .build(kit),
    )
}

fn content(s: &AppState, t: &tok::Theme) -> El {
    // Full-area dialogs take over the content pane while open. The key tells
    // the diff that a different screen arrived, so the presence transition
    // below fades the old one out instead of morphing one table into another.
    let (key, view) = if s.file_dialog.is_some() {
        ("file-editor", logs::file_editor(s, t))
    } else if s.deploy_dialog.is_some() {
        ("deploy-editor", deployments::deploy_editor(s, t))
    } else {
        (
            s.active_tab.label(),
            match s.active_tab {
                NavTab::Overview => overview::view(s, t),
                NavTab::Nodes => nodes::view(s, t),
                NavTab::Namespaces => namespaces::view(s, t),
                NavTab::Pods => pods::view(s, t),
                NavTab::Deployments => deployments::view(s, t),
                NavTab::Services => services::view(s, t),
                NavTab::Ingresses => ingress::view(s, t),
                NavTab::Endpoints => endpoints::view(s, t),
                NavTab::NetworkPolicies => network_policies::view(s, t),
                NavTab::Volumes => volumes::view(s, t),
                NavTab::Metrics => metrics::view(s, t),
                NavTab::Logs => logs::view(s, t),
                NavTab::AppLogs => app_logs::view(s, t),
                NavTab::Events => events::view(s, t),
                NavTab::Alerts => alerts::view(s, t),
                NavTab::Gateways => gateways::view(s, t),
                NavTab::HttpRoutes => http_routes::view(s, t),
            },
        )
    };

    el().grow(1.0)
        .min_h(0.0)
        .min_w(0.0)
        .padding(tok::space::S6)
        .child(
            // A tab switch is a user action, so the entrance plays: the new
            // screen rises 6 pt while it fades in. Poll-driven refreshes are
            // unprompted commits and still land instantly.
            view.key(key).transition(
                Transition::offset(0.0, 6.0)
                    .combined(Transition::opacity())
                    .springs(SpringPair::new(tok::motion::SNAP, tok::motion::SNAP_EXIT)),
            ),
        )
}

/// Kit dialog for destructive actions: scrim, message and confirm/cancel.
fn confirm_overlays(s: &AppState, t: &tok::Theme) -> Vec<El> {
    let Some(dialog) = s.confirm_dialog.as_ref() else {
        return Vec::new();
    };
    let kit = rune_theme_opencode::kit(s.dark);

    let body = row()
        .w_full()
        .gap(tok::space::S2)
        .items_center()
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
                        super::state::ConfirmAction::DeleteDeployment { namespace, name } => {
                            st.dispatch(super::state::UiEvent::DeleteDeployment {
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
                        super::state::ConfirmAction::DeleteNamespace { name } => {
                            st.dispatch(super::state::UiEvent::DeleteNamespace { name });
                        }
                    }
                }
            }),
        )
        .child(
            button(&dialog.cancel_label, t).on_press(|st: &mut AppState| {
                st.confirm_dialog = None;
            }),
        );

    let mut layer = Vec::new();
    rune_kit::Dialog::new("confirm-dialog", dialog.title.clone())
        .open(true)
        .description(dialog.message.clone())
        .width(420.0)
        .fit()
        .on_close(|st: &mut AppState| st.confirm_dialog = None)
        .child(body)
        .build(kit, &mut layer);

    // The kit fades the dialog in; a confirm is an interruption, so the panel
    // also scales up from 96% on a spring with a little bounce. Only the layer
    // is scaled, not the scrim pushed before it, and the panel is centred, so
    // it grows about its own middle.
    if let Some(dialog_layer) = layer.pop() {
        layer.push(
            dialog_layer
                .transition(Transition::scale(0.96).combined(Transition::opacity()))
                .transition_motion(tok::motion::POP, tok::motion::POP_EXIT),
        );
    }
    layer
}

/// Transient results of cluster actions, stacked in the bottom-right corner.
fn toast_layer(s: &AppState) -> Option<El> {
    if s.toasts.is_empty() {
        return None;
    }
    let kit = rune_theme_opencode::kit(s.dark);
    let mut stack = col().w_full().gap(tok::space::S2);
    for toast in &s.toasts {
        let id = toast.id;
        let mut item = rune_kit::Toast::new(format!("toast-{id}"), toast.title.clone())
            .closable()
            .on_close(move |st: &mut AppState| st.dismiss_toast(id));
        if let Some(detail) = &toast.detail {
            item = item.description(detail.clone());
        }
        stack = stack.child(item.build(kit));
    }
    Some(
        el().pin(None, None, Some(20.0), Some(20.0))
            .w(340.0)
            .child(stack),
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
        // Each row carries a key (namespace/name), so a filter change or a
        // namespace switch mounts a new row instead of reusing the old one:
        // it rises a few points and fades in. Exits are instant, so a
        // shrinking list never draws ghost rows.
        body = body.child(
            row.transition(
                Transition::asymmetric(
                    Transition::offset(0.0, 4.0).combined(Transition::opacity()),
                    Transition::none(),
                )
                .springs(SpringPair::new(tok::motion::SNAP, tok::motion::SNAP_EXIT)),
            ),
        );
    }
    body
}
