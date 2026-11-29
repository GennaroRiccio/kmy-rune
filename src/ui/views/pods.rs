//! Pod inventory with log streaming and deletion.

use rune::tok::{self, type_};
use rune::{El, col, el, row, text};

use crate::kube_client::pods::PodPhase;
use crate::ui::components::{age, button, cell, cell_muted, empty, pill, table_header};
use crate::ui::state::{AppState, ConfirmAction, ConfirmDialogState, NavTab, UiEvent};
use crate::ui::theme;
use crate::ui::views::table_body;

pub fn view(s: &AppState, t: &tok::Theme) -> El {
    let rows: Vec<El> = s
        .filtered_pods()
        .map(|pod| {
            let (label, color) = status(&pod.status);
            let namespace = pod.namespace.clone();
            let name = pod.name.clone();
            let log_namespace = namespace.clone();
            let log_name = name.clone();
            let delete_namespace = namespace.clone();
            let delete_name = name.clone();

            row()
                .w_full()
                .gap(tok::space::S3)
                .px(tok::space::S3)
                .py(6.0)
                .items_center()
                .hover_fill(t.hover)
                .child(cell(&pod.name, 280.0, t))
                .child(cell_muted(&pod.namespace, 150.0, t))
                .child(el().w(150.0).child(pill(label, color)))
                .child(cell_muted(&pod.ready, 70.0, t))
                .child(cell_muted(
                    pod.restarts.to_string(),
                    // Restarting pods deserve attention; colour is not available
                    // on a plain cell, so the count stays plain and the pill carries it.
                    70.0,
                    t,
                ))
                .child(cell_muted(
                    pod.node
                        .clone()
                        .unwrap_or_else(|| "<unscheduled>".to_string()),
                    170.0,
                    t,
                ))
                .child(cell_muted(age(pod.age_secs), 70.0, t))
                .child(
                    row()
                        .w(170.0)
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
        })
        .collect();

    let total = s.pods.len();
    let shown = rows.len();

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
        .child(table_header(
            &[
                ("Name", 280.0),
                ("Namespace", 150.0),
                ("Status", 150.0),
                ("Ready", 70.0),
                ("Restarts", 70.0),
                ("Node", 170.0),
                ("Age", 70.0),
                ("", 170.0),
            ],
            t,
        ))
        .child(if rows.is_empty() {
            empty("No pods visible with the current credentials.", t)
        } else {
            table_body(rows)
        })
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
