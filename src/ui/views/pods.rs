//! Pod inventory with log streaming and deletion.

use rune::tok::{self, type_};
use rune::{El, col, el, row, text};

use crate::kube_client::pods::{PodContainerDetail, PodDetail, PodPhase, PodSummary};
use crate::ui::components::{
    age, button, cell, cell_muted, detail_panel, empty, pill, section_title, table_header_with_gap,
};
use crate::ui::state::{AppState, ConfirmAction, ConfirmDialogState, NavTab};
use crate::ui::theme;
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
        name: 260.0,
        namespace: Some(150.0),
        status: 150.0,
        ready: 70.0,
        restarts: 70.0,
        node: 150.0,
        age: 70.0,
        actions: 200.0,
        gap: tok::space::S3,
    };

    const COMPACT: Self = Self {
        name: 175.0,
        namespace: None,
        status: 105.0,
        ready: 55.0,
        restarts: 65.0,
        node: 125.0,
        age: 50.0,
        actions: 190.0,
        gap: tok::space::S2,
    };
}

pub fn view(s: &AppState, t: &tok::Theme) -> El {
    let filtered: Vec<&PodSummary> = s.filtered_pods().collect();
    let total = s.pods.len();
    let shown = filtered.len();

    let mut view = col()
        .w_full()
        .h_full()
        .min_h(0.0)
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
        )
        .child(pod_table(
            filtered,
            true,
            true,
            "No pods visible with the current credentials.",
            t,
        ));

    if let Some(panel) = pod_detail_panel(s, t) {
        view = view.child(panel);
    }
    view
}

/// Render a scrollable table of pods, optionally including the namespace column.
///
/// The body is virtualised: a cluster with thousands of pods builds only the
/// rows the viewport shows.
/// `show_detail` adds the button that opens the describe/manifest panel;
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
                        move |_state: &AppState, index| {
                            pod_row_data(&build[index], &cols, show_detail, &theme)
                        },
                    ),
            )
    };

    col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .child(table_header_with_gap(&headers, cols.gap, t))
        .child(body)
}

/// Height of one pod row, used by the virtualised body.
const POD_ROW_HEIGHT: f32 = 29.0;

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

fn pod_row_data(item: &PodRowData, cols: &PodColumns, show_detail: bool, t: &tok::Theme) -> El {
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
        .py(6.0)
        .items_center()
        .hover_fill(t.hover)
        .child(
            // Shared element with the Logs header: pressing "Logs" makes the
            // pod name fly from this row into the log title.
            cell(&item.name, cols.name, t)
                .matched(format!("pod-{}/{}", item.namespace, item.name))
                .matched_motion(tok::motion::GLIDE),
        );

    if let Some(ns_w) = cols.namespace {
        line = line.child(cell_muted(&item.namespace, ns_w, t));
    }

    line.child(
        el().w(cols.status)
            .child(pill(item.status_label, item.status_color)),
    )
    .child(cell_muted(&item.ready, cols.ready, t))
    .child(cell_muted(&item.restarts, cols.restarts, t))
    .child(cell_muted(&item.node, cols.node, t))
    .child(cell_muted(age(item.age_secs), cols.age, t))
    .child(
        row()
            .w(cols.actions)
            .gap(tok::space::S2)
            .child(if show_detail {
                button("Detail", t).on_press(move |st: &mut AppState| {
                    st.open_pod_detail(&detail_namespace, &detail_name);
                })
            } else {
                el()
            })
            .child(button("Logs", t).on_press(move |st: &mut AppState| {
                st.selected_pod = Some(format!("{log_namespace}/{log_name}"));
                st.active_tab = NavTab::Logs;
                st.follow_container(container.clone());
            }))
            .child(button("Delete", t).on_press(move |st: &mut AppState| {
                st.confirm_dialog = Some(ConfirmDialogState {
                    title: "Delete pod".to_string(),
                    message: format!("{delete_namespace}/{delete_name}"),
                    confirm_label: "Delete".to_string(),
                    cancel_label: "Cancel".to_string(),
                    action: ConfirmAction::DeletePod {
                        namespace: delete_namespace.clone(),
                        name: delete_name.clone(),
                    },
                });
            })),
    )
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

/// The describe/manifest panel shown under the pod table.
fn pod_detail_panel(s: &AppState, t: &tok::Theme) -> Option<El> {
    let (namespace, name) = s.selected_pod_detail.as_ref()?;

    let mut header = row().w_full().items_center().gap(tok::space::S3).child(
        text(format!("{namespace}/{name}"))
            .font(type_::SECTION)
            .color(t.text),
    );

    if let Some(detail) = &s.pod_detail {
        let (label, color) = status(&detail.phase);
        header = header
            .child(pill(label, color))
            .child(cell_muted(age(detail.age_secs), 60.0, t));
    }

    header = header
        .child(el().grow(1.0))
        .child(
            toggle("Describe", !s.pod_detail_manifest, t)
                .on_press(|st: &mut AppState| st.pod_detail_manifest = false),
        )
        .child(
            toggle("Manifest", s.pod_detail_manifest, t)
                .on_press(|st: &mut AppState| st.pod_detail_manifest = true),
        )
        .child(button("Close", t).on_press(|st: &mut AppState| st.close_pod_detail()));

    let body = if s.pod_detail_loading && s.pod_detail.is_none() {
        el().grow(1.0)
            .min_h(0.0)
            .padding(tok::space::S3)
            .child(text("Loading…").font(type_::BODY).color(t.text_secondary))
    } else if let Some(detail) = &s.pod_detail {
        if s.pod_detail_manifest {
            manifest_view(detail, t)
        } else {
            describe_view(detail, t)
        }
    } else {
        el().grow(1.0).min_h(0.0)
    };

    Some(detail_panel(
        col()
            .w_full()
            .h(320.0)
            .gap(tok::space::S2)
            .padding(tok::space::S3)
            .radius(tok::radius::SM)
            .fill(t.card)
            .border(1.0, t.card_border)
            .child(header)
            .child(body),
    ))
}

/// A button that reads as selected while its view is the one on screen.
fn toggle(label: &str, active: bool, t: &tok::Theme) -> El {
    let toggle = button(label, t);
    if active {
        toggle.fill(t.control_track).border(1.0, t.text_secondary)
    } else {
        toggle
    }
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
            let mut line = row()
                .w_full()
                .gap(tok::space::S3)
                .items_center()
                .child(cell(&condition.condition_type, 150.0, t))
                .child(el().w(60.0).child(pill(&condition.status, color)));
            if let Some(reason) = &condition.reason {
                line = line.child(cell_muted(reason, 150.0, t));
            }
            if let Some(message) = &condition.message {
                line = line.child(
                    text(message.clone())
                        .font(type_::LABEL)
                        .color(t.text_secondary)
                        .grow(1.0)
                        .truncate(),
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
                .items_center()
                .gap(tok::space::S3)
                .child(text(container.name.clone()).font(type_::BODY).color(t.text))
                .child(pill(&container.state, ready))
                .child(cell_muted(
                    format!("{} restarts", container.restarts),
                    110.0,
                    t,
                ))
                .child(el().grow(1.0))
                .child(cell_muted(format!("{} env", container.env_count), 70.0, t)),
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

fn manifest_view(detail: &PodDetail, t: &tok::Theme) -> El {
    let mut code = col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(0.0)
        .scroll(rune::ScrollSpec::default())
        .padding(tok::space::S2)
        .radius(tok::radius::SM)
        .fill(t.control_track);

    for line in detail.yaml.lines() {
        // An empty text element collapses; a space keeps blank YAML lines.
        let line = if line.is_empty() { " " } else { line };
        code = code.child(
            text(line.to_string())
                .font(type_::MONO_CAPTION)
                .color(t.text),
        );
    }
    code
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
        .child(text(value).font(type_::BODY).color(t.text).grow(1.0))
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
        .child(text(value).font(type_::LABEL).color(t.text).grow(1.0))
}

fn join_map(map: &std::collections::BTreeMap<String, String>) -> String {
    map.iter()
        .map(|(key, value)| format!("{key}={value}"))
        .collect::<Vec<_>>()
        .join("  ·  ")
}
