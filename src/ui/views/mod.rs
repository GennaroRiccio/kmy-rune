//! View modules and the root layout.

pub mod alerts;
pub mod app_logs;
pub mod calico;
pub mod cilium;
pub(crate) mod connections;
pub mod deployments;
pub mod endpoints;
pub mod events;
pub mod gateways;
pub mod http_routes;
pub mod ingress;
mod inspector;
pub mod logs;
mod manifest;
pub mod metrics;
pub mod namespaces;
pub mod network_policies;
pub mod nodes;
pub mod overview;
pub mod pods;
pub mod resources;
pub mod services;
pub mod volumes;

use rune::tok::{self, type_};
use rune::{
    Cx, El, LoopSpec, SpringPair, TextStyle, Transition, Vec2, col, el, row, text, text_input,
};
use rune_kit::{Sidebar, SidebarRow, SidebarSection};

use super::components::{button, pill};
use super::state::{AppState, NavTab};
use super::theme;

/// Root view: top bar, sidebar, and the active tab.
pub fn root_view(s: &AppState, _cx: &mut Cx<AppState>) -> El {
    let t = theme::theme(s.dark);
    if let Some(target) = &s.switching_to {
        return col().w_full().h_full().fill(t.bg).center().child(
            text(format!("Connecting to {target}…"))
                .font(type_::SECTION)
                .color(t.text),
        );
    }

    let mut root = col()
        .w_full()
        .h_full()
        .on_layout(|st: &mut AppState, [_, _, width, _]| st.window_width = width)
        .on_key_preview(super::state::global_key)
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

    for overlay in pods::action_menu(s)
        .into_iter()
        .chain(confirm_overlays(s, &t))
        .chain(delete_preview_overlays(s, &t))
    {
        root = root.child(overlay);
    }
    if s.ns_menu_open {
        root = root.child(ns_menu(s, &t));
    }
    if s.context_menu {
        let mut list = col()
            .w_full()
            .max_h(320.0)
            .scroll(rune::ScrollSpec::default())
            .gap(2.0);
        for context in &s.kube.contexts {
            let active = Some(context) == s.kube.context.as_ref();
            let name = context.clone();
            let mut item = row()
                .key(format!("context:{name}"))
                .w_full()
                .items_center()
                .padding(tok::space::S2)
                .gap(tok::space::S2)
                .radius(tok::radius::SM)
                .hover_fill(t.hover)
                .focusable(true)
                .child(
                    text(context.clone())
                        .grow(1.0)
                        .min_w(0.0)
                        .font(type_::BODY)
                        .color(t.text),
                )
                .on_press(move |st: &mut AppState| st.switch_context(&name));
            if active {
                item = item
                    .fill(t.control_track)
                    .child(pill("Active", theme::info()));
            }
            list = list.child(item);
        }
        let mut layer = Vec::new();
        rune_kit::Dialog::new("context-menu", "Kubernetes context")
            .open(true)
            .width(460.0_f32.min(s.window_width - 32.0).max(240.0))
            .fit()
            .description(format!(
                "Current API: {} · Switching affects this window only.",
                s.kube.server
            ))
            .on_close(|st: &mut AppState| st.context_menu = false)
            .child(list)
            .child(button("Cancel", &t).on_press(|st: &mut AppState| st.context_menu = false))
            .build(rune_theme_opencode::kit(s.dark), &mut layer);
        for overlay in layer {
            root = root.child(overlay);
        }
    }
    if s.palette_open {
        root = root.child(palette(s, &t));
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
        .pin(
            Some(s.ns_menu_anchor.0),
            Some(s.ns_menu_anchor.1),
            None,
            None,
        )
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
    let mut bar = row()
        .w_full()
        .flex_wrap()
        .items_center()
        .gap(tok::space::S2)
        .padding(tok::space::S2)
        .child(
            text(&s.app_title)
                .font(type_::SECTION)
                .color(t.text)
                .truncate(),
        )
        .child(if let Some(context) = &s.kube.context {
            row()
                .key("context-picker")
                .items_center()
                .gap(6.0)
                .max_w(260.0)
                .px(10.0)
                .py(5.0)
                .radius(tok::radius::SM)
                .fill(t.control_track)
                .hover_fill(t.hover)
                .focusable(true)
                .label("Switch Kubernetes context")
                .child(
                    text(context.clone())
                        .shrink()
                        .min_w(0.0)
                        .truncate()
                        .font(type_::LABEL)
                        .color(t.text),
                )
                .child(text("▾").color(t.text_secondary))
                .on_press(|st: &mut AppState| {
                    if st.deploy_dialog.is_some()
                        || st.manifest_editor.is_some()
                        || st.delete_preview.is_some()
                        || st.file_dialog.is_some()
                        || st.ns_create_open
                    {
                        st.push_toast(
                            false,
                            "Close the open editor or form before switching context",
                        );
                        return;
                    }
                    st.ns_menu_open = false;
                    st.pod_menu = None;
                    st.context_menu = true;
                })
        } else {
            text(format!("API: {}", s.kube.server))
                .font(type_::LABEL)
                .color(t.text_secondary)
                .max_w(240.0)
                .truncate()
        });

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
    bar = bar.child(search);

    // Namespace picker: toggles an overlay listing every available namespace.
    let ns_label = format!("ns: {} ▾", s.selected_namespace.as_deref().unwrap_or("all"));
    bar = bar.child(
        button(&ns_label, t)
            .max_w(220.0)
            .key("namespace-picker")
            .on_press_tx(|st: &mut AppState, tx| {
                st.pod_menu = None;
                st.ns_menu_open = !st.ns_menu_open;
                tx.read_layout("namespace-picker", |st: &mut AppState, rect, _| {
                    if let Some([x, y, _, h]) = rect {
                        st.ns_menu_anchor =
                            (x.min((st.window_width - 268.0).max(0.0)), y + h + 4.0);
                    }
                });
            }),
    );

    if s.loading {
        // A slow pulse, so a refresh that takes a moment reads as work in
        // progress instead of a frozen screen. Loops keep running across
        // poll-driven commits, unlike transitions.
        bar = bar.child(
            pill("Refreshing…", super::theme::info())
                .looping(LoopSpec::opacity(1.2, 0.0, 0.55, 1.0)),
        );
    } else if let Some(last) = s.last_refresh {
        let label = if s.refresh_failed {
            "Partial refresh"
        } else {
            "Updated"
        };
        bar = bar.child(pill(
            &format!(
                "{label} {}",
                last.with_timezone(&chrono::Local).format("%H:%M:%S")
            ),
            if s.refresh_failed {
                theme::warn()
            } else {
                theme::good()
            },
        ));
    } else {
        bar = bar.child(pill("Waiting for data", theme::info()));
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
                .max_w(260.0)
                .truncate(),
        );
    }

    // Theme toggle: shows the palette it switches to.
    let theme_label = if s.dark { "☀ Light" } else { "☾ Dark" };
    bar = bar.child(button(theme_label, t).on_press(|st: &mut AppState| st.toggle_theme()));

    bar.child(button("Refresh", t).on_press(|st: &mut AppState| {
        st.error_message = None;
        st.ns_menu_open = false;
        st.dispatch(super::state::UiEvent::RefreshAll);
    }))
}

pub(super) fn sidebar_width(s: &AppState) -> f32 {
    if s.sidebar_collapsed || s.window_width < 820.0 {
        56.0
    } else {
        190.0
    }
}

fn sidebar(s: &AppState, t: &tok::Theme) -> El {
    let kit = rune_theme_opencode::kit(s.dark);
    use NavTab::*;
    let width = sidebar_width(s);
    let compact = width < 100.0;
    let mut nav = Sidebar::new().label("Navigation").inset(5.0);
    let groups: &[(&str, &[(NavTab, &str)])] = &[
        (
            "Cluster",
            &[(Overview, "◉"), (Nodes, "▤"), (Namespaces, "▱")],
        ),
        (
            "Workloads",
            &[
                (Pods, "⬡"),
                (Deployments, "▣"),
                (StatefulSets, "▤"),
                (DaemonSets, "▥"),
                (Jobs, "✓"),
                (CronJobs, "◷"),
                (Volumes, "▰"),
            ],
        ),
        ("Configuration", &[(ConfigMaps, "⌸"), (Secrets, "⚿")]),
        (
            "Networking",
            &[
                (Connections, "⇆"),
                (Services, "↔"),
                (Ingresses, "⇥"),
                (Endpoints, "⋯"),
                (NetworkPolicies, "◇"),
                (Calico, "◈"),
                (Cilium, "◎"),
                (Gateways, "⇄"),
                (HttpRoutes, "↳"),
            ],
        ),
        (
            "Observability",
            &[
                (Metrics, "▥"),
                (Events, "⚡"),
                (Alerts, "△"),
                (Logs, "≡"),
                (AppLogs, "⌘"),
            ],
        ),
    ];
    for (group, tabs) in groups {
        let mut section = SidebarSection::new(if compact { "" } else { group }).key(*group);
        for &(tab, icon) in *tabs {
            if (tab.needs_gateway_api() && !s.gateway_api)
                || (tab.needs_calico() && s.calico.is_none())
                || (tab.needs_cilium() && s.cilium.is_none())
            {
                continue;
            }
            let label = if compact {
                icon.to_owned()
            } else {
                format!("{icon}  {}", tab.label())
            };
            section = section.row(
                SidebarRow::new(label)
                    .selected(s.active_tab == tab)
                    .on_select(move |st: &mut AppState, _tx: &mut rune::Tx| {
                        st.active_tab = tab;
                        st.ns_menu_open = false;
                        st.pod_menu = None;
                    })
                    .build(kit)
                    .key(tab.label())
                    .label(tab.label()),
            );
        }
        nav = nav.section(section);
    }
    let mut sidebar = col().w(width).h_full().min_h(0.0).fill(t.card);
    if s.window_width >= 820.0 {
        sidebar = sidebar.child(
            button(if compact { "»" } else { "« Collapse" }, t)
                .label(if compact {
                    "Expand navigation"
                } else {
                    "Collapse navigation"
                })
                .on_press(|st: &mut AppState| st.sidebar_collapsed = !st.sidebar_collapsed),
        );
    }
    sidebar.child(col().grow(1.0).min_w(0.0).min_h(0.0).child(nav.build(kit)))
}

fn content(s: &AppState, t: &tok::Theme) -> El {
    // Full-area dialogs take over the content pane while open. The key tells
    // the diff that a different screen arrived, so the presence transition
    // below fades the old one out instead of morphing one table into another.
    let (key, view) = if s.file_dialog.is_some() {
        ("file-editor", logs::file_editor(s, t))
    } else if let Some(editor) = &s.manifest_editor {
        ("manifest-editor", manifest::view(editor, t))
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
                NavTab::StatefulSets => resources::stateful_sets(s, t),
                NavTab::DaemonSets => resources::daemon_sets(s, t),
                NavTab::Jobs => resources::jobs(s, t),
                NavTab::CronJobs => resources::cron_jobs(s, t),
                NavTab::Services => services::view(s, t),
                NavTab::Ingresses => ingress::view(s, t),
                NavTab::Endpoints => endpoints::view(s, t),
                NavTab::NetworkPolicies => network_policies::view(s, t),
                NavTab::Calico => calico::view(s, t),
                NavTab::Cilium => cilium::view(s, t),
                NavTab::Volumes => volumes::view(s, t),
                NavTab::Metrics => metrics::view(s, t),
                NavTab::Connections => connections::view(s, t),
                NavTab::ConfigMaps => resources::config_maps(s, t),
                NavTab::Secrets => resources::secrets(s, t),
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

/// Ctrl+K command palette: jump to any visible tab or run a global action.
/// Typing goes to the autofocused field; navigation keys are previewed by
/// [`super::state::global_key`] before the field sees them.
fn palette(s: &AppState, t: &tok::Theme) -> El {
    let entries = s.palette_entries();
    let selected = if entries.is_empty() {
        0
    } else {
        s.palette_index.min(entries.len() - 1)
    };
    let query = text_input(&s.palette_query, TextStyle::new(14.0, 400.0))
        .key("palette-query")
        .on_key_preview(super::state::global_key)
        .single_line()
        .label("Command palette")
        .placeholder("Type a tab or action…", t.text_secondary)
        .autofocus()
        .w_full()
        .px(tok::space::S3)
        .py(8.0)
        .radius(tok::radius::SM)
        .fill(t.control_track)
        .on_edit(|st: &mut AppState| &mut st.palette_query)
        .on_input_change(|st: &mut AppState, _tx| st.palette_index = 0);
    let mut list = col()
        .w_full()
        .gap(2.0)
        .max_h(340.0)
        .scroll(rune::ScrollSpec::default());
    if entries.is_empty() {
        list = list.child(
            el().padding(tok::space::S3).child(
                text("No matching commands.")
                    .font(type_::BODY)
                    .color(t.text_secondary),
            ),
        );
    }
    for (index, entry) in entries.iter().enumerate() {
        let mut item = row()
            .key(format!("palette-entry-{index}"))
            .w_full()
            .items_center()
            .gap(tok::space::S3)
            .px(tok::space::S3)
            .py(7.0)
            .radius(tok::radius::SM)
            .focusable(true)
            .hover_fill(t.hover)
            .on_press(move |st: &mut AppState| {
                st.palette_index = index;
                st.run_palette();
            })
            .child(
                text(entry.label.clone())
                    .grow(1.0)
                    .min_w(0.0)
                    .font(type_::BODY)
                    .color(t.text)
                    .truncate(),
            )
            .child(
                text(entry.hint.clone())
                    .font(type_::LABEL)
                    .color(t.text_secondary),
            );
        if index == selected {
            item = item.fill(t.control_track);
        }
        list = list.child(item);
    }
    let mut layer = Vec::new();
    rune_kit::Dialog::new("command-palette", "Command palette")
        .open(true)
        .width(560.0_f32.min(s.window_width - 32.0).max(280.0))
        .fit()
        .description("Ctrl+K to open · ↑↓ to select · Enter to run · Esc to close")
        .on_close(|st: &mut AppState| st.close_palette())
        .child(query)
        .child(list)
        .build(rune_theme_opencode::kit(s.dark), &mut layer);
    let mut overlay = col().w_full().h_full();
    for element in layer {
        overlay = overlay.child(element);
    }
    overlay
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
            button(&dialog.confirm_label, t)
                .key("confirm-action")
                .on_press(|st: &mut AppState| {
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
                            super::state::ConfirmAction::DeleteResource {
                                kind,
                                namespace,
                                name,
                            } => {
                                st.dispatch(super::state::UiEvent::DeleteResource {
                                    kind,
                                    namespace,
                                    name,
                                });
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

/// Kit dialog reviewing a Calico or Cilium delete dry-run before the real delete.
fn delete_preview_overlays(s: &AppState, t: &tok::Theme) -> Vec<El> {
    let Some(state) = s.delete_preview.as_ref() else {
        return Vec::new();
    };
    let kit = rune_theme_opencode::kit(s.dark);
    let reference =
        crate::kube_client::manifest::resource_ref(state.kind, &state.namespace, &state.name);
    let mut body = col().w_full().gap(tok::space::S2);

    if state.loading {
        body = body.child(text("Running delete dry-run…").color(t.text_secondary));
        body = body.child(
            row()
                .w_full()
                .gap(tok::space::S2)
                .items_center()
                .child(el().grow(1.0))
                .child(button("Cancel", t).key("cancel-delete-preview").on_press(
                    |st: &mut AppState| {
                        st.delete_preview = None;
                    },
                )),
        );
    } else if let Some(error) = &state.error {
        body = body.child(
            text(error.clone())
                .color(theme::bad())
                .w_full()
                .wrap_anywhere(),
        );
        body = body.child(
            row()
                .w_full()
                .items_center()
                .gap(tok::space::S2)
                .child(el().grow(1.0))
                .child(button("Close", t).key("cancel-delete-preview").on_press(
                    |st: &mut AppState| {
                        st.delete_preview = None;
                    },
                )),
        );
    } else if let Some(preview) = &state.preview {
        body = body.child(
            col()
                .w_full()
                .gap(tok::space::S1)
                .key("delete-impact-summary")
                .children(preview.impact.iter().map(|line| {
                    text(line.clone())
                        .font(type_::LABEL)
                        .color(t.text_secondary)
                        .w_full()
                        .wrap_anywhere()
                })),
        );
        if !preview.warnings.is_empty() {
            let mut warnings = col()
                .w_full()
                .gap(tok::space::S1)
                .padding(tok::space::S3)
                .radius(tok::radius::SM)
                .fill(t.card)
                .border(1.0, theme::warn())
                .key("delete-risk-warnings")
                .child(
                    text("Risk warnings")
                        .font(type_::SECTION)
                        .color(theme::warn()),
                );
            for warning in &preview.warnings {
                warnings = warnings.child(
                    text(warning.clone())
                        .font(type_::LABEL)
                        .color(t.text)
                        .w_full()
                        .wrap_anywhere(),
                );
            }
            body = body.child(warnings);
        }
        let mut removed = String::new();
        for line in preview.yaml.lines() {
            removed.push('-');
            removed.push_str(line);
            removed.push('\n');
        }
        let removed_view = manifest::diff_lines(
            col()
                .w_full()
                .max_h(260.0)
                .padding(tok::space::S2)
                .radius(tok::radius::SM)
                .fill(t.control_track)
                .scroll(rune::ScrollSpec::default()),
            &removed,
            t,
        );
        body = body.child(removed_view);
        body = body.child(
            row()
                .w_full()
                .gap(tok::space::S2)
                .items_center()
                .child(el().grow(1.0))
                .child(
                    button("Confirm delete", t)
                        .key("confirm-delete-preview")
                        .on_press(|st: &mut AppState| {
                            if let Some(dialog) = st.delete_preview.take()
                                && let Some(preview) = dialog.preview
                            {
                                st.dispatch(super::state::UiEvent::DeleteResource {
                                    kind: preview.kind,
                                    namespace: preview.namespace,
                                    name: preview.name,
                                });
                            }
                        }),
                )
                .child(button("Cancel", t).key("cancel-delete-preview").on_press(
                    |st: &mut AppState| {
                        st.delete_preview = None;
                    },
                )),
        );
    }

    let mut layer = Vec::new();
    rune_kit::Dialog::new(
        "delete-preview-dialog",
        format!("Review delete {} {reference}", state.kind.label()),
    )
    .open(true)
    .description(
        "Server-side dry-run completed. Review the impact and removed object before confirming.",
    )
    .width(760.0)
    .fit()
    .on_close(|st: &mut AppState| {
        st.delete_preview = None;
    })
    .child(body)
    .build(kit, &mut layer);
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
