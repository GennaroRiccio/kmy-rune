//! Deployment inventory with restart and replica scaling.

use rune::tok::{self, type_};
use rune::{El, FileDialogOptions, TextStyle, col, el, row, text, text_input};

use crate::kube_client::deployments::DeploymentDetail;
use crate::ui::components::{
    age, button, cell, cell_muted, empty, pill, section_title, table_header,
};
use crate::ui::state::{
    AppState, ConfirmAction, ConfirmDialogState, DeployDialogState, InspectorTab, UiEvent,
};
use crate::ui::theme;
use crate::ui::views::table_body;

use super::inspector;

pub fn view(s: &AppState, t: &tok::Theme) -> El {
    let inventory = inventory(s, t);
    match deployment_inspector(s, t) {
        Some(panel) => inspector::layout(s, t, inventory, panel),
        None => inventory,
    }
}

fn inventory(s: &AppState, t: &tok::Theme) -> El {
    const HEADERS: &[(&str, f32)] = &[
        ("Name", 220.0),
        ("Namespace", 110.0),
        ("Ready", 60.0),
        ("Available", 74.0),
        ("Image", 180.0),
        ("Age", 56.0),
        ("Actions", 200.0),
    ];
    let target_namespace = s
        .selected_namespace
        .clone()
        .unwrap_or_else(|| "default".to_string());

    let rows: Vec<El> = s
        .filtered_deployments()
        .map(|deployment| {
            let healthy =
                deployment.replicas == deployment.ready_replicas && deployment.replicas > 0;
            let namespace = deployment.namespace.clone();
            let name = deployment.name.clone();

            let restart_namespace = namespace.clone();
            let restart_name = name.clone();
            let delete_namespace = namespace.clone();
            let delete_name = name.clone();
            let up_namespace = namespace.clone();
            let up_name = name.clone();
            let down_namespace = namespace.clone();
            let down_name = name.clone();
            let replicas = deployment.replicas;
            let selected = s.deployment_inspector.as_ref().is_some_and(|inspector| {
                inspector.name == name && inspector.namespace == namespace
            });

            row()
                .w_full()
                .gap(tok::space::S3)
                .px(tok::space::S3)
                .py(6.0)
                .items_center()
                .fill(if selected { t.control_track } else { t.bg })
                .hover_fill(t.hover)
                .key(format!("{}/{}", deployment.namespace, deployment.name))
                .child(
                    cell(&deployment.name, HEADERS[0].1, t)
                        .key(format!("deployment:{}:{}", deployment.namespace, deployment.name))
                        .focusable(true)
                        .on_press(move |st: &mut AppState| st.open_deployment_detail(&namespace, &name)),
                )
                .child(cell_muted(&deployment.namespace, HEADERS[1].1, t))
                .child(el().w(HEADERS[2].1).child(pill(
                    &format!("{}/{}", deployment.ready_replicas, deployment.replicas),
                    theme::health(healthy),
                )))
                .child(cell_muted(
                    deployment.available_replicas.to_string(),
                    HEADERS[3].1,
                    t,
                ))
                .child(cell_muted(&deployment.image, HEADERS[4].1, t))
                .child(cell_muted(age(deployment.age_secs), HEADERS[5].1, t))
                .child(
                    row()
                        .w(HEADERS[6].1)
                        .gap(tok::space::S2)
                        .child(button("−", t).on_press(move |st: &mut AppState| {
                            st.dispatch(UiEvent::ScaleDeployment {
                                namespace: down_namespace.clone(),
                                name: down_name.clone(),
                                replicas: (replicas - 1).max(0),
                            });
                        }))
                        .child(button("+", t).on_press(move |st: &mut AppState| {
                            st.dispatch(UiEvent::ScaleDeployment {
                                namespace: up_namespace.clone(),
                                name: up_name.clone(),
                                replicas: replicas + 1,
                            });
                        }))
                        .child(button("Restart", t).on_press(move |st: &mut AppState| {
                            st.dispatch(UiEvent::RestartDeployment {
                                namespace: restart_namespace.clone(),
                                name: restart_name.clone(),
                            });
                        }))
                        .child(button("Delete", t).on_press(move |st: &mut AppState| {
                            let confirm_dialog = ConfirmDialogState {
                                title: "Delete deployment".to_string(),
                                message: format!(
                                    "Delete deployment \"{}\" in namespace \"{}\"? Its pods will be deleted.",
                                    delete_name, delete_namespace
                                ),
                                confirm_label: "Delete".to_string(),
                                cancel_label: "Cancel".to_string(),
                                action: ConfirmAction::DeleteDeployment {
                                    namespace: delete_namespace.clone(),
                                    name: delete_name.clone(),
                                },
                            };
                            st.confirm_dialog = Some(confirm_dialog);
                        })),
                )
        })
        .collect();

    let minimum_width = HEADERS.iter().map(|(_, width)| width).sum::<f32>()
        + (HEADERS.len() - 1) as f32 * tok::space::S3
        + 2.0 * tok::space::S3
        + 4.0;
    col()
        .w_full()
        .h_full()
        .min_h(0.0)
        .child(
            row()
                .w_full()
                .items_center()
                .gap(tok::space::S2)
                .padding(tok::space::S2)
                .child(text("Deployments").font(type_::TITLE).color(t.text))
                .child(el().grow(1.0))
                .child(button("Apply YAML", t).on_press(move |st: &mut AppState| {
                    st.deploy_dialog = Some(DeployDialogState::new(target_namespace.clone()));
                })),
        )
        .child(if rows.is_empty() {
            match s.selected_namespace.as_deref() {
                Some(ns) => empty(&format!("No deployments in namespace {ns}."), t),
                None => empty("No deployments visible with the current credentials.", t),
            }
        } else {
            col()
                .w_full()
                .grow(1.0)
                .min_w(0.0)
                .min_h(0.0)
                .scroll_x()
                .child(
                    col()
                        .w_full()
                        .h_full()
                        .min_w(minimum_width)
                        .min_h(0.0)
                        .child(table_header(HEADERS, t))
                        .child(table_body(rows)),
                )
        })
}

fn deployment_inspector(s: &AppState, t: &tok::Theme) -> Option<El> {
    let state = s.deployment_inspector.as_ref()?;
    let header = row()
        .w_full()
        .gap(tok::space::S2)
        .items_center()
        .flex_wrap()
        .child(section_title("Deployment inspector", t))
        .child(el().grow(1.0))
        .child(button("Refresh", t).on_press(AppState::reload_deployment_detail))
        .child(button("Close", t).on_press(|st: &mut AppState| st.deployment_inspector = None));
    use InspectorTab::*;
    let tabs = [
        (Describe, "Rollout"),
        (Events, "Events"),
        (Manifest, "Manifest"),
    ]
    .into_iter()
    .fold(
        row().w_full().flex_wrap().gap(tok::space::S2),
        |row, (tab, label)| {
            row.child(inspector::toggle(label, state.tab == tab, t).on_press(
                move |st: &mut AppState| {
                    if let Some(inspector) = &mut st.deployment_inspector {
                        inspector.tab = tab;
                    }
                },
            ))
        },
    );
    let body = match &state.detail {
        None => empty("Loading deployment details…", t),
        Some(Err(error)) => empty(&format!("Could not load deployment: {error}"), t),
        Some(Ok(detail)) => match state.tab {
            Describe => rollout(detail, t),
            Manifest => inspector::manifest(&detail.yaml, t),
            Events => inspector::events(
                s,
                &state.namespace,
                &format!("Deployment/{}", state.name),
                detail.uid.as_deref(),
                "No recent events for this deployment.",
                t,
            ),
        },
    };
    Some(
        col()
            .key("deployment-inspector")
            .h_full()
            .min_w(0.0)
            .min_h(0.0)
            .gap(tok::space::S2)
            .padding(tok::space::S3)
            .radius(tok::radius::SM)
            .fill(t.card)
            .border(1.0, t.card_border)
            .child(header)
            .child(text(&state.name).font(type_::TITLE).color(t.text).w_full())
            .child(
                text(&state.namespace)
                    .font(type_::LABEL)
                    .color(t.text_secondary)
                    .w_full(),
            )
            .child(tabs)
            .child(body),
    )
}

fn rollout(detail: &DeploymentDetail, t: &tok::Theme) -> El {
    let deployment = &detail.summary;
    let (label, color) = if detail.paused {
        ("Paused", theme::warn())
    } else if detail.waiting_for_controller {
        ("Waiting for controller", theme::info())
    } else if deployment.rollout_stalled() {
        ("Rollout stalled", theme::bad())
    } else if deployment.updated_replicas == deployment.replicas
        && deployment.available_replicas == deployment.replicas
        && detail.current_replicas == deployment.replicas
    {
        ("Rollout complete", theme::good())
    } else {
        ("Rollout in progress", theme::info())
    };
    let mut body = col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(tok::space::S2)
        .scroll(rune::ScrollSpec::default())
        .child(
            row()
                .w_full()
                .flex_wrap()
                .items_center()
                .gap(tok::space::S2)
                .child(pill(label, color))
                .child(
                    text(&deployment.strategy)
                        .font(type_::LABEL)
                        .color(t.text_secondary),
                ),
        )
        .child(
            text(format!(
                "{} desired · {} ready · {} updated · {} available",
                deployment.replicas,
                deployment.ready_replicas,
                deployment.updated_replicas,
                deployment.available_replicas
            ))
            .font(type_::BODY)
            .color(t.text)
            .w_full()
            .wrap(),
        )
        .child(section_title("Conditions", t));
    if deployment.conditions.is_empty() {
        body = body.child(empty("No conditions reported.", t));
    }
    for condition in &deployment.conditions {
        let mut item = col()
            .w_full()
            .gap(4.0)
            .padding(tok::space::S2)
            .radius(tok::radius::SM)
            .fill(t.control_track)
            .child(
                text(format!(
                    "{}: {}",
                    condition.condition_type, condition.status
                ))
                .font(type_::LABEL)
                .color(t.text)
                .w_full(),
            );
        for value in [condition.reason.as_deref(), condition.message.as_deref()]
            .into_iter()
            .flatten()
        {
            item = item.child(
                text(value)
                    .font(type_::BODY)
                    .color(t.text_secondary)
                    .w_full()
                    .wrap(),
            );
        }
        body = body.child(item);
    }
    body = body.child(section_title("Pods", t));
    match &detail.pods {
        Err(error) => body.child(empty(
            &format!("Could not list associated Pods: {error}"),
            t,
        )),
        Ok(pods) if pods.is_empty() => body.child(empty("No Pods owned by this deployment.", t)),
        Ok(pods) => pods.iter().fold(body, |body, pod| {
            let name = pod.name.clone();
            let namespace = pod.namespace.clone();
            body.child(
                row()
                    .w_full()
                    .flex_wrap()
                    .items_center()
                    .gap(tok::space::S2)
                    .child(button(&pod.name, t).on_press(move |st: &mut AppState| {
                        st.active_tab = crate::ui::state::NavTab::Pods;
                        st.open_pod_detail(&namespace, &name);
                    }))
                    .child(
                        text(format!("{:?} · {} ready", pod.status, pod.ready))
                            .font(type_::LABEL)
                            .color(t.text_secondary),
                    ),
            )
        }),
    }
}

/// Full-area YAML editor used to apply a manifest.
pub(crate) fn deploy_editor(s: &AppState, t: &tok::Theme) -> El {
    let Some(dialog) = s.deploy_dialog.as_ref() else {
        return col();
    };

    let namespace = dialog.target_namespace.clone();
    let heading = |title: String| text(title).font(type_::TITLE).color(t.text).w_full().wrap();
    if dialog.busy {
        return empty("Waiting for the Kubernetes API…", t);
    }
    if let Some(preview) = &dialog.preview {
        let multi = preview.resources.len() > 1;
        let has_changes = preview
            .resources
            .iter()
            .any(|resource| !resource.diff.is_empty());
        let mut diffs = col()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .scroll(rune::ScrollSpec::default());
        for (index, resource) in preview.resources.iter().enumerate() {
            if multi {
                if index > 0 {
                    diffs = diffs.child(el().w_full().h(tok::space::S2));
                }
                diffs = diffs.child(
                    text(format!(
                        "{} · {} {}/{}",
                        if resource.creating {
                            "Create"
                        } else {
                            "Update"
                        },
                        resource.kind,
                        resource.namespace,
                        resource.name
                    ))
                    .font(type_::LABEL)
                    .color(t.text)
                    .w_full()
                    .wrap(),
                );
            }
            if resource.diff.is_empty() {
                diffs = diffs.child(
                    text(if multi {
                        "No changes."
                    } else {
                        "No changes to apply."
                    })
                    .font(type_::LABEL)
                    .color(t.text_secondary),
                );
            } else {
                diffs = super::manifest::diff_lines(diffs, &resource.diff, t);
            }
        }
        let title = if let [resource] = preview.resources.as_slice() {
            format!(
                "Dry-run · {} {} {}/{}",
                if resource.creating {
                    "Create"
                } else {
                    "Update"
                },
                resource.kind,
                resource.namespace,
                resource.name
            )
        } else {
            format!(
                "Dry-run · {} resources in {namespace}",
                preview.resources.len()
            )
        };
        let mut actions = row().gap(tok::space::S2).flex_wrap();
        if has_changes {
            let label = if multi {
                format!("Confirm apply ({} resources)", preview.resources.len())
            } else {
                "Confirm apply".into()
            };
            actions = actions.child(button(&label, t).key("confirm-apply").on_press(
                |st: &mut AppState| {
                    if let Some(dialog) = &mut st.deploy_dialog
                        && let Some(preview) = dialog.preview.take()
                    {
                        dialog.busy = true;
                        st.dispatch(UiEvent::ApplyManifest(preview));
                    }
                },
            ));
        }
        return col()
            .w_full()
            .h_full()
            .min_h(0.0)
            .gap(tok::space::S3)
            .child(heading(title))
            .child(diffs)
            .child(
                actions
                    .child(button("Edit", t).on_press(|st: &mut AppState| {
                        if let Some(dialog) = &mut st.deploy_dialog {
                            dialog.preview = None;
                        }
                    }))
                    .child(cancel_editor(t)),
            );
    }
    let editor = text_input(&dialog.yaml_text, TextStyle::new(13.0, 400.0).mono())
        .key("deployment-yaml")
        .color(t.text)
        .decorations(super::manifest::yaml_spans(&dialog.yaml_text.text, t))
        .placeholder(
            "apiVersion: apps/v1\nkind: Deployment\nmetadata:\n  name: example\nspec: …",
            t.text_secondary,
        )
        .on_edit(|st: &mut AppState| {
            &mut st
                .deploy_dialog
                .as_mut()
                .expect("deploy dialog open while editor is built")
                .yaml_text
        });

    let mut view = col()
        .w_full()
        .h_full()
        .min_h(0.0)
        .gap(tok::space::S3)
        .child(
            text("Apply manifest")
                .font(type_::TITLE)
                .color(t.text)
                .padding(tok::space::S2),
        )
        .child(
            text(format!("Target namespace: {namespace}"))
                .font(type_::LABEL)
                .color(t.text_secondary),
        )
        .child(
            row()
                .w_full()
                .gap(tok::space::S2)
                .items_center()
                .flex_wrap()
                .child(
                    text_input(&dialog.manifest_path, TextStyle::new(13.0, 400.0))
                        .single_line()
                        .key("deploy-file-path")
                        .placeholder("/path/to/deployment.yaml", t.text_secondary)
                        .grow(1.0)
                        .min_w(260.0)
                        .px(tok::space::S2)
                        .py(5.0)
                        .radius(tok::radius::SM)
                        .fill(t.card)
                        .on_edit(|st: &mut AppState| {
                            &mut st
                                .deploy_dialog
                                .as_mut()
                                .expect("deploy dialog open while editor is built")
                                .manifest_path
                        }),
                )
                .child(
                    button("Choose file…", t)
                        .key("browse-deploy-file")
                        .on_press_tx(|_st: &mut AppState, tx| {
                            let options = FileDialogOptions {
                                title: "Select Deployment manifest".into(),
                                ..Default::default()
                            }
                            .filter("Kubernetes manifests", &["yaml", "yml", "json"]);
                            tx.open_file(options, |st: &mut AppState, result, _| {
                                let Some(dialog) = &mut st.deploy_dialog else {
                                    return;
                                };
                                match result {
                                    Ok(Some(path)) => {
                                        dialog.manifest_path =
                                            rune::TextEdit::new(path.to_string_lossy());
                                        dialog.load_manifest_file();
                                    }
                                    Ok(None) => {}
                                    Err(error) => {
                                        dialog.error =
                                            Some(format!("File picker unavailable: {error}"));
                                    }
                                }
                            });
                        }),
                )
                .child(button("Load file", t).key("load-deploy-file").on_press(
                    |st: &mut AppState| {
                        if let Some(dialog) = &mut st.deploy_dialog {
                            dialog.load_manifest_file();
                        }
                    },
                )),
        )
        .child(
            text(dialog.file_note.clone().unwrap_or_else(|| {
                "Load a YAML or JSON manifest from disk, or paste it below.".into()
            }))
            .font(type_::LABEL)
            .color(t.text_secondary),
        );

    if let Some(error) = &dialog.error {
        view = view.child(
            col()
                .w_full()
                .max_h(105.0)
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

    view.child(super::manifest::yaml_viewport(editor, t)).child(
        row()
            .w_full()
            .gap(tok::space::S3)
            .items_center()
            .flex_wrap()
            .child(
                button("Validate & dry-run", t)
                    .key("dry-run")
                    .on_press(|st: &mut AppState| {
                        let Some(dialog) = st.deploy_dialog.as_mut() else {
                            return;
                        };
                        if dialog.busy {
                            return;
                        }
                        dialog.busy = true;
                        dialog.error = None;
                        let namespace = dialog.target_namespace.clone();
                        let yaml = dialog.yaml_text.text.clone();
                        st.dispatch(UiEvent::PreviewManifest { namespace, yaml });
                    }),
            )
            .child(cancel_editor(t))
            .child(el().grow(1.0))
            .child(
                text("Review changes before applying.")
                    .font(type_::LABEL)
                    .color(t.text_secondary),
            ),
    )
}

fn cancel_editor(t: &tok::Theme) -> El {
    button("Cancel", t).on_press(|st: &mut AppState| {
        if st.deploy_dialog.as_ref().is_some_and(|d| !d.busy) {
            st.deploy_dialog = None;
        }
    })
}
