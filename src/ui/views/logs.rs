//! Live log tail for the selected pod.

use rune::tok::{self, type_};
use rune::{El, TextStyle, col, el, row, text, text_input};

use crate::kube_client::logs::LogLevel;
use crate::ui::components::{button, empty, pill};
use crate::ui::state::{AppState, FileDialogState, UiEvent};
use crate::ui::theme;

pub fn view(s: &AppState, t: &tok::Theme) -> El {
    let subject = s
        .selected_pod
        .clone()
        .unwrap_or_else(|| "no pod selected".to_string());

    let containers = s.log_pod_containers();
    let init_containers = s.log_pod_init_containers();
    let active = s
        .log_container
        .as_deref()
        .or_else(|| containers.first().map(|c| c.name.as_str()));

    let mut subject_text = text(subject.clone())
        .font(type_::LABEL)
        .color(t.text_secondary);
    if s.selected_pod.is_some() {
        // The other end of the shared element: the pod name arrives here from
        // its row in the Pods table.
        subject_text = subject_text
            .matched(format!("pod-{subject}"))
            .matched_motion(tok::motion::GLIDE);
    }

    let pause_label = if s.log_paused {
        if s.log_paused_lines.is_empty() {
            "Resume".to_string()
        } else {
            format!("Resume ({})", s.log_paused_lines.len())
        }
    } else {
        "Pause".to_string()
    };
    let mut actions = row()
        .w_full()
        .items_center()
        .gap(tok::space::S3)
        .child(text("Logs").font(type_::TITLE).color(t.text))
        .child(subject_text)
        .child(el().grow(1.0));
    if s.log_streaming || s.log_paused {
        actions = actions.child(
            button(&pause_label, t)
                .key("logs-pause")
                .on_press(|st: &mut AppState| st.toggle_log_pause()),
        );
    }
    actions = actions
        .child(
            button("Copy", t)
                .key("logs-copy")
                .on_press_tx(|st: &mut AppState, tx| {
                    let count = st.log_match_count();
                    if count == 0 {
                        st.push_toast(false, "No log lines to copy");
                        return;
                    }
                    let text = st.log_text();
                    tx.copy_then(text, move |st: &mut AppState, result, _| match result {
                        Ok(()) => st.push_toast(true, format!("Copied {count} log lines")),
                        Err(error) => st.push_toast(false, format!("Copy failed: {error}")),
                    });
                }),
        )
        .child(
            button("Export", t)
                .key("logs-export")
                .on_press(|st: &mut AppState| {
                    if st.log_export_open {
                        st.log_export_open = false;
                        st.log_export_error = None;
                    } else {
                        st.open_log_export();
                    }
                }),
        );
    actions = actions.child(if s.log_streaming {
        button("Stop", t)
            .key("logs-stop")
            .on_press(|st: &mut AppState| {
                st.dispatch(UiEvent::StopLogStream);
                st.log_streaming = false;
            })
    } else {
        button("Clear", t)
            .key("logs-clear")
            .on_press(|st: &mut AppState| st.clear_logs())
    });

    let mut controls = row()
        .w_full()
        .flex_wrap()
        .items_center()
        .gap(tok::space::S2);
    if !containers.is_empty() || !init_containers.is_empty() {
        controls = controls.child(
            text("container")
                .font(type_::SECTION)
                .color(t.text_secondary),
        );
        for container in containers {
            controls = controls.child(container_chip(container.name.clone(), None, active, t));
        }
        // Init containers are worth reading too: a failed init explains most
        // pods that never start.
        for container in init_containers {
            controls = controls.child(container_chip(
                container.name.clone(),
                Some("init"),
                active,
                t,
            ));
        }
    }

    // Previous-instance logs: after a crash the live stream is empty because
    // the instance that wrote those lines is already gone.
    let mut previous =
        button("previous", t).on_press(|st: &mut AppState| st.toggle_previous_logs());
    if s.log_previous {
        previous = previous.fill(t.control_track).border(1.0, theme::warn());
    }
    controls = controls.child(previous);

    // Reading a file needs a concrete container, so the button only appears
    // once one can be resolved from the selection.
    let file_target = s.selected_pod.as_ref().and_then(|subject| {
        let (namespace, pod) = subject.split_once('/')?;
        let container = active.or_else(|| containers.first().map(|c| c.name.as_str()))?;
        Some((
            namespace.to_string(),
            pod.to_string(),
            container.to_string(),
        ))
    });
    if let Some((namespace, pod, container)) = file_target {
        controls = controls.child(button("Read file", t).on_press(move |st: &mut AppState| {
            st.file_dialog = Some(FileDialogState::new(
                namespace.clone(),
                pod.clone(),
                container.clone(),
            ));
        }));
    }

    let search = text_input(&s.log_search_edit, TextStyle::new(13.0, 400.0))
        .key("logs-search")
        .single_line()
        .label("Filter logs")
        .placeholder("Filter logs…", t.text_secondary)
        .w(230.0)
        .px(tok::space::S2)
        .py(5.0)
        .radius(tok::radius::SM)
        .fill(t.control_track)
        .on_edit(|st: &mut AppState| &mut st.log_search_edit)
        .on_input_change(|st: &mut AppState, _tx| {
            st.log_search_query = st.log_search_edit.text.clone();
        });
    controls = controls.child(search);
    if !s.log_search_query.trim().is_empty() {
        controls = controls.child(
            text(format!(
                "{} / {} lines",
                s.log_match_count(),
                s.log_lines.len()
            ))
            .font(type_::LABEL)
            .color(t.text_secondary),
        );
    }
    if s.log_paused {
        let label = if s.log_paused_lines.is_empty() {
            "Paused".to_string()
        } else {
            format!("Paused · {} buffered", s.log_paused_lines.len())
        };
        controls = controls.child(pill(&label, theme::warn()));
    }

    let mut body = col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .padding(tok::space::S3)
        .radius(tok::radius::MD)
        .fill(t.card)
        .border(1.0, t.card_border)
        .scroll(rune::ScrollSpec::stick_bottom());

    if s.log_lines.is_empty() {
        let message = if s.log_paused && !s.log_paused_lines.is_empty() {
            format!(
                "Paused · {} lines buffered. Resume to show them.",
                s.log_paused_lines.len()
            )
        } else {
            "Open a pod from the Pods tab to follow its logs.".to_string()
        };
        body = body.child(empty(&message, t));
    } else if s.log_match_count() == 0 {
        body = body.child(empty(
            &format!("No log lines match “{}”.", s.log_search_query.trim()),
            t,
        ));
    } else {
        for line in s.visible_log_lines() {
            body = body.child(
                text(line.line.clone())
                    .font(type_::MONO_CAPTION)
                    .color(level_color(line.level, t)),
            );
        }
    }

    let mut view = col()
        .w_full()
        .h_full()
        .min_h(0.0)
        .gap(tok::space::S2)
        .child(actions)
        .child(controls);

    if s.log_export_open {
        let mut export_box = col()
            .w_full()
            .gap(tok::space::S2)
            .padding(tok::space::S3)
            .radius(tok::radius::MD)
            .fill(t.control_track)
            .child(
                row()
                    .w_full()
                    .flex_wrap()
                    .items_center()
                    .gap(tok::space::S2)
                    .child(text("Export logs").font(type_::SECTION).color(t.text))
                    .child(
                        text_input(&s.log_export_path, TextStyle::new(13.0, 400.0))
                            .single_line()
                            .label("Export path")
                            .placeholder("Path to a .log file", t.text_secondary)
                            .grow(1.0)
                            .min_w(260.0)
                            .px(tok::space::S2)
                            .py(5.0)
                            .radius(tok::radius::SM)
                            .fill(t.card)
                            .on_edit(|st: &mut AppState| &mut st.log_export_path),
                    )
                    .child(button("Save", t).key("logs-export-save").on_press(
                        |st: &mut AppState| {
                            st.save_log_export();
                        },
                    ))
                    .child(button("Cancel", t).key("logs-export-cancel").on_press(
                        |st: &mut AppState| {
                            st.log_export_open = false;
                            st.log_export_error = None;
                        },
                    )),
            );
        if let Some(error) = &s.log_export_error {
            export_box =
                export_box.child(text(error.clone()).font(type_::LABEL).color(theme::bad()));
        }
        view = view.child(export_box);
    }

    view.child(body)
}

/// One container selector chip; init containers get an `init:` prefix.
fn container_chip(name: String, kind: Option<&str>, active: Option<&str>, t: &tok::Theme) -> El {
    let label = match kind {
        Some(kind) => format!("{kind}: {name}"),
        None => name.clone(),
    };
    let is_active = active == Some(name.as_str());
    let mut chip = button(&label, t).on_press(move |st: &mut AppState| {
        st.follow_container(Some(name.clone()));
    });
    if is_active {
        chip = chip.fill(t.control_track).border(1.0, theme::info());
    }
    chip
}

fn level_color(level: LogLevel, t: &tok::Theme) -> rune::Color {
    match level {
        LogLevel::Error => theme::bad(),
        LogLevel::Warn => theme::warn(),
        LogLevel::Info => t.text,
        LogLevel::Debug | LogLevel::Trace | LogLevel::Unknown => t.text_secondary,
    }
}

/// Dialog that reads a file from the container's own filesystem.
///
/// Kubernetes does not expose container files, so this runs `cat` through the
/// exec API. Images without a shell cannot be inspected this way; the runtime
/// error is shown inline.
pub(crate) fn file_editor(s: &AppState, t: &tok::Theme) -> El {
    let Some(dialog) = &s.file_dialog else {
        return empty("No file dialog open.", t);
    };

    let header = row()
        .w_full()
        .items_center()
        .gap(tok::space::S3)
        .child(text("Read file").font(type_::TITLE).color(t.text))
        .child(
            text(format!(
                "{}/{} · {}",
                dialog.namespace, dialog.pod, dialog.container
            ))
            .font(type_::LABEL)
            .color(t.text_secondary),
        )
        .child(el().grow(1.0))
        .child(button("Close", t).on_press(|st: &mut AppState| st.file_dialog = None));

    let input = row()
        .w_full()
        .items_center()
        .gap(tok::space::S2)
        .child(
            text_input(&s.file_path_edit, TextStyle::new(13.0, 400.0))
                .single_line()
                .placeholder("/var/log/app.log", t.text_secondary)
                .w(420.0)
                .px(tok::space::S2)
                .py(5.0)
                .radius(tok::radius::SM)
                .fill(t.control_track)
                .on_edit(|st: &mut AppState| &mut st.file_path_edit),
        )
        .child(button("Read", t).on_press(|st: &mut AppState| {
            let Some(dialog) = st.file_dialog.as_mut() else {
                return;
            };
            let path = st.file_path_edit.text.trim().to_string();
            if path.is_empty() {
                dialog.error = Some("Enter a file path first.".to_string());
                return;
            }
            dialog.loading = true;
            dialog.error = None;
            let event = UiEvent::ReadContainerFile {
                namespace: dialog.namespace.clone(),
                pod: dialog.pod.clone(),
                container: dialog.container.clone(),
                path,
            };
            st.dispatch(event);
        }));

    let mut body = col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .padding(tok::space::S3)
        .radius(tok::radius::MD)
        .fill(t.card)
        .border(1.0, t.card_border)
        .scroll(rune::ScrollSpec::default());

    if let Some(error) = &dialog.error {
        body = body.child(
            text(error.clone())
                .font(type_::MONO_CAPTION)
                .color(theme::bad()),
        );
    } else if dialog.loading {
        body = body.child(text("Reading…").font(type_::BODY).color(t.text_secondary));
    } else if let Some(output) = &dialog.output {
        body = body.child(text(output.clone()).font(type_::MONO_CAPTION).color(t.text));
    } else {
        body = body.child(empty(
            "Enter the path of a file inside the container and press Read. The image needs a shell (sh).",
            t,
        ));
    }

    col()
        .w_full()
        .h_full()
        .min_h(0.0)
        .gap(tok::space::S2)
        .child(header)
        .child(input)
        .child(body)
}
