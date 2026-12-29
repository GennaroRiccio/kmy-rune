//! Shared layout and read-only views for resource inspectors.

use rune::tok::{self, type_};
use rune::{Cursor, El, Phase, col, el, row, text};

use crate::kube_client::events::EventType;
use crate::ui::components::{age, button, empty, pill, section_title};
use crate::ui::{state::AppState, theme};

pub(super) fn layout(s: &AppState, t: &tok::Theme, inventory: El, panel: El) -> El {
    let available = s.window_width - super::sidebar_width(s) - 2.0 * tok::space::S6 - 1.0;
    let wide = available >= 970.0;
    let inspector_width = s.inspector_width.min(max_inspector_width(available));
    if !wide {
        return col().w_full().h_full().min_h(0.0).child(panel.w_full());
    }

    row()
        .w_full()
        .h_full()
        .min_h(0.0)
        .child(el().grow(1.0).min_w(0.0).h_full().child(inventory))
        .child(
            el().key("inspector-divider")
                .w(9.0)
                .h_full()
                .cursor(Cursor::ResizeEw)
                .hover_fill(t.separator)
                .on_drag(move |st: &mut AppState, drag, tx| {
                    match drag.phase {
                        Phase::Down => drag.data = inspector_width,
                        Phase::Move => {
                            st.inspector_width =
                                (drag.data - drag.dx).clamp(320.0, max_inspector_width(available));
                        }
                        Phase::Up if drag.cancelled() => st.inspector_width = drag.data,
                        Phase::Up => {}
                    }
                    tx.instant();
                }),
        )
        .child(panel.w(inspector_width))
}

fn max_inspector_width(available: f32) -> f32 {
    (available - 510.0).clamp(320.0, 620.0)
}

pub(super) fn events(
    s: &AppState,
    namespace: &str,
    object: &str,
    uid: Option<&str>,
    empty_message: &str,
    t: &tok::Theme,
) -> El {
    let status = &s.event_list_status;
    let mut list = col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(tok::space::S2)
        .scroll(rune::ScrollSpec::default());
    if let Some(error) = status.error_message("events") {
        list = list.child(text(error).font(type_::BODY).color(t.text));
        if status.loaded {
            list = list.child(pill("Stale · showing the last event list", theme::warn()));
        } else {
            return list;
        }
    } else if !status.loaded {
        return empty("Loading events…", t);
    }

    let mut events = s
        .events
        .iter()
        .filter(|event| {
            (namespace.is_empty() || event.namespace == namespace)
                && event.object == object
                && uid.is_none_or(|uid| {
                    event
                        .object_uid
                        .as_deref()
                        .is_none_or(|event_uid| event_uid == uid)
                })
        })
        .peekable();
    if events.peek().is_none() {
        return list.child(empty(empty_message, t));
    }
    for event in events {
        list = list.child(
            col()
                .w_full()
                .gap(4.0)
                .padding(tok::space::S2)
                .radius(tok::radius::SM)
                .fill(t.control_track)
                .child(
                    text(format!(
                        "{} · {} ago · ×{}",
                        event.reason,
                        age(event.age_secs),
                        event.count
                    ))
                    .font(type_::LABEL)
                    .color(if event.event_type == EventType::Warning {
                        theme::warn()
                    } else {
                        t.text
                    }),
                )
                .child(
                    text(&event.message)
                        .font(type_::BODY)
                        .color(t.text_secondary)
                        .w_full(),
                ),
        );
    }
    list
}

/// Shared shell for the Node, Service and Namespace inspectors.
#[expect(
    clippy::too_many_arguments,
    reason = "a panel is a flat list of title, tabs, body and two actions"
)]
pub(super) fn detail_panel(
    key: &str,
    heading: &str,
    name: &str,
    subtitle: &str,
    tabs: El,
    body: El,
    refresh: fn(&mut AppState),
    close: fn(&mut AppState),
    t: &tok::Theme,
) -> El {
    let header = row()
        .w_full()
        .gap(tok::space::S2)
        .items_center()
        .flex_wrap()
        .child(section_title(heading, t))
        .child(el().grow(1.0))
        .child(button("Refresh", t).on_press(refresh))
        .child(button("Close", t).on_press(close));
    col()
        .key(key)
        .h_full()
        .min_w(0.0)
        .min_h(0.0)
        .gap(tok::space::S2)
        .padding(tok::space::S3)
        .radius(tok::radius::SM)
        .fill(t.card)
        .border(1.0, t.card_border)
        .child(header)
        .child(text(name).font(type_::TITLE).color(t.text).w_full())
        .child(
            text(subtitle)
                .font(type_::LABEL)
                .color(t.text_secondary)
                .w_full(),
        )
        .child(tabs)
        .child(body)
}

pub(super) fn tabs(
    tab: super::super::state::InspectorTab,
    set: fn(&mut AppState, super::super::state::InspectorTab),
    t: &tok::Theme,
) -> El {
    use super::super::state::InspectorTab::*;
    [
        (Describe, "Describe"),
        (Events, "Events"),
        (Manifest, "Manifest"),
    ]
    .into_iter()
    .fold(
        row().w_full().flex_wrap().gap(tok::space::S2),
        |row, (item, label)| {
            row.child(
                toggle(label, tab == item, t).on_press(move |st: &mut AppState| set(st, item)),
            )
        },
    )
}

/// A button that reads as selected while its view is the one on screen.
pub(super) fn toggle(label: &str, active: bool, t: &tok::Theme) -> El {
    let toggle = button(label, t);
    if active {
        toggle.fill(t.control_track).border(1.0, t.text_secondary)
    } else {
        toggle
    }
}

pub(super) fn manifest(yaml: &str, t: &tok::Theme) -> El {
    let mut code = col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(0.0)
        .scroll_xy()
        .padding(tok::space::S2)
        .radius(tok::radius::SM)
        .fill(t.control_track);

    for line in yaml.lines() {
        // An empty text element collapses; a space keeps blank YAML lines.
        let line = if line.is_empty() { " " } else { line };
        code = code.child(
            text(line.to_string())
                .font(type_::MONO_CAPTION)
                .color(t.text),
        );
    }
    code
}
