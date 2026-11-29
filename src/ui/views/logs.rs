//! Live log tail for the selected pod.

use rune::tok::{self, type_};
use rune::{El, col, el, row, text};

use crate::kube_client::logs::LogLevel;
use crate::ui::components::{button, empty};
use crate::ui::state::{AppState, UiEvent};
use crate::ui::theme;

pub fn view(s: &AppState, t: &tok::Theme) -> El {
    let subject = s
        .selected_pod
        .clone()
        .unwrap_or_else(|| "no pod selected".to_string());

    let header = row()
        .w_full()
        .items_center()
        .gap(tok::space::S3)
        .child(text("Logs").font(type_::TITLE).color(t.text))
        .child(text(subject).font(type_::LABEL).color(t.text_secondary))
        .child(el().grow(1.0))
        .child(if s.log_streaming {
            button("Stop", t).on_press(|st: &mut AppState| {
                st.dispatch(UiEvent::StopLogStream);
                st.log_streaming = false;
            })
        } else {
            button("Clear", t).on_press(|st: &mut AppState| st.log_lines.clear())
        });

    let mut body = col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .padding(tok::space::S3)
        .radius(tok::radius::MD)
        .fill(t.card)
        .border(1.0, t.card_border)
        .scroll(rune::ScrollSpec::stick_bottom());

    if s.log_lines.is_empty() {
        body = body.child(empty("Open a pod from the Pods tab to follow its logs.", t));
    } else {
        for line in &s.log_lines {
            body = body.child(
                text(line.line.clone())
                    .font(type_::MONO_CAPTION)
                    .color(level_color(line.level, t)),
            );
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

fn level_color(level: LogLevel, t: &tok::Theme) -> rune::Color {
    match level {
        LogLevel::Error => theme::bad(),
        LogLevel::Warn => theme::warn(),
        LogLevel::Info => t.text,
        LogLevel::Debug | LogLevel::Trace | LogLevel::Unknown => t.text_secondary,
    }
}
