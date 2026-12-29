//! Configuration and batch workload inventories.

use rune::tok::{self, type_};
use rune::{El, col, el, row, text};

use crate::kube_client::manifest::EditableKind;
use crate::ui::components::{age, cell, cell_muted, empty, pill, table_header};
use crate::ui::state::AppState;
use crate::ui::theme;
use crate::ui::views::table_body;

fn inventory(
    title: &str,
    count: &str,
    headers: &[(&str, f32)],
    rows: Vec<El>,
    empty_message: &str,
    header_action: Option<El>,
    t: &tok::Theme,
) -> El {
    let minimum_width = headers.iter().map(|(_, w)| w).sum::<f32>()
        + (headers.len().saturating_sub(1)) as f32 * tok::space::S3
        + 2.0 * tok::space::S3
        + 4.0;
    let mut heading = row()
        .w_full()
        .items_center()
        .gap(tok::space::S2)
        .padding(tok::space::S2)
        .child(text(title).font(type_::TITLE).color(t.text))
        .child(text(count).font(type_::LABEL).color(t.text_secondary))
        .child(el().grow(1.0));
    if let Some(action) = header_action {
        heading = heading.child(action);
    }
    col()
        .w_full()
        .h_full()
        .min_h(0.0)
        .child(heading)
        .child(if rows.is_empty() {
            empty(empty_message, t)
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
                        .child(table_header(headers, t))
                        .child(table_body(rows)),
                )
        })
}

fn empty_message(s: &AppState, kind: &str, single: &str) -> String {
    if !s.search_query.trim().is_empty() {
        format!("No {kind} match \"{}\".", s.search_query.trim())
    } else if let Some(ns) = s.selected_namespace.as_deref() {
        format!("No {kind} in namespace {ns}.")
    } else {
        format!("No {single} visible with the current credentials.")
    }
}

fn table_row(parts: Vec<El>, key: String, t: &tok::Theme) -> El {
    let mut r = row()
        .w_full()
        .gap(tok::space::S3)
        .px(tok::space::S3)
        .py(6.0)
        .items_center()
        .hover_fill(t.hover)
        .key(key);
    for part in parts {
        r = r.child(part);
    }
    r
}
fn text_cell(value: impl Into<String>, width: f32, t: &tok::Theme) -> El {
    cell(value, width, t)
}
fn muted_cell(value: impl Into<String>, width: f32, t: &tok::Theme) -> El {
    cell_muted(value, width, t)
}

fn actions_cell(width: f32, kind: EditableKind, namespace: &str, name: &str, t: &tok::Theme) -> El {
    row()
        .w(width)
        .gap(tok::space::S2)
        .items_center()
        .child(super::manifest::edit_button(kind, namespace, name, t))
        .child(super::manifest::delete_button(kind, namespace, name, t))
}

fn create_action(s: &AppState, kind: EditableKind, t: &tok::Theme) -> Option<El> {
    let namespace = s.selected_namespace.as_deref().unwrap_or("default");
    Some(super::manifest::create_button(kind, namespace, t))
}

pub fn config_maps(s: &AppState, t: &tok::Theme) -> El {
    let headers = &[
        ("Name", 210.0),
        ("Namespace", 130.0),
        ("Keys", 200.0),
        ("Data", 70.0),
        ("Immutable", 90.0),
        ("Age", 60.0),
        ("Actions", 240.0),
    ];
    let rows = s
        .filtered_config_maps()
        .map(|item| {
            let keys = if item.keys.is_empty() {
                "<empty>".into()
            } else {
                item.keys.join(", ")
            };
            table_row(
                vec![
                    text_cell(&item.name, headers[0].1, t),
                    muted_cell(&item.namespace, headers[1].1, t),
                    muted_cell(keys, headers[2].1, t),
                    muted_cell(item.data_count.to_string(), headers[3].1, t),
                    el().w(headers[4].1).child(pill(
                        if item.immutable { "yes" } else { "no" },
                        if item.immutable {
                            theme::warn()
                        } else {
                            theme::info()
                        },
                    )),
                    muted_cell(age(item.age_secs), headers[5].1, t),
                    actions_cell(
                        headers[6].1,
                        EditableKind::ConfigMap,
                        &item.namespace,
                        &item.name,
                        t,
                    ),
                ],
                format!("configmap:{}/{}", item.namespace, item.name),
                t,
            )
        })
        .collect();
    let count = format!("{} total", s.filtered_config_maps().count());
    inventory(
        "Config Maps",
        &count,
        headers,
        rows,
        &empty_message(s, "config maps", "ConfigMaps"),
        create_action(s, EditableKind::ConfigMap, t),
        t,
    )
}

pub fn secrets(s: &AppState, t: &tok::Theme) -> El {
    let headers = &[
        ("Name", 210.0),
        ("Namespace", 130.0),
        ("Type", 170.0),
        ("Keys", 180.0),
        ("Size", 70.0),
        ("Immutable", 90.0),
        ("Age", 60.0),
        ("Actions", 240.0),
    ];
    let rows = s
        .filtered_secrets()
        .map(|item| {
            let keys = if item.keys.is_empty() {
                "<empty>".into()
            } else {
                item.keys.join(", ")
            };
            table_row(
                vec![
                    text_cell(&item.name, headers[0].1, t),
                    muted_cell(&item.namespace, headers[1].1, t),
                    muted_cell(&item.secret_type, headers[2].1, t),
                    muted_cell(keys, headers[3].1, t),
                    muted_cell(format!("{} B", item.size), headers[4].1, t),
                    el().w(headers[5].1).child(pill(
                        if item.immutable { "yes" } else { "no" },
                        if item.immutable {
                            theme::warn()
                        } else {
                            theme::info()
                        },
                    )),
                    muted_cell(age(item.age_secs), headers[6].1, t),
                    actions_cell(
                        headers[7].1,
                        EditableKind::Secret,
                        &item.namespace,
                        &item.name,
                        t,
                    ),
                ],
                format!("secret:{}/{}", item.namespace, item.name),
                t,
            )
        })
        .collect();
    let count = format!("{} total", s.filtered_secrets().count());
    inventory(
        "Secrets",
        &count,
        headers,
        rows,
        &empty_message(s, "secrets", "Secrets"),
        create_action(s, EditableKind::Secret, t),
        t,
    )
}

pub fn stateful_sets(s: &AppState, t: &tok::Theme) -> El {
    let headers = &[
        ("Name", 220.0),
        ("Namespace", 120.0),
        ("Ready", 80.0),
        ("Updated", 80.0),
        ("Image", 190.0),
        ("Service", 130.0),
        ("Age", 60.0),
        ("Actions", 240.0),
    ];
    let rows = s
        .filtered_stateful_sets()
        .map(|item| {
            let healthy = item.replicas > 0 && item.ready_replicas == item.replicas;
            table_row(
                vec![
                    text_cell(&item.name, headers[0].1, t),
                    muted_cell(&item.namespace, headers[1].1, t),
                    el().w(headers[2].1).child(pill(
                        &format!("{}/{}", item.ready_replicas, item.replicas),
                        theme::health(healthy),
                    )),
                    muted_cell(item.updated_replicas.to_string(), headers[3].1, t),
                    muted_cell(&item.image, headers[4].1, t),
                    muted_cell(
                        item.service_name.as_deref().unwrap_or("<none>"),
                        headers[5].1,
                        t,
                    ),
                    muted_cell(age(item.age_secs), headers[6].1, t),
                    actions_cell(
                        headers[7].1,
                        EditableKind::StatefulSet,
                        &item.namespace,
                        &item.name,
                        t,
                    ),
                ],
                format!("statefulset:{}/{}", item.namespace, item.name),
                t,
            )
        })
        .collect();
    let count = format!("{} total", s.filtered_stateful_sets().count());
    inventory(
        "StatefulSets",
        &count,
        headers,
        rows,
        &empty_message(s, "StatefulSets", "StatefulSets"),
        create_action(s, EditableKind::StatefulSet, t),
        t,
    )
}

pub fn daemon_sets(s: &AppState, t: &tok::Theme) -> El {
    let headers = &[
        ("Name", 220.0),
        ("Namespace", 120.0),
        ("Ready", 80.0),
        ("Desired", 70.0),
        ("Available", 80.0),
        ("Image", 190.0),
        ("Age", 60.0),
        ("Actions", 240.0),
    ];
    let rows = s
        .filtered_daemon_sets()
        .map(|item| {
            let healthy = item.desired > 0 && item.ready == item.desired && item.misscheduled == 0;
            table_row(
                vec![
                    text_cell(&item.name, headers[0].1, t),
                    muted_cell(&item.namespace, headers[1].1, t),
                    el().w(headers[2].1).child(pill(
                        &format!("{}/{}", item.ready, item.desired),
                        theme::health(healthy),
                    )),
                    muted_cell(item.desired.to_string(), headers[3].1, t),
                    muted_cell(item.available.to_string(), headers[4].1, t),
                    muted_cell(&item.image, headers[5].1, t),
                    muted_cell(age(item.age_secs), headers[6].1, t),
                    actions_cell(
                        headers[7].1,
                        EditableKind::DaemonSet,
                        &item.namespace,
                        &item.name,
                        t,
                    ),
                ],
                format!("daemonset:{}/{}", item.namespace, item.name),
                t,
            )
        })
        .collect();
    let count = format!("{} total", s.filtered_daemon_sets().count());
    inventory(
        "DaemonSets",
        &count,
        headers,
        rows,
        &empty_message(s, "DaemonSets", "DaemonSets"),
        create_action(s, EditableKind::DaemonSet, t),
        t,
    )
}

pub fn jobs(s: &AppState, t: &tok::Theme) -> El {
    let headers = &[
        ("Name", 220.0),
        ("Namespace", 120.0),
        ("Status", 110.0),
        ("Completions", 90.0),
        ("Active", 65.0),
        ("Succeeded", 80.0),
        ("Failed", 60.0),
        ("Image", 180.0),
        ("Age", 60.0),
        ("Actions", 240.0),
    ];
    let rows = s
        .filtered_jobs()
        .map(|item| {
            let condition = item.condition.as_deref().unwrap_or("Running");
            let (label, color) = match condition {
                "Complete" => ("Complete", theme::good()),
                "Failed" => ("Failed", theme::bad()),
                "Suspended" => ("Suspended", theme::warn()),
                other => (other, theme::info()),
            };
            table_row(
                vec![
                    text_cell(&item.name, headers[0].1, t),
                    muted_cell(&item.namespace, headers[1].1, t),
                    el().w(headers[2].1).child(pill(label, color)),
                    muted_cell(item.completions.to_string(), headers[3].1, t),
                    muted_cell(item.active.to_string(), headers[4].1, t),
                    muted_cell(item.succeeded.to_string(), headers[5].1, t),
                    muted_cell(item.failed.to_string(), headers[6].1, t),
                    muted_cell(&item.image, headers[7].1, t),
                    muted_cell(age(item.age_secs), headers[8].1, t),
                    actions_cell(
                        headers[9].1,
                        EditableKind::Job,
                        &item.namespace,
                        &item.name,
                        t,
                    ),
                ],
                format!("job:{}/{}", item.namespace, item.name),
                t,
            )
        })
        .collect();
    let count = format!("{} total", s.filtered_jobs().count());
    inventory(
        "Jobs",
        &count,
        headers,
        rows,
        &empty_message(s, "Jobs", "Jobs"),
        create_action(s, EditableKind::Job, t),
        t,
    )
}

pub fn cron_jobs(s: &AppState, t: &tok::Theme) -> El {
    let headers = &[
        ("Name", 220.0),
        ("Namespace", 120.0),
        ("Schedule", 160.0),
        ("State", 100.0),
        ("Active", 65.0),
        ("Last schedule", 170.0),
        ("Age", 60.0),
        ("Actions", 240.0),
    ];
    let rows = s
        .filtered_cron_jobs()
        .map(|item| {
            let last = item.last_schedule.clone().unwrap_or_else(|| "—".into());
            table_row(
                vec![
                    text_cell(&item.name, headers[0].1, t),
                    muted_cell(&item.namespace, headers[1].1, t),
                    muted_cell(&item.schedule, headers[2].1, t),
                    el().w(headers[3].1).child(pill(
                        if item.suspend { "Suspended" } else { "Active" },
                        if item.suspend {
                            theme::warn()
                        } else {
                            theme::good()
                        },
                    )),
                    muted_cell(item.active.to_string(), headers[4].1, t),
                    muted_cell(last, headers[5].1, t),
                    muted_cell(age(item.age_secs), headers[6].1, t),
                    actions_cell(
                        headers[7].1,
                        EditableKind::CronJob,
                        &item.namespace,
                        &item.name,
                        t,
                    ),
                ],
                format!("cronjob:{}/{}", item.namespace, item.name),
                t,
            )
        })
        .collect();
    let count = format!("{} total", s.filtered_cron_jobs().count());
    inventory(
        "CronJobs",
        &count,
        headers,
        rows,
        &empty_message(s, "CronJobs", "CronJobs"),
        create_action(s, EditableKind::CronJob, t),
        t,
    )
}
