//! Deployment inventory with restart and replica scaling.

use rune::tok::{self, type_};
use rune::{El, col, el, row, text};

use crate::ui::components::{age, button, cell, cell_muted, empty, pill, table_header};
use crate::ui::state::{AppState, UiEvent};
use crate::ui::theme;
use crate::ui::views::table_body;

pub fn view(s: &AppState, t: &tok::Theme) -> El {
    let rows: Vec<El> = s
        .deployments
        .iter()
        .map(|deployment| {
            let healthy =
                deployment.replicas == deployment.ready_replicas && deployment.replicas > 0;
            let namespace = deployment.namespace.clone();
            let name = deployment.name.clone();

            let restart_namespace = namespace.clone();
            let restart_name = name.clone();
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
                        })),
                )
        })
        .collect();

    col()
        .w_full()
        .h_full()
        .min_h(0.0)
        .child(
            text("Deployments")
                .font(type_::TITLE)
                .color(t.text)
                .padding(tok::space::S2),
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
            empty("No deployments visible with the current credentials.", t)
        } else {
            table_body(rows)
        })
}
