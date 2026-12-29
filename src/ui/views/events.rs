//! Cluster and namespace Kubernetes events.

use rune::tok::{self, type_};
use rune::{El, col, el, row, text};

use crate::kube_client::events::{EventSummary, EventType};
use crate::ui::components::{
    age, button, card, cell, cell_muted, detail_panel, empty, pill, table_header,
};
use crate::ui::state::AppState;
use crate::ui::theme;

const COL_TYPE: f32 = 95.0;
const COL_NAMESPACE: f32 = 130.0;
const COL_REASON: f32 = 150.0;
const COL_OBJECT: f32 = 220.0;
const COL_COUNT: f32 = 55.0;
const COL_MESSAGE: f32 = 340.0;
const COL_AGE: f32 = 60.0;
const EVENT_ROW_HEIGHT: f32 = 29.0;

pub fn view(s: &AppState, t: &tok::Theme) -> El {
    let filtered: Vec<&EventSummary> = s.filtered_events().collect();
    let total = s.events.len();
    let shown = filtered.len();
    let warning_count = filtered
        .iter()
        .filter(|e| e.event_type == EventType::Warning)
        .count();

    // The virtual row builder is `'static`: the rows live in an Arc and the
    // theme is captured by value (it is Copy).
    let events: std::sync::Arc<Vec<EventSummary>> =
        std::sync::Arc::new(filtered.into_iter().cloned().collect());
    let count = events.len();
    let theme = *t;

    let toggle_label = if s.events_warnings_only {
        "Show all"
    } else {
        "Warnings only"
    };

    let mut header = row()
        .w_full()
        .items_center()
        .gap(tok::space::S3)
        .child(text("Events").font(type_::TITLE).color(t.text))
        .child(
            text(format!("{shown} of {total}"))
                .font(type_::LABEL)
                .color(t.text_secondary),
        );

    if warning_count > 0 {
        header = header.child(pill(&format!("{warning_count} warning"), theme::warn()));
    }

    header = header
        .child(el().grow(1.0))
        .child(button(toggle_label, t).on_press(|st: &mut AppState| {
            st.events_warnings_only = !st.events_warnings_only;
        }));

    let status = &s.event_list_status;
    let error = status.error_message("events");
    let empty_message = if let Some(error) = error.as_deref() {
        error
    } else if !status.loaded {
        "Loading events…"
    } else if total == 0 {
        "No recent events."
    } else if s.events_warnings_only {
        "No warning events match the current filter."
    } else {
        "No events match the namespace or search."
    };

    let table = col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .child(table_header(
            &[
                ("Type", COL_TYPE),
                ("Namespace", COL_NAMESPACE),
                ("Reason", COL_REASON),
                ("Object", COL_OBJECT),
                ("Count", COL_COUNT),
                ("Message", COL_MESSAGE),
                ("Age", COL_AGE),
            ],
            t,
        ))
        .child(if count == 0 {
            empty(empty_message, t)
        } else {
            let keys = std::sync::Arc::clone(&events);
            let build = std::sync::Arc::clone(&events);
            col()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scroll(rune::ScrollSpec::default())
                .child(
                    col()
                        .key("event-rows")
                        .growth(rune::GrowthSpec::default())
                        .virtual_rows(
                            count,
                            EVENT_ROW_HEIGHT,
                            move |_state: &AppState, index| {
                                let ev = &keys[index];
                                format!("{}/{}", ev.namespace, ev.name).into()
                            },
                            move |state: &AppState, index| {
                                // Selection lives in the state, so it stays right
                                // even when row indices shift.
                                let ev = &build[index];
                                let selected =
                                    state.selected_event.as_ref().is_some_and(|(ns, name)| {
                                        ns == &ev.namespace && name == &ev.name
                                    });
                                event_row(ev, selected, &theme)
                            },
                        ),
                )
        });

    let mut root = col()
        .w_full()
        .h_full()
        .min_h(0.0)
        .gap(tok::space::S2)
        .child(header);
    if let Some(error) = error.filter(|_| count > 0) {
        root = root
            .child(pill("Stale · showing the last event list", theme::warn()))
            .child(
                text(error)
                    .font(type_::LABEL)
                    .color(t.text_secondary)
                    .truncate(),
            );
    }
    root = root.child(table);

    if let Some(selected) = s.selected_event_summary() {
        root = root.child(detail_panel(event_detail(selected, t)));
    }

    root
}

fn event_row(event: &EventSummary, selected: bool, t: &tok::Theme) -> El {
    let (label, color) = event_badge(&event.event_type);
    let ns = event.namespace.clone();
    let name = event.name.clone();

    let mut r = row()
        .w_full()
        .gap(tok::space::S3)
        .px(tok::space::S3)
        .py(6.0)
        .items_center()
        .radius(tok::radius::SM)
        .hover_fill(t.hover)
        .focusable(true)
        .on_press(move |st: &mut AppState| {
            let key = (ns.clone(), name.clone());
            if st.selected_event.as_ref() == Some(&key) {
                st.selected_event = None;
            } else {
                st.selected_event = Some(key);
            }
        })
        .child(el().w(COL_TYPE).child(pill(label, color)))
        .child(cell_muted(&event.namespace, COL_NAMESPACE, t))
        .child(cell(&event.reason, COL_REASON, t))
        .child(cell(&event.object, COL_OBJECT, t))
        .child(cell_muted(event.count.to_string(), COL_COUNT, t))
        .child(cell_muted(&event.message, COL_MESSAGE, t))
        .child(cell_muted(age(event.age_secs), COL_AGE, t));

    if selected {
        r = r.fill(t.control_track);
    }
    r
}

fn event_detail(event: &EventSummary, t: &tok::Theme) -> El {
    let (label, color) = event_badge(&event.event_type);
    let full_message = if event.message.is_empty() {
        "<no message>".to_string()
    } else {
        event.message.clone()
    };

    card(t).w_full().child(
        col()
            .w_full()
            .gap(tok::space::S2)
            .child(
                row()
                    .w_full()
                    .items_center()
                    .gap(tok::space::S3)
                    .child(pill(label, color))
                    .child(
                        text(event.reason.clone())
                            .font(type_::SECTION)
                            .color(t.text),
                    )
                    .child(
                        text(event.object.clone())
                            .font(type_::BODY)
                            .color(t.text_secondary)
                            .truncate(),
                    )
                    .child(el().grow(1.0))
                    .child(button("Close", t).on_press(|st: &mut AppState| {
                        st.selected_event = None;
                    })),
            )
            .child(
                text(format!(
                    "Namespace: {} · Source: {} · Count: {} · Age: {}",
                    if event.namespace.is_empty() {
                        "-"
                    } else {
                        &event.namespace
                    },
                    event.source,
                    event.count,
                    age(event.age_secs)
                ))
                .font(type_::LABEL)
                .color(t.text_secondary),
            )
            .child(
                col()
                    .w_full()
                    .min_h(0.0)
                    .max_h(180.0)
                    .scroll(rune::ScrollSpec::default())
                    .child(
                        text(full_message)
                            .font(type_::BODY)
                            .color(t.text)
                            .w_full()
                            .wrap_anywhere(),
                    ),
            ),
    )
}

fn event_badge(event_type: &EventType) -> (&str, rune::Color) {
    match event_type {
        EventType::Normal => ("Normal", theme::info()),
        EventType::Warning => ("Warning", theme::warn()),
        EventType::Other(label) => (label.as_str(), theme::warn()),
    }
}
