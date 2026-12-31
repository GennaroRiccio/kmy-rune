use crate::{
    kube_client::manifest::{EditableKind, resource_ref},
    ui::{
        components::{button, empty},
        state::{AppState, ManifestEditorState, UiEvent},
        theme,
    },
};
use rune::{
    El, TextStyle, col, row, text, text_input,
    tok::{self, type_},
};

pub(super) fn edit_button(kind: EditableKind, ns: &str, name: &str, t: &tok::Theme) -> El {
    let (ns, name) = (ns.to_owned(), name.to_owned());
    button("Edit manifest", t)
        .key(format!(
            "edit-{}:{}",
            kind.label(),
            resource_ref(kind, &ns, &name)
        ))
        .on_press(move |st: &mut AppState| st.edit_manifest(kind, &ns, &name))
}

pub(super) fn delete_button(kind: EditableKind, ns: &str, name: &str, t: &tok::Theme) -> El {
    let (ns, name) = (ns.to_owned(), name.to_owned());
    button("Delete", t)
        .key(format!(
            "delete-{}:{}",
            kind.label(),
            resource_ref(kind, &ns, &name)
        ))
        .on_press(move |st: &mut AppState| st.confirm_delete_resource(kind, &ns, &name))
}

pub(super) fn create_button(kind: EditableKind, ns: &str, t: &tok::Theme) -> El {
    let ns = ns.to_owned();
    button(&format!("Create {}", kind.label()), t)
        .key(format!("create-{}", kind.label()))
        .on_press(move |st: &mut AppState| st.create_manifest(kind, &ns))
}

pub(super) fn panel(kind: EditableKind, ns: &str, name: &str, yaml: &str, t: &tok::Theme) -> El {
    col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(tok::space::S2)
        .child(edit_button(kind, ns, name, t))
        .child(super::inspector::manifest(yaml, t))
}

pub(super) fn yaml_viewport(input: El, t: &tok::Theme) -> El {
    col()
        .key("yaml-viewport")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .radius(tok::radius::SM)
        .fill(t.control_track)
        .scroll(rune::ScrollSpec {
            stick_bottom: false,
        })
        .child(input.w_full().grow(1.0).padding(tok::space::S3))
}

pub(super) fn view(editor: &ManifestEditorState, t: &tok::Theme) -> El {
    let (stage, target) = if editor.creating {
        (
            if editor.preview.is_some() {
                "Dry-run create"
            } else {
                "Create manifest"
            },
            if editor.kind.is_namespaced() {
                format!("{} · namespace {}", editor.kind.label(), editor.namespace)
            } else {
                format!("{} · cluster-scoped", editor.kind.label())
            },
        )
    } else {
        (
            if editor.preview.is_some() {
                "Dry-run"
            } else {
                "Edit manifest"
            },
            format!(
                "{} {}",
                editor.kind.label(),
                resource_ref(editor.kind, &editor.namespace, &editor.name)
            ),
        )
    };
    let mut view = col()
        .w_full()
        .h_full()
        .min_h(0.0)
        .gap(tok::space::S3)
        .child(
            text(format!("{stage} · {target}"))
                .font(type_::TITLE)
                .color(t.text)
                .w_full()
                .wrap_anywhere(),
        );
    if editor.busy {
        return view.child(empty("Waiting for the Kubernetes API…", t));
    }
    let mut actions = row().w_full().gap(tok::space::S2).flex_wrap();
    if let Some(error) = &editor.error {
        view = view.child(
            col()
                .w_full()
                .max_h(120.0)
                .scroll(rune::ScrollSpec::default())
                .child(
                    text(error.clone())
                        .font(type_::LABEL)
                        .color(theme::bad())
                        .w_full()
                        .wrap_anywhere(),
                ),
        );
    }
    if editor.loading {
        view = view.child(empty("Loading live manifest…", t));
    } else if !editor.creating && editor.original.is_none() {
        actions = actions.child(button("Retry", t).on_press(|st: &mut AppState| {
            if let Some(e) = st.manifest_editor.take() {
                st.edit_manifest(e.kind, &e.namespace, &e.name);
            }
        }));
    } else if let Some(preview) = &editor.preview {
        if !preview.impact.is_empty() {
            let mut summary = col().w_full().gap(tok::space::S1).key("impact-summary");
            for line in &preview.impact {
                summary = summary.child(
                    text(line.clone())
                        .font(type_::LABEL)
                        .color(t.text_secondary)
                        .w_full()
                        .wrap_anywhere(),
                );
            }
            view = view.child(summary);
        }
        if !preview.warnings.is_empty() {
            let mut warnings = col()
                .w_full()
                .gap(tok::space::S1)
                .padding(tok::space::S3)
                .radius(tok::radius::SM)
                .fill(t.card)
                .border(1.0, theme::warn())
                .key("risk-warnings")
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
            view = view.child(warnings);
        }
        if preview.diff.is_empty() {
            view = view.child(empty("No changes.", t));
        } else {
            view = view.child(diff_view(&preview.diff, t));
            if preview.warnings.is_empty() || editor.acknowledged {
                actions = actions.child(button("Confirm apply", t).key("confirm-apply").on_press(
                    |st: &mut AppState| {
                        if let Some(e) = &mut st.manifest_editor
                            && let Some(preview) = e.preview.take()
                        {
                            e.busy = true;
                            let request = e.request;
                            st.dispatch(UiEvent::ApplyManifestEdit { request, preview });
                        }
                    },
                ));
            }
        }
        if !preview.warnings.is_empty() && !editor.acknowledged {
            actions = actions.child(
                button("I understand the risks", t)
                    .key("ack-risk")
                    .on_press(|st: &mut AppState| {
                        if let Some(e) = &mut st.manifest_editor {
                            e.acknowledged = true;
                        }
                    }),
            );
        }
        actions = actions.child(button("Edit", t).on_press(|st: &mut AppState| {
            if let Some(e) = &mut st.manifest_editor {
                e.preview = None;
                e.acknowledged = false;
            }
        }));
    } else {
        view = view.child(yaml_viewport(
            text_input(&editor.yaml_text, TextStyle::new(13.0, 400.0).mono())
                .key("manifest-yaml")
                .color(t.text)
                .decorations(yaml_spans(&editor.yaml_text.text, t))
                .on_edit(|st: &mut AppState| {
                    &mut st
                        .manifest_editor
                        .as_mut()
                        .expect("manifest editor open")
                        .yaml_text
                })
                .on_submit(|st: &mut AppState, _| {
                    if let Some(e) = &mut st.manifest_editor {
                        e.yaml_text.insert("\n");
                    }
                }),
            t,
        ));
        actions = actions.child(button("Validate & dry-run", t).key("dry-run").on_press(
            |st: &mut AppState| {
                if st.manifest_editor.as_ref().is_none_or(|editor| editor.busy) {
                    return;
                }
                if !st.validate_manifest_editor_input() {
                    return;
                }
                if let Some(e) = &mut st.manifest_editor {
                    if e.creating {
                        e.busy = true;
                        e.error = None;
                        let event = UiEvent::PreviewManifestCreate {
                            request: e.request,
                            kind: e.kind,
                            namespace: e.namespace.clone(),
                            yaml: e.yaml_text.text.clone(),
                        };
                        st.dispatch(event);
                    } else if let Some(original) = e.original.clone() {
                        e.busy = true;
                        e.error = None;
                        let event = UiEvent::PreviewManifestEdit {
                            request: e.request,
                            kind: e.kind,
                            namespace: e.namespace.clone(),
                            name: e.name.clone(),
                            original,
                            yaml: e.yaml_text.text.clone(),
                        };
                        st.dispatch(event);
                    }
                }
            },
        ));
    }
    view.child(
        actions.child(
            button("Cancel", t)
                .key("cancel-manifest")
                .on_press(|st: &mut AppState| {
                    if st.manifest_editor.as_ref().is_some_and(|e| !e.busy) {
                        st.manifest_editor = None;
                    }
                }),
        ),
    )
}

pub(super) fn diff_view(changes: &str, t: &tok::Theme) -> El {
    diff_lines(
        col()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .scroll(rune::ScrollSpec::default()),
        changes,
        t,
    )
}

pub(super) fn diff_lines(mut diff: El, changes: &str, t: &tok::Theme) -> El {
    for line in changes.lines() {
        let color = match line.as_bytes().first() {
            Some(b'+') => theme::good(),
            Some(b'-') => theme::bad(),
            Some(b'@') => theme::info(),
            _ => t.text_secondary,
        };
        diff = diff.child(
            text(line)
                .font(type_::MONO_CAPTION)
                .color(color)
                .w_full()
                .wrap_anywhere(),
        );
    }
    diff
}

pub(super) fn yaml_spans(yaml: &str, t: &tok::Theme) -> Vec<rune::Span> {
    let mut spans = Vec::new();
    let mut offset = 0;
    for raw in yaml.split_inclusive('\n') {
        let line = raw.trim_end();
        let mut value = line.trim_start();
        if let Some(rest) = value.strip_prefix("- ") {
            value = rest.trim_start();
        }
        let end = offset + line.len();
        if !value.starts_with('#')
            && let Some((key, rest)) = value.split_once(':')
            && !key.is_empty()
            && (rest.is_empty() || rest.starts_with(char::is_whitespace))
        {
            let start = end - value.len();
            spans.push(rune::Span::new(start, start + key.len()).color(theme::info()));
            value = rest.trim_start();
        }
        if !value.is_empty() {
            let color = if value.starts_with('#') {
                t.text_secondary
            } else if matches!(value, "true" | "false" | "null") || value.parse::<f64>().is_ok() {
                theme::warn()
            } else {
                theme::good()
            };
            spans.push(rune::Span::new(end - value.len(), end).color(color));
        }
        offset += raw.len();
    }
    spans
}
