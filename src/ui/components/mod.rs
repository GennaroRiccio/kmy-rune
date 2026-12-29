//! Small reusable Rune element builders shared by the views.

use rune::tok::{self, type_};
use rune::{Color, Edge, El, SpringPair, Transition, col, el, row, text};

/// A coloured status pill.
pub fn pill(label: &str, color: Color) -> El {
    text(label.to_string())
        .font(type_::LABEL)
        .color(rune::oklch(0.99, 0.0, 0.0))
        .px(7.0)
        .py(2.0)
        .radius(tok::radius::SM)
        .fill(color)
}

/// A neutral, clickable button. Callers attach `.on_press(..)`.
pub fn button(label: &str, t: &tok::Theme) -> El {
    let label = text(label.to_string()).font(type_::LABEL).color(t.text);
    el().px(10.0)
        .py(5.0)
        .radius(tok::radius::SM)
        .fill(t.card)
        .border(1.0, t.card_border)
        .hover_fill(t.hover)
        .press_fill(t.press)
        .focusable(true)
        .child(label)
}

/// Wrap a detail panel so it slides in from the bottom edge and fades.
///
/// The panel stays in flow while it leaves, so its slot collapses with the
/// animation and the table above grows back smoothly instead of jumping.
pub fn detail_panel(panel: El) -> El {
    panel.key("detail-panel").transition(
        Transition::move_edge(Edge::Bottom)
            .combined(Transition::opacity())
            .springs(SpringPair::new(tok::motion::SETTLE, tok::motion::SNAP_EXIT))
            .hold_layout(),
    )
}

/// Section heading inside a card.
pub fn section_title(label: &str, t: &tok::Theme) -> El {
    text(label.to_string())
        .font(type_::SECTION)
        .color(t.text_secondary)
}

/// A fixed-width table cell, truncated when the value is too long.
pub fn cell(value: impl Into<String>, width: f32, t: &tok::Theme) -> El {
    text(value.into())
        .font(type_::BODY)
        .color(t.text)
        .w(width)
        .truncate()
}

/// A muted fixed-width table cell (secondary information).
pub fn cell_muted(value: impl Into<String>, width: f32, t: &tok::Theme) -> El {
    text(value.into())
        .font(type_::BODY)
        .color(t.text_secondary)
        .w(width)
        .truncate()
}

/// Header row for a table: `(title, width)` per column.
pub fn table_header(columns: &[(&str, f32)], t: &tok::Theme) -> El {
    table_header_with_gap(columns, tok::space::S3, t)
}

/// Header row for a table with an explicit inter-column gap.
pub fn table_header_with_gap(columns: &[(&str, f32)], gap: f32, t: &tok::Theme) -> El {
    let mut header = row()
        .w_full()
        .gap(gap)
        .px(tok::space::S3)
        .py(tok::space::S2)
        .fill(t.control_track);
    for (title, width) in columns {
        header = header.child(
            text(title.to_string())
                .font(type_::SECTION)
                .color(t.text_secondary)
                .w(*width)
                .truncate(),
        );
    }
    header
}

/// Placeholder shown when a list is empty.
pub fn empty(message: &str, t: &tok::Theme) -> El {
    el().w_full().py(40.0).center().child(
        text(message.to_string())
            .font(type_::BODY)
            .color(t.text_secondary),
    )
}

/// A card surface with padding and a hairline border.
pub fn card(t: &tok::Theme) -> El {
    col()
        .padding(tok::space::S3)
        .gap(tok::space::S2)
        .radius(tok::radius::LG)
        .fill(t.card)
        .border(1.0, t.card_border)
}

/// Human-readable age from a duration in seconds (`3d`, `14h`, `5m`, `12s`).
pub fn age(secs: i64) -> String {
    let secs = secs.max(0);
    match secs {
        0..=59 => format!("{secs}s"),
        60..=3_599 => format!("{}m", secs / 60),
        3_600..=86_399 => format!("{}h", secs / 3_600),
        _ => format!("{}d", secs / 86_400),
    }
}
