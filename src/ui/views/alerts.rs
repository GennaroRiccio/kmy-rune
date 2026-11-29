//! Active alerts fired by the rule engine.

use rune::tok::{self, type_};
use rune::{El, col, el, row, text};

use crate::ui::components::{age, empty, pill, table_header};
use crate::ui::state::AppState;
use crate::ui::theme;
use crate::ui::views::table_body;

pub fn view(s: &AppState, t: &tok::Theme) -> El {
    let rows: Vec<El> = s
        .active_alerts
        .iter()
        .rev()
        .map(|alert| {
            let age_secs = chrono::Utc::now()
                .signed_duration_since(alert.fired_at)
                .num_seconds();

            row()
                .w_full()
                .gap(tok::space::S3)
                .px(tok::space::S3)
                .py(6.0)
                .items_center()
                .hover_fill(t.hover)
                .child(el().w(110.0).child(pill(
                    theme::severity_label(alert.severity),
                    theme::severity(alert.severity),
                )))
                .child(
                    text(alert.rule_name.clone())
                        .font(type_::BODY)
                        .color(t.text)
                        .w(200.0)
                        .truncate(),
                )
                .child(
                    text(alert.message.clone())
                        .font(type_::BODY)
                        .color(t.text_secondary)
                        .grow(1.0)
                        .truncate(),
                )
                .child(
                    text(format!(
                        "{}/{}",
                        alert.namespace.as_deref().unwrap_or("-"),
                        alert.resource_name
                    ))
                    .font(type_::LABEL)
                    .color(t.text_secondary)
                    .w(260.0)
                    .truncate(),
                )
                .child(
                    text(age(age_secs))
                        .font(type_::LABEL)
                        .color(t.text_secondary)
                        .w(70.0),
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
                .gap(tok::space::S3)
                .child(text("Alerts").font(type_::TITLE).color(t.text))
                .child(
                    text(format!("{} active", s.active_alerts.len()))
                        .font(type_::LABEL)
                        .color(t.text_secondary),
                )
                .child(el().grow(1.0)),
        )
        .child(table_header(
            &[
                ("Severity", 110.0),
                ("Rule", 200.0),
                ("Message", 400.0),
                ("Resource", 260.0),
                ("Age", 70.0),
            ],
            t,
        ))
        .child(if rows.is_empty() {
            empty(
                "No active alerts. Configure rules under [alerting] in kmy-rune.toml.",
                t,
            )
        } else {
            table_body(rows)
        })
}
