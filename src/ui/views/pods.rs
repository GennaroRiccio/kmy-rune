//! Pod inventory with log streaming and deletion.

use rune::tok::{self, type_};
use rune::{El, col, el, row, text};

use crate::kube_client::pods::{PodPhase, PodSummary};
use crate::ui::components::{age, button, cell, cell_muted, empty, pill, table_header_with_gap};
use crate::ui::state::{AppState, ConfirmAction, ConfirmDialogState, NavTab, UiEvent};
use crate::ui::theme;
use crate::ui::views::table_body;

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
        name: 280.0,
        namespace: Some(150.0),
        status: 150.0,
        ready: 70.0,
        restarts: 70.0,
        node: 170.0,
        age: 70.0,
        actions: 170.0,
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
        actions: 145.0,
        gap: tok::space::S2,
    };
}

pub fn view(s: &AppState, t: &tok::Theme) -> El {
    let filtered: Vec<&PodSummary> = s.filtered_pods().collect();
    let total = s.pods.len();
    let shown = filtered.len();

    col()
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
            "No pods visible with the current credentials.",
            t,
        ))
}

/// Render a scrollable table of pods, optionally including the namespace column.
pub(crate) fn pod_table(
    pods: Vec<&PodSummary>,
    show_namespace: bool,
    empty_message: &str,
    t: &tok::Theme,
) -> El {
    let cols = if show_namespace {
        PodColumns::FULL
    } else {
        PodColumns::COMPACT
    };

    let rows: Vec<El> = pods.into_iter().map(|pod| pod_row(pod, &cols, t)).collect();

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

    col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .child(table_header_with_gap(&headers, cols.gap, t))
        .child(if rows.is_empty() {
            empty(empty_message, t)
        } else {
            table_body(rows)
        })
}

fn pod_row(pod: &PodSummary, cols: &PodColumns, t: &tok::Theme) -> El {
    let (label, color) = status(&pod.status);
    let namespace = pod.namespace.clone();
    let name = pod.name.clone();
    let log_namespace = namespace.clone();
    let log_name = name.clone();
    let delete_namespace = namespace;
    let delete_name = name;

    let mut r = row()
        .w_full()
        .gap(cols.gap)
        .px(tok::space::S3)
        .py(6.0)
        .items_center()
        .hover_fill(t.hover)
        .child(cell(&pod.name, cols.name, t));

    if let Some(ns_w) = cols.namespace {
        r = r.child(cell_muted(&pod.namespace, ns_w, t));
    }

    r.child(el().w(cols.status).child(pill(label, color)))
        .child(cell_muted(&pod.ready, cols.ready, t))
        .child(cell_muted(
            pod.restarts.to_string(),
            // Restarting pods deserve attention; colour is not available
            // on a plain cell, so the count stays plain and the pill carries it.
            cols.restarts,
            t,
        ))
        .child(cell_muted(
            pod.node
                .clone()
                .unwrap_or_else(|| "<unscheduled>".to_string()),
            cols.node,
            t,
        ))
        .child(cell_muted(age(pod.age_secs), cols.age, t))
        .child(
            row()
                .w(cols.actions)
                .gap(tok::space::S2)
                .child(button("Logs", t).on_press(move |st: &mut AppState| {
                    st.log_lines.clear();
                    st.log_streaming = true;
                    st.selected_pod = Some(format!("{log_namespace}/{log_name}"));
                    st.active_tab = NavTab::Logs;
                    st.dispatch(UiEvent::StreamLogs {
                        namespace: log_namespace.clone(),
                        pod: log_name.clone(),
                        container: None,
                    });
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
