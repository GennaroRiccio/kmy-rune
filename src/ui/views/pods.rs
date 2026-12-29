//! Pod inventory with log streaming and deletion.

use rune::tok::{self, type_};
use rune::{El, col, el, row, text};
use rune_kit::{Menu, MenuItem};

use crate::kube_client::pods::{PodContainerDetail, PodDetail, PodPhase, PodSummary};
use crate::ui::components::{
    age, button, cell, cell_muted, empty, pill, section_title, table_header_with_gap,
};
use crate::ui::state::{AppState, ConfirmAction, ConfirmDialogState, InspectorTab, NavTab};
use crate::ui::theme;

use super::inspector;
#[derive(Clone, Copy)]
struct PodColumns {
    name: f32,
    namespace: Option<f32>,
    status: f32,
    ready: f32,
    restarts: f32,
    node: f32,
    age: f32,
    actions: f32,
    gap: f32,
}

impl PodColumns {
    const FULL: Self = Self {
        name: 190.0,
        namespace: Some(100.0),
        status: 98.0,
        ready: 62.0,
        restarts: 55.0,
        node: 100.0,
        age: 56.0,
        actions: 95.0,
        gap: tok::space::S2,
    };

    const COMPACT: Self = Self {
        name: 175.0,
        namespace: None,
        status: 105.0,
        ready: 55.0,
        restarts: 65.0,
        node: 125.0,
        age: 50.0,
        actions: 95.0,
        gap: tok::space::S2,
    };
}

pub fn view(s: &AppState, t: &tok::Theme) -> El {
    let inventory = pod_inventory(s, t);
    match pod_detail_panel(s, t) {
        Some(panel) => inspector::layout(s, t, inventory, panel),
        None => inventory,
    }
}

fn pod_inventory(s: &AppState, t: &tok::Theme) -> El {
    let filtered: Vec<&PodSummary> = s.filtered_pods().collect();
    let total = s.pods.len();
    let shown = filtered.len();

    let status = &s.pod_list_status;
    let error = status.error_message("pods");
    let empty_message = if !status.loaded {
        "Loading pods…"
    } else if total == 0 {
        "No pods in the cluster."
    } else {
        "No pods match the namespace or search."
    };
    let mut view = col()
        .w_full()
        .h_full()
        .min_h(0.0)
        .min_w(0.0)
        .gap(tok::space::S2)
        .child(
            row()
                .w_full()
                .items_center()
                .gap(tok::space::S3)
                .child(text("Pods").font(type_::TITLE).color(t.text))
                .child(
                    text(format!("{shown} of {total}"))
                        .font(type_::LABEL)
                        .color(t.text_secondary),
                )
                .child(el().grow(1.0)),
        );
    if let Some(error) = error {
        if filtered.is_empty() {
            return view.child(empty(&error, t));
        }
        if status.loaded {
            view = view.child(pill("Stale · showing the last pod list", theme::warn()));
        }
        view = view.child(
            text(error)
                .font(type_::LABEL)
                .color(t.text_secondary)
                .truncate(),
        );
    }
    view.child(pod_table(filtered, true, true, empty_message, t))
}

/// Render a scrollable table of pods, optionally including the namespace column.
///
/// The body is virtualised: a cluster with thousands of pods builds only the
/// rows the viewport shows.
/// `show_detail` makes the row open the inspector;
/// the Pods tab owns that panel, so embedded tables turn it off.
pub(crate) fn pod_table(
    pods: Vec<&PodSummary>,
    show_namespace: bool,
    show_detail: bool,
    empty_message: &str,
    t: &tok::Theme,
) -> El {
    let cols = if show_namespace {
        PodColumns::FULL
    } else {
        PodColumns::COMPACT
    };
    let rows: Vec<PodRowData> = pods.into_iter().map(PodRowData::from).collect();
    let count = rows.len();
    let rows = std::sync::Arc::new(rows);

    let mut headers: Vec<(&str, f32)> = vec![("Name", cols.name)];
    if let Some(ns_w) = cols.namespace {
        headers.push(("Namespace", ns_w));
    }
    headers.extend_from_slice(&[
        ("Status", cols.status),
        ("Ready", cols.ready),
        ("Restarts", cols.restarts),
        ("Node", cols.node),
        ("Age", cols.age),
        ("", cols.actions),
    ]);

    // The row builder is `'static`; the theme is Copy, so capture a copy.
    let theme = *t;

    let body = if count == 0 {
        empty(empty_message, t)
    } else {
        let keys = std::sync::Arc::clone(&rows);
        let build = std::sync::Arc::clone(&rows);
        col()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .scroll(rune::ScrollSpec::default())
            .child(
                col()
                    .key("pod-rows")
                    .growth(rune::GrowthSpec::default())
                    .virtual_rows(
                        count,
                        POD_ROW_HEIGHT,
                        move |_state: &AppState, index| {
                            let row = &keys[index];
                            format!("{}/{}", row.namespace, row.name).into()
                        },
                        move |state: &AppState, index| {
                            pod_row_data(&build[index], &cols, show_detail, state, &theme)
                        },
                    ),
            )
    };

    let min_table_width = headers.iter().map(|(_, width)| width).sum::<f32>()
        + (headers.len() - 1) as f32 * cols.gap
        + 2.0 * tok::space::S3
        + 4.0;
    col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .min_w(0.0)
        .scroll_x()
        .child(
            col()
                .w_full()
                .min_w(min_table_width)
                .h_full()
                .min_h(0.0)
                .child(table_header_with_gap(&headers, cols.gap, t))
                .child(body),
        )
}

/// Height of one pod row, used by the virtualised body.
const POD_ROW_HEIGHT: f32 = 34.0;

/// Everything a pod row shows, copied out of the summary so the virtualised
/// row builder never borrows app state.
#[derive(Clone)]
struct PodRowData {
    name: String,
    namespace: String,
    status_label: &'static str,
    status_color: rune::Color,
    ready: String,
    restarts: String,
    node: String,
    age_secs: i64,
    container: Option<String>,
}

impl From<&PodSummary> for PodRowData {
    fn from(pod: &PodSummary) -> Self {
        let (status_label, status_color) = status(&pod.status);
        Self {
            name: pod.name.clone(),
            namespace: pod.namespace.clone(),
            status_label,
            status_color,
            ready: pod.ready.to_string(),
            restarts: pod.restarts.to_string(),
            node: pod
                .node
                .clone()
                .unwrap_or_else(|| "<unscheduled>".to_string()),
            age_secs: pod.age_secs,
            container: pod.containers.first().map(|c| c.name.clone()),
        }
    }
}

fn pod_row_data(
    item: &PodRowData,
    cols: &PodColumns,
    show_detail: bool,
    s: &AppState,
    t: &tok::Theme,
) -> El {
    let detail_namespace = item.namespace.clone();
    let detail_name = item.name.clone();
    let log_namespace = item.namespace.clone();
    let log_name = item.name.clone();
    let container = item.container.clone();
    let delete_namespace = item.namespace.clone();
    let delete_name = item.name.clone();

    let mut line = row()
        .w_full()
        .gap(cols.gap)
        .px(tok::space::S3)
        .h(POD_ROW_HEIGHT)
        .items_center()
        .hover_fill(t.hover)
        .child(
            // Shared element with the Logs header: pressing "Logs" makes the
            // pod name fly from this row into the log title.
            cell(&item.name, cols.name, t)
                .key(format!("pod-name:{}:{}", item.namespace, item.name))
                .matched(format!("pod-{}/{}", item.namespace, item.name))
                .matched_motion(tok::motion::GLIDE),
        );
    if show_detail {
        if s.selected_pod_detail
            .as_ref()
            .is_some_and(|(ns, name)| ns == &item.namespace && name == &item.name)
        {
            line = line.fill(t.control_track);
        }
        line = line
            .focusable(true)
            .label(format!("Inspect {}", item.name))
            .on_press(move |st: &mut AppState| st.open_pod_detail(&detail_namespace, &detail_name));
    }

    if let Some(ns_w) = cols.namespace {
        line = line.child(cell_muted(&item.namespace, ns_w, t));
    }

    line.child(
        el().w(cols.status)
            .child(pill(item.status_label, item.status_color)),
    )
    .child(readiness(&item.ready, cols.ready, t))
    .child(cell_muted(&item.restarts, cols.restarts, t))
    .child(cell_muted(&item.node, cols.node, t))
    .child(cell_muted(age(item.age_secs), cols.age, t))
    .child(
        row()
            .w(cols.actions)
            .gap(tok::space::S2)
            .child(button("Logs", t).on_press(move |st: &mut AppState| {
                st.selected_pod = Some(format!("{log_namespace}/{log_name}"));
                st.active_tab = NavTab::Logs;
                st.follow_container(container.clone());
            }))
            .child({
                let key = format!("pod-actions:{}:{}", item.namespace, item.name);
                button("⋯", t)
                    .key(&key)
                    .label(format!("Actions for {}", item.name))
                    .on_press_tx(move |st: &mut AppState, tx| {
                        st.ns_menu_open = false;
                        let namespace = delete_namespace.clone();
                        let name = delete_name.clone();
                        tx.read_layout(key.clone(), move |st: &mut AppState, rect, _| {
                            if let Some([x, y, _, h]) = rect {
                                st.pod_menu = Some((namespace, name, x, y + h));
                            }
                        });
                    })
            }),
    )
}

fn readiness(value: &str, width: f32, t: &tok::Theme) -> El {
    let fraction = value
        .split_once('/')
        .and_then(|(ready, total)| {
            Some(ready.parse::<u32>().ok()? as f32 / total.parse::<u32>().ok()?.max(1) as f32)
        })
        .unwrap_or(0.0)
        .clamp(0.0, 1.0);
    let track = width - 10.0;
    col()
        .w(width)
        .gap(2.0)
        .child(text(value).font(type_::LABEL).color(t.text_secondary))
        .child(
            el().size(track, 3.0)
                .radius(1.5)
                .fill(t.control_track)
                .child(
                    el().size(track * fraction, 3.0)
                        .radius(1.5)
                        .fill(if fraction == 1.0 {
                            theme::good()
                        } else {
                            theme::warn()
                        }),
                ),
        )
}

pub(super) fn action_menu(s: &AppState) -> Vec<El> {
    let Some((namespace, name, x, y)) = s.pod_menu.clone() else {
        return Vec::new();
    };
    let mut layer = Vec::new();
    Menu::new("pod-actions-menu")
        .label("Pod actions")
        .at(x, y)
        .open(true)
        .item(
            MenuItem::new("Delete pod…").on_select(move |st: &mut AppState| {
                st.pod_menu = None;
                st.confirm_dialog = Some(ConfirmDialogState {
                    title: "Delete pod".to_string(),
                    message: format!("{namespace}/{name}"),
                    confirm_label: "Delete".to_string(),
                    cancel_label: "Cancel".to_string(),
                    action: ConfirmAction::DeletePod {
                        namespace: namespace.clone(),
                        name: name.clone(),
                    },
                });
            }),
        )
        .on_close(|st: &mut AppState| st.pod_menu = None)
        .build(rune_theme_opencode::kit(s.dark), &mut layer);
    layer
}

fn status(status: &PodPhase) -> (&'static str, rune::Color) {
    match status {
        PodPhase::Running | PodPhase::Succeeded | PodPhase::Completed => ("Running", theme::good()),
        PodPhase::Pending | PodPhase::Terminating | PodPhase::Unknown => ("Pending", theme::warn()),
        PodPhase::Failed | PodPhase::Error => ("Failed", theme::bad()),
        PodPhase::CrashLoopBackOff => ("CrashLoop", theme::bad()),
        PodPhase::ImagePullBackOff => ("ImagePull", theme::bad()),
        PodPhase::Other(_) => ("Other", theme::warn()),
    }
}

/// A split-pane inspector on wide windows and a dedicated page on narrow ones.
fn pod_detail_panel(s: &AppState, t: &tok::Theme) -> Option<El> {
    let (namespace, name) = s.selected_pod_detail.as_ref()?;

    let mut header = row()
        .w_full()
        .items_center()
        .gap(tok::space::S3)
        .child(text("Pod inspector").font(type_::SECTION).color(t.text));

    if let Some(detail) = &s.pod_detail {
        let (label, color) = status(&detail.phase);
        header = header
            .child(pill(label, color))
            .child(cell_muted(age(detail.age_secs), 60.0, t));
    }

    header = header
        .child(el().grow(1.0))
        .child(button("Close", t).on_press(|st: &mut AppState| st.close_pod_detail()));

    use InspectorTab::*;
    let tabs = [
        (Describe, "Describe"),
        (Manifest, "Manifest"),
        (Events, "Events"),
    ]
    .into_iter()
    .fold(
        row().w_full().flex_wrap().gap(tok::space::S2),
        |row, (tab, label)| {
            row.child(
                inspector::toggle(label, s.pod_inspector_tab == tab, t)
                    .on_press(move |st: &mut AppState| st.pod_inspector_tab = tab),
            )
        },
    );
    let body = if s.pod_detail_loading {
        empty("Loading pod details…", t)
    } else if let Some(error) = &s.pod_detail_error {
        let namespace = namespace.clone();
        let name = name.clone();
        col()
            .w_full()
            .gap(tok::space::S2)
            .child(
                text(error)
                    .font(type_::BODY)
                    .color(t.text_secondary)
                    .w_full(),
            )
            .child(
                button("Retry", t)
                    .on_press(move |st: &mut AppState| st.open_pod_detail(&namespace, &name)),
            )
    } else if let Some(detail) = &s.pod_detail {
        match s.pod_inspector_tab {
            Describe => describe_view(detail, t),
            Manifest => super::manifest::panel(
                crate::kube_client::manifest::EditableKind::Pod,
                namespace,
                name,
                &detail.yaml,
                t,
            ),
            Events => inspector::events(
                s,
                &detail.namespace,
                &format!("Pod/{}", detail.name),
                (!detail.uid.is_empty()).then_some(detail.uid.as_str()),
                "No recent events for this pod.",
                t,
            ),
        }
    } else {
        el().grow(1.0).min_h(0.0)
    };

    Some(
        col()
            .key("pod-inspector")
            .h_full()
            .min_h(0.0)
            .min_w(0.0)
            .gap(tok::space::S2)
            .padding(tok::space::S3)
            .radius(tok::radius::SM)
            .fill(t.card)
            .border(1.0, t.card_border)
            .child(header)
            .child(text(name).font(type_::TITLE).color(t.text).w_full())
            .child(
                text(namespace)
                    .font(type_::LABEL)
                    .color(t.text_secondary)
                    .w_full(),
            )
            .child(
                tabs.child(button("Terminal & ports", t).on_press(|st: &mut AppState| {
                    super::connections::select_pod(st);
                })),
            )
            .child(body),
    )
}

fn describe_view(detail: &PodDetail, t: &tok::Theme) -> El {
    let mut body = col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(tok::space::S2)
        .scroll(rune::ScrollSpec::default());

    body = body.child(section_title("Status", t));
    for (label, value) in [
        ("Node", detail.node.clone()),
        ("Pod IP", detail.pod_ip.clone()),
        ("Host IP", detail.host_ip.clone()),
        ("QoS class", detail.qos_class.clone()),
        ("Service account", detail.service_account.clone()),
        ("Priority class", detail.priority_class.clone()),
        ("Owner", detail.owner.clone()),
        ("Started", detail.start_time.clone()),
        ("UID", Some(detail.uid.clone())),
    ] {
        if let Some(value) = value {
            body = body.child(kv(label, value, t));
        }
    }

    if !detail.conditions.is_empty() {
        body = body.child(section_title("Conditions", t));
        for condition in &detail.conditions {
            let color = match condition.status.as_str() {
                "True" => theme::good(),
                "False" => theme::bad(),
                _ => theme::warn(),
            };
            let mut line = col().w_full().gap(tok::space::S1).child(
                row()
                    .w_full()
                    .flex_wrap()
                    .items_center()
                    .gap(tok::space::S2)
                    .child(
                        text(&condition.condition_type)
                            .font(type_::BODY)
                            .color(t.text),
                    )
                    .child(pill(&condition.status, color)),
            );
            if let Some(reason) = &condition.reason {
                line = line.child(
                    text(reason)
                        .font(type_::LABEL)
                        .color(t.text_secondary)
                        .w_full(),
                );
            }
            if let Some(message) = &condition.message {
                line = line.child(
                    text(message.clone())
                        .font(type_::LABEL)
                        .color(t.text_secondary)
                        .w_full(),
                );
            }
            body = body.child(line);
        }
    }

    body = body.child(section_title("Containers", t));
    for container in &detail.containers {
        body = body.child(container_block(container, t));
    }

    if !detail.init_containers.is_empty() {
        body = body.child(section_title("Init containers", t));
        for container in &detail.init_containers {
            body = body.child(container_block(container, t));
        }
    }

    if !detail.volumes.is_empty() {
        body = body.child(section_title("Volumes", t));
        for volume in &detail.volumes {
            body = body.child(text(volume.clone()).font(type_::BODY).color(t.text));
        }
    }

    if !detail.labels.is_empty() {
        body = body.child(section_title("Labels", t)).child(detail_line(
            "",
            join_map(&detail.labels),
            t,
        ));
    }

    if !detail.annotations.is_empty() {
        body = body
            .child(section_title("Annotations", t))
            .child(detail_line("", join_map(&detail.annotations), t));
    }

    body
}

fn container_block(container: &PodContainerDetail, t: &tok::Theme) -> El {
    let ready = if container.ready {
        theme::good()
    } else {
        theme::warn()
    };

    let mut block = col()
        .w_full()
        .gap(2.0)
        .padding(tok::space::S2)
        .radius(tok::radius::SM)
        .fill(t.control_track)
        .child(
            row()
                .w_full()
                .flex_wrap()
                .items_center()
                .gap(tok::space::S2)
                .child(text(container.name.clone()).font(type_::BODY).color(t.text))
                .child(pill(&container.state, ready))
                .child(
                    text(format!(
                        "{} restarts · {} env",
                        container.restarts, container.env_count
                    ))
                    .font(type_::LABEL)
                    .color(t.text_secondary),
                ),
        )
        .child(
            text(container.image.clone())
                .font(type_::MONO_CAPTION)
                .color(t.text_secondary),
        );

    if !container.ports.is_empty() {
        block = block.child(detail_line("Ports", container.ports.join(", "), t));
    }
    if let Some(command) = &container.command {
        block = block.child(detail_line("Command", command.clone(), t));
    }
    if let Some(requests) = &container.requests {
        block = block.child(detail_line("Requests", requests.clone(), t));
    }
    if let Some(limits) = &container.limits {
        block = block.child(detail_line("Limits", limits.clone(), t));
    }
    if !container.mounts.is_empty() {
        block = block.child(detail_line("Mounts", container.mounts.join(", "), t));
    }
    block
}

/// "label  value" on one line, the value allowed to wrap.
fn kv(label: &str, value: String, t: &tok::Theme) -> El {
    row()
        .w_full()
        .gap(tok::space::S2)
        .child(
            text(label.to_string())
                .font(type_::LABEL)
                .color(t.text_secondary)
                .w(120.0),
        )
        .child(
            text(value)
                .font(type_::BODY)
                .color(t.text)
                .grow(1.0)
                .min_w(0.0)
                .wrap(),
        )
}

/// Same as kv but inside a container block, where labels are narrower.
fn detail_line(label: &str, value: String, t: &tok::Theme) -> El {
    row()
        .w_full()
        .gap(tok::space::S2)
        .child(
            text(label.to_string())
                .font(type_::LABEL)
                .color(t.text_secondary)
                .w(80.0),
        )
        .child(
            text(value)
                .font(type_::LABEL)
                .color(t.text)
                .grow(1.0)
                .min_w(0.0)
                .wrap(),
        )
}

fn join_map(map: &std::collections::BTreeMap<String, String>) -> String {
    map.iter()
        .map(|(key, value)| format!("{key}={value}"))
        .collect::<Vec<_>>()
        .join("  ·  ")
}
