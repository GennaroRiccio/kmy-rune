//! Metrics tab: node sparklines and the busiest pods.

use rune::tok::{self, type_};
use rune::{Color, El, Shape, canvas, col, el, row, text};

use crate::metrics::MetricsSample;
use crate::ui::components::{cell, cell_muted, empty, table_header_with_gap};
use crate::ui::state::AppState;
use crate::ui::theme;
use crate::ui::views::table_body;

/// Node usage cards plus a "top pods" table for the current namespace filter.
pub fn view(s: &AppState, t: &tok::Theme) -> El {
    let snapshot = &s.metrics_snapshot;

    let view = col()
        .w_full()
        .h_full()
        .min_h(0.0)
        .gap(tok::space::S3)
        .child(
            text("Metrics")
                .font(type_::TITLE)
                .color(t.text)
                .padding(tok::space::S2),
        );

    if snapshot.nodes.is_empty() && snapshot.pods.is_empty() {
        return view.child(empty(
            "No metrics yet. metrics-server may be unavailable; data appears after the first scrape.",
            t,
        ));
    }

    let mut rows = Vec::new();

    // Node cards: one sparkline per metric, normalised per node.
    if !snapshot.nodes.is_empty() {
        let mut cards = row().w_full().gap(tok::space::S3).flex_wrap();
        for series in &snapshot.nodes {
            let latest = series.samples.last();
            let cpu = latest.map(|sample| sample.cpu_millicores).unwrap_or(0);
            let memory = latest.map(|sample| sample.memory_bytes).unwrap_or(0);

            cards = cards.child(
                card(t)
                    .w(300.0)
                    .child(
                        row()
                            .w_full()
                            .items_center()
                            .gap(tok::space::S2)
                            .child(
                                text(series.key.clone())
                                    .font(type_::SECTION)
                                    .color(t.text)
                                    .truncate(),
                            )
                            .child(el().grow(1.0))
                            .child(
                                text(format!("{cpu}m"))
                                    .font(type_::LABEL)
                                    .color(theme::info()),
                            ),
                    )
                    .child(
                        text(format!("{} memory", human_bytes(memory)))
                            .font(type_::LABEL)
                            .color(t.text_secondary),
                    )
                    .child(sparkline(
                        spark_points(&series.samples, |sample| sample.cpu_millicores),
                        theme::info(),
                        t,
                    ))
                    .child(sparkline(
                        spark_points(&series.samples, |sample| sample.memory_bytes),
                        theme::good(),
                        t,
                    )),
            );
        }
        rows.push(cards);
    }

    // Top pods, honouring the namespace selector.
    rows.push(table_header_with_gap(
        &[
            ("NAMESPACE", 180.0),
            ("POD", 320.0),
            ("CPU", 90.0),
            ("MEMORY", 110.0),
        ],
        tok::space::S3,
        t,
    ));

    let pods: Vec<_> = snapshot
        .pods
        .iter()
        .filter(|pod| {
            s.selected_namespace
                .as_deref()
                .is_none_or(|ns| pod.namespace == ns)
        })
        .take(50)
        .collect();

    if pods.is_empty() {
        rows.push(empty("No pod metrics in this namespace yet.", t));
    } else {
        for pod in pods {
            rows.push(
                row()
                    .w_full()
                    .gap(tok::space::S3)
                    .items_center()
                    .child(cell_muted(pod.namespace.clone(), 180.0, t))
                    .child(cell(pod.name.clone(), 320.0, t))
                    .child(cell(format!("{}m", pod.cpu_millicores), 90.0, t))
                    .child(cell(human_bytes(pod.memory_bytes), 110.0, t)),
            );
        }
    }

    view.child(table_body(rows))
}

fn card(t: &tok::Theme) -> El {
    col()
        .gap(tok::space::S2)
        .padding(tok::space::S3)
        .radius(tok::radius::LG)
        .fill(t.card)
        .border(1.0, t.card_border)
}

/// Map a series onto a 1000×100 view box, highest value at the top.
fn spark_points(samples: &[MetricsSample], value: impl Fn(&MetricsSample) -> u64) -> Vec<[f32; 2]> {
    if samples.len() < 2 {
        return Vec::new();
    }

    let max = samples.iter().map(&value).max().unwrap_or(0).max(1);
    let last = (samples.len() - 1) as f32;

    samples
        .iter()
        .enumerate()
        .map(|(index, sample)| {
            let x = index as f32 / last * 1000.0;
            let y = 100.0 - (value(sample) as f32 / max as f32 * 100.0);
            [x, y]
        })
        .collect()
}

fn sparkline(points: Vec<[f32; 2]>, color: Color, t: &tok::Theme) -> El {
    if points.len() < 2 {
        return text("collecting…")
            .font(type_::LABEL)
            .color(t.text_secondary)
            .h(40.0);
    }

    canvas(
        Shape::new()
            .view_box(1000.0, 100.0)
            .stroke(points, 2.0, color),
    )
    .h(40.0)
    .w_full()
}

fn human_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];

    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }

    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}
