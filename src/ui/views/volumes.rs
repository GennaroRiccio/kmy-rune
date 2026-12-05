//! Persistent volumes and claims.

use rune::tok::{self, type_};
use rune::{El, col, el, row, text};

use crate::ui::components::{age, cell, cell_muted, empty, pill, section_title, table_header};
use crate::ui::state::AppState;
use crate::ui::theme;
use crate::ui::views::table_body;

pub fn view(s: &AppState, t: &tok::Theme) -> El {
    let pv_rows: Vec<El> = s
        .pvs
        .iter()
        .map(|pv| {
            row()
                .w_full()
                .gap(tok::space::S3)
                .px(tok::space::S3)
                .py(6.0)
                .items_center()
                .hover_fill(t.hover)
                .key(pv.name.clone())
                .child(cell(&pv.name, 280.0, t))
                .child(el().w(120.0).child(pill(
                    &pv.status,
                    if pv.status == "Bound" {
                        theme::good()
                    } else {
                        theme::warn()
                    },
                )))
                .child(cell_muted(&pv.capacity, 90.0, t))
                .child(cell_muted(pv.access_modes.join(","), 150.0, t))
                .child(cell_muted(&pv.reclaim_policy, 110.0, t))
                .child(cell_muted(
                    pv.storage_class.clone().unwrap_or_else(|| "-".to_string()),
                    160.0,
                    t,
                ))
                .child(cell_muted(age(pv.age_secs), 70.0, t))
        })
        .collect();

    let pvc_rows: Vec<El> = s
        .filtered_pvcs()
        .map(|pvc| {
            row()
                .w_full()
                .gap(tok::space::S3)
                .px(tok::space::S3)
                .py(6.0)
                .items_center()
                .hover_fill(t.hover)
                .key(pvc.name.clone())
                .child(cell(&pvc.name, 280.0, t))
                .child(cell_muted(&pvc.namespace, 150.0, t))
                .child(el().w(120.0).child(pill(
                    &pvc.status,
                    if pvc.status == "Bound" {
                        theme::good()
                    } else {
                        theme::warn()
                    },
                )))
                .child(cell_muted(
                    pvc.capacity.clone().unwrap_or_else(|| "-".to_string()),
                    90.0,
                    t,
                ))
                .child(cell_muted(
                    pvc.volume.clone().unwrap_or_else(|| "-".to_string()),
                    240.0,
                    t,
                ))
                .child(cell_muted(age(pvc.age_secs), 70.0, t))
        })
        .collect();

    col()
        .w_full()
        .h_full()
        .min_h(0.0)
        .gap(tok::space::S3)
        .child(
            text("Persistent volumes")
                .font(type_::TITLE)
                .color(t.text)
                .padding(tok::space::S2),
        )
        .child(table_header(
            &[
                ("Name", 280.0),
                ("Status", 120.0),
                ("Capacity", 90.0),
                ("Access", 150.0),
                ("Reclaim", 110.0),
                ("Class", 160.0),
                ("Age", 70.0),
            ],
            t,
        ))
        .child(if pv_rows.is_empty() {
            empty("No persistent volumes.", t)
        } else {
            table_body(pv_rows)
        })
        .child(section_title("Claims", t))
        .child(table_header(
            &[
                ("Name", 280.0),
                ("Namespace", 150.0),
                ("Status", 120.0),
                ("Capacity", 90.0),
                ("Volume", 240.0),
                ("Age", 70.0),
            ],
            t,
        ))
        .child(if pvc_rows.is_empty() {
            match s.selected_namespace.as_deref() {
                Some(ns) => empty(
                    &format!("No persistent volume claims in namespace {ns}."),
                    t,
                ),
                None => empty("No persistent volume claims.", t),
            }
        } else {
            table_body(pvc_rows)
        })
}
