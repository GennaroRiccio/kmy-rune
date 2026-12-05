//! Live log tail for the selected pod.

use rune::tok::{self, type_};
use rune::{El, TextStyle, col, el, row, text, text_input};

use crate::kube_client::logs::LogLevel;
use crate::ui::components::{button, empty};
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

    let mut header = row()
        .w_full()
        .items_center()
        .gap(tok::space::S3)
        .child(text("Logs").font(type_::TITLE).color(t.text))
        .child(subject_text);

    if !containers.is_empty() || !init_containers.is_empty() {
        let mut picker = row().items_center().gap(tok::space::S2).child(
            text("container")
                .font(type_::SECTION)
                .color(t.text_secondary),
        );
        for container in containers {
            picker = picker.child(container_chip(container.name.clone(), None, active, t));
        }
        // Init containers are worth reading too: a failed init explains most
        // pods that never start.
        for container in init_containers {
            picker = picker.child(container_chip(
                container.name.clone(),
                Some("init"),
                active,
                t,
            ));
        }
        header = header.child(picker);
    }

    // Previous-instance logs: after a crash the live stream is empty because
    // the instance that wrote those lines is already gone.
    let mut previous =
        button("previous", t).on_press(|st: &mut AppState| st.toggle_previous_logs());
    if s.log_previous {
        previous = previous.fill(t.control_track).border(1.0, theme::warn());
    }
    header = header.child(previous);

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
        header = header.child(button("Read file", t).on_press(move |st: &mut AppState| {
            st.file_dialog = Some(FileDialogState::new(
                namespace.clone(),
                pod.clone(),
                container.clone(),
            ));
        }));
    }

    let header = header.child(el().grow(1.0)).child(if s.log_streaming {
        button("Stop", t).on_press(|st: &mut AppState| {
            st.dispatch(UiEvent::StopLogStream);
            st.log_streaming = false;
        })
    } else {
        button("Clear", t).on_press(|st: &mut AppState| st.log_lines.clear())
    });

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
        body = body.child(empty("Open a pod from the Pods tab to follow its logs.", t));
    } else {
        for line in &s.log_lines {
            body = body.child(
                text(line.line.clone())
                    .font(type_::MONO_CAPTION)
                    .color(level_color(line.level, t)),
            );
        }
    }

    col()
        .w_full()
        .h_full()
        .min_h(0.0)
        .gap(tok::space::S2)
        .child(header)
        .child(body)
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
