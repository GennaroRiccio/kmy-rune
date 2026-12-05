//! Deployment inventory with restart and replica scaling.

use rune::tok::{self, type_};
use rune::{El, TextStyle, col, el, row, text, text_input};

use crate::ui::components::{age, button, cell, cell_muted, empty, pill, table_header};
use crate::ui::state::{AppState, ConfirmAction, ConfirmDialogState, DeployDialogState, UiEvent};
use crate::ui::theme;
use crate::ui::views::table_body;

pub fn view(s: &AppState, t: &tok::Theme) -> El {
    let target_namespace = s
        .selected_namespace
        .clone()
        .or_else(|| s.available_namespaces.first().cloned())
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

            row()
                .w_full()
                .gap(tok::space::S3)
                .px(tok::space::S3)
                .py(6.0)
                .items_center()
                .hover_fill(t.hover)
                .key(format!("{}/{}", deployment.namespace, deployment.name))
                .child(cell(&deployment.name, 250.0, t))
                .child(cell_muted(&deployment.namespace, 140.0, t))
                .child(el().w(90.0).child(pill(
                    &format!("{}/{}", deployment.ready_replicas, deployment.replicas),
                    theme::health(healthy),
                )))
                .child(cell_muted(
                    deployment.available_replicas.to_string(),
                    90.0,
                    t,
                ))
                .child(cell_muted(&deployment.image, 260.0, t))
                .child(cell_muted(age(deployment.age_secs), 70.0, t))
                .child(
                    row()
                        .w(200.0)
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
        .child(table_header(
            &[
                ("Name", 250.0),
                ("Namespace", 140.0),
                ("Ready", 90.0),
                ("Available", 90.0),
                ("Image", 260.0),
                ("Age", 70.0),
                ("", 200.0),
            ],
            t,
        ))
        .child(if rows.is_empty() {
            match s.selected_namespace.as_deref() {
                Some(ns) => empty(&format!("No deployments in namespace {ns}."), t),
                None => empty("No deployments visible with the current credentials.", t),
            }
        } else {
            table_body(rows)
        })
}

/// Full-area YAML editor used to apply a manifest.
pub(crate) fn deploy_editor(s: &AppState, t: &tok::Theme) -> El {
    let Some(dialog) = s.deploy_dialog.as_ref() else {
        return col();
    };

    let namespace = dialog.target_namespace.clone();
    let editor = text_input(&dialog.yaml_text, TextStyle::new(13.0, 400.0).mono())
        .placeholder(
            "apiVersion: apps/v1\nkind: Deployment\nmetadata:\n  name: example\nspec: …",
            t.text_secondary,
        )
        .w_full()
        .grow(1.0)
        .min_h(240.0)
        .padding(tok::space::S3)
        .radius(tok::radius::SM)
        .fill(t.control_track)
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
        );

    if let Some(error) = &dialog.error {
        view = view.child(text(error.clone()).font(type_::LABEL).color(theme::bad()));
    }

    view.child(editor).child(
        row()
            .w_full()
            .gap(tok::space::S3)
            .items_center()
            .child(button("Apply", t).on_press(|st: &mut AppState| {
                let Some(dialog) = st.deploy_dialog.as_ref() else {
                    return;
                };
                let namespace = dialog.target_namespace.clone();
                let yaml = dialog.yaml_text.text.clone();
                st.dispatch(UiEvent::ApplyManifest { namespace, yaml });
                st.deploy_dialog = None;
            }))
            .child(button("Cancel", t).on_press(|st: &mut AppState| {
                st.deploy_dialog = None;
            }))
            .child(el().grow(1.0))
            .child(
                text("Apply sends the manifest to the cluster and refreshes the lists.")
                    .font(type_::LABEL)
                    .color(t.text_secondary),
            ),
    )
}
