//! Metrics tab: node sparklines and the busiest pods.

use rune::tok::{self, type_};
use rune::{Color, El, Shape, canvas, col, el, row, text};

use crate::metrics::MetricsSample;
use crate::ui::components::{button, cell, cell_muted, empty, table_header_with_gap};
use crate::ui::state::AppState;
use crate::ui::theme;
use crate::ui::views::table_body;

#[derive(Default)]
pub(crate) struct Chart {
    minutes: i64,
    hover: Option<(String, f32)>,
    by_memory: bool,
}

fn gib(bytes: u64) -> String {
    format!("{:.2} GiB", bytes as f64 / 1_073_741_824.0)
}

pub(super) fn capacity(raw: &str) -> String {
    let bytes = crate::metrics::parse_memory(raw);
    if bytes == 0 && raw != "0" {
        return "—".into();
    }
    gib(bytes)
}

fn window(samples: &[MetricsSample], minutes: i64) -> &[MetricsSample] {
    if minutes == 0 {
        return samples;
    }
    let cutoff = chrono::Utc::now() - chrono::Duration::minutes(minutes);
    &samples[samples.partition_point(|sample| sample.timestamp < cutoff)..]
}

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
        let mut controls = row()
            .w_full()
            .flex_wrap()
            .gap(8.0)
            .items_center()
            .child(text("History").font(type_::SECTION).color(t.text));
        for (minutes, label) in [(5, "5 min"), (15, "15 min"), (60, "1 hour"), (0, "All")] {
            controls = controls.child(
                super::inspector::toggle(label, s.chart.minutes == minutes, t).on_press(
                    move |st: &mut AppState| {
                        st.chart.minutes = minutes;
                        st.chart.hover = None;
                    },
                ),
            );
        }
        rows.push(
            controls.child(
                text("Move over a graph to inspect a sample")
                    .font(type_::LABEL)
                    .color(t.text_secondary),
            ),
        );
        let mut cards = row().w_full().gap(tok::space::S3).flex_wrap();
        for series in &snapshot.nodes {
            let samples = window(&series.samples, s.chart.minutes);
            let mut panel = card(t)
                .key(series.key.clone())
                .w(415.0)
                .max_w(s.window_width.max(360.0) - super::sidebar_width(s) - 60.0)
                .child(
                    text(series.key.clone())
                        .font(type_::SECTION)
                        .color(t.text)
                        .truncate(),
                );
            let Some(latest) = samples.last() else {
                cards = cards.child(
                    panel.child(text("No samples in this interval").color(t.text_secondary)),
                );
                continue;
            };
            let hovered = s.chart.hover.as_ref().filter(|(key, _)| *key == series.key);
            let selected = hovered
                .map(|(_, ratio)| &samples[(ratio * (samples.len() - 1) as f32).round() as usize])
                .unwrap_or(latest);
            let peak_cpu = samples
                .iter()
                .map(|p| p.cpu_millicores)
                .max()
                .unwrap_or_default();
            let peak_mem = samples
                .iter()
                .map(|p| p.memory_bytes)
                .max()
                .unwrap_or_default();
            let clock = |p: &MetricsSample| {
                p.timestamp
                    .with_timezone(&chrono::Local)
                    .format("%H:%M:%S")
                    .to_string()
            };
            let capacity = s
                .nodes
                .iter()
                .find(|node| node.name == series.key)
                .map(|node| capacity(&node.memory_capacity))
                .unwrap_or_else(|| "—".into());
            panel = panel
                .child(
                    text(format!(
                        "{} · {} samples · {}",
                        if hovered.is_some() {
                            "Selected"
                        } else {
                            "Latest"
                        },
                        samples.len(),
                        clock(selected)
                    ))
                    .font(type_::LABEL)
                    .color(t.text_secondary),
                )
                .child(
                    text(format!(
                        "CPU  {}m   ·   peak {peak_cpu}m",
                        selected.cpu_millicores
                    ))
                    .font(type_::LABEL)
                    .color(theme::info()),
                )
                .child(graph(
                    samples,
                    |p| p.cpu_millicores,
                    &series.key,
                    theme::info(),
                    t,
                ))
                .child(
                    text(format!(
                        "RAM  {} / {capacity}   ·   peak {}",
                        gib(selected.memory_bytes),
                        gib(peak_mem)
                    ))
                    .font(type_::LABEL)
                    .color(theme::good()),
                )
                .child(graph(
                    samples,
                    |p| p.memory_bytes,
                    &series.key,
                    theme::good(),
                    t,
                ))
                .child(
                    row()
                        .w_full()
                        .child(
                            text(clock(&samples[0]))
                                .font(type_::LABEL)
                                .color(t.text_secondary),
                        )
                        .child(el().grow(1.0))
                        .child(
                            text(clock(latest))
                                .font(type_::LABEL)
                                .color(t.text_secondary),
                        ),
                );
            cards = cards.child(panel);
        }
        rows.push(cards);
    }

    // Top pods, honouring the namespace selector.
    rows.push(
        row()
            .gap(8.0)
            .items_center()
            .child(text("Top 50 pods").font(type_::SECTION).color(t.text))
            .child(
                button(
                    if s.chart.by_memory {
                        "Sort by CPU"
                    } else {
                        "Sort by memory"
                    },
                    t,
                )
                .on_press(|st: &mut AppState| st.chart.by_memory = !st.chart.by_memory),
            ),
    );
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

    let mut pods: Vec<_> = snapshot
        .pods
        .iter()
        .filter(|pod| {
            s.selected_namespace
                .as_deref()
                .is_none_or(|ns| pod.namespace == ns)
        })
        .collect();
    if s.chart.by_memory {
        pods.sort_by_key(|pod| std::cmp::Reverse(pod.memory_bytes));
    }
    pods.truncate(50);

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

fn graph(
    samples: &[MetricsSample],
    value: fn(&MetricsSample) -> u64,
    key: &str,
    color: Color,
    t: &tok::Theme,
) -> El {
    let key = key.to_owned();
    let points = spark_points(samples, value);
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
    .h(72.0)
    .w_full()
    .on_pointer_move_local(move |st: &mut AppState, event, tx| {
        st.chart.hover = Some((key.clone(), (event.x / event.w.max(1.0)).clamp(0.0, 1.0)));
        tx.instant();
    })
    .on_hover_change(|st: &mut AppState, inside, _| {
        if !inside {
            st.chart.hover = None
        }
    })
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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn node_memory_in_gib_and_time_window() {
        assert_eq!(capacity("16777216Ki"), "16.00 GiB");
        assert_eq!(capacity("1536Mi"), "1.50 GiB");
        assert_eq!(capacity("unknown"), "—");
        let samples = [10, 1].map(|minutes| MetricsSample {
            timestamp: chrono::Utc::now() - chrono::Duration::minutes(minutes),
            cpu_millicores: 10,
            memory_bytes: 512,
        });
        assert_eq!(window(&samples, 5).len(), 1);
        assert_eq!(window(&samples, 0).len(), 2);
    }
}
