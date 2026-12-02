//! View modules and the root layout.

pub mod alerts;
pub mod app_logs;
pub mod deployments;
pub mod events;
pub mod logs;
pub mod metrics;
pub mod namespaces;
pub mod nodes;
pub mod overview;
pub mod pods;
pub mod services;
pub mod volumes;

use rune::tok::{self, type_};
use rune::{Cx, El, TextStyle, col, el, row, text, text_input};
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

    if let Some(bar) = confirm_bar(s, &t) {
        root = root.child(bar);
    }
    if s.ns_menu_open {
        root = root.child(ns_menu(s, &t));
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
        .pin(None, Some(52.0), Some(100.0), None)
        .w(260.0)
        .max_h(380.0)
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
        .placeholder("Search pods & events…", t.text_secondary)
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
        bar = bar.trailing(pill("Refreshing…", super::theme::info()));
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
    // Full-area dialogs take over the content pane while open.
    let view = if s.file_dialog.is_some() {
        logs::file_editor(s, t)
    } else if s.deploy_dialog.is_some() {
        deployments::deploy_editor(s, t)
    } else {
        match s.active_tab {
            NavTab::Overview => overview::view(s, t),
            NavTab::Nodes => nodes::view(s, t),
            NavTab::Namespaces => namespaces::view(s, t),
            NavTab::Pods => pods::view(s, t),
            NavTab::Deployments => deployments::view(s, t),
            NavTab::Services => services::view(s, t),
            NavTab::Volumes => volumes::view(s, t),
            NavTab::Metrics => metrics::view(s, t),
            NavTab::Logs => logs::view(s, t),
            NavTab::AppLogs => app_logs::view(s, t),
            NavTab::Events => events::view(s, t),
            NavTab::Alerts => alerts::view(s, t),
        }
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
