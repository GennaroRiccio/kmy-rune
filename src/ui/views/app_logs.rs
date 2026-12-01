//! Application logs captured from `tracing`.

use rune::tok::{self, type_};
use rune::{El, col, el, row, text};

use crate::app_logs::AppLogLine;
use crate::ui::components::{button, empty};
use crate::ui::state::AppState;
use crate::ui::theme;

/// How many trailing lines the tab renders; the buffer holds more.
const VISIBLE_LINES: usize = 500;

pub fn view(s: &AppState, t: &tok::Theme) -> El {
    let header = row()
        .w_full()
        .items_center()
        .gap(tok::space::S3)
        .child(text("App Logs").font(type_::TITLE).color(t.text))
        .child(
            text(format!("{} lines", s.app_log_lines.len()))
                .font(type_::LABEL)
                .color(t.text_secondary),
        )
        .child(el().grow(1.0))
        .child(button("Clear", t).on_press(|st: &mut AppState| {
            crate::app_logs::clear();
            st.app_log_lines.clear();
        }));

    let mut body = col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .padding(tok::space::S3)
        .radius(tok::radius::MD)
        .fill(t.card)
        .border(1.0, t.card_border)
        .scroll(rune::ScrollSpec::stick_bottom());

    if s.app_log_lines.is_empty() {
        body = body.child(empty(
            "Nothing logged yet. Worker warnings and errors land here.",
            t,
        ));
    } else {
        let skip = s.app_log_lines.len().saturating_sub(VISIBLE_LINES);
        for line in &s.app_log_lines[skip..] {
            body = body.child(log_line(line, t));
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

fn log_line(line: &AppLogLine, t: &tok::Theme) -> El {
    let target = line.target.rsplit("::").next().unwrap_or(&line.target);
    text(format!(
        "{} {:<5} {}: {}",
        line.time,
        line.level.as_str(),
        target,
        line.message
    ))
    .font(type_::MONO_CAPTION)
    .color(level_color(line.level, t))
}

fn level_color(level: tracing::Level, t: &tok::Theme) -> rune::Color {
    match level {
        tracing::Level::ERROR => theme::bad(),
        tracing::Level::WARN => theme::warn(),
        tracing::Level::INFO => t.text,
        tracing::Level::DEBUG | tracing::Level::TRACE => t.text_secondary,
    }
}
