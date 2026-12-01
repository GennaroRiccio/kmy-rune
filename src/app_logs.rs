//! In-process log buffer for the UI.
//!
//! `tracing` writes to stderr (and optionally a file), but the App Logs tab
//! needs the same events inside the process. A small ring buffer is filled by
//! a [`tracing_subscriber::Layer`] installed in `main` and drained by the UI,
//! which polls [`revision`] to know when to redraw.

use std::collections::VecDeque;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use tracing::field::{Field, Visit};
use tracing::{Event, Level, Subscriber};
use tracing_subscriber::Layer;
use tracing_subscriber::layer::Context;
use tracing_subscriber::registry::LookupSpan;

/// One line captured from `tracing`.
#[derive(Debug, Clone)]
pub struct AppLogLine {
    /// Local wall-clock time, `HH:MM:SS`.
    pub time: String,
    pub level: Level,
    pub target: String,
    pub message: String,
}

/// Bounded ring buffer shared by the tracing layer and the UI.
#[derive(Debug)]
pub struct AppLogBuffer {
    lines: Mutex<VecDeque<AppLogLine>>,
    capacity: usize,
    revision: AtomicU64,
}

impl AppLogBuffer {
    pub const fn new(capacity: usize) -> Self {
        Self {
            lines: Mutex::new(VecDeque::new()),
            capacity,
            revision: AtomicU64::new(0),
        }
    }

    /// Append one line, dropping the oldest when full.
    pub fn push(&self, line: AppLogLine) {
        let mut lines = self.lines.lock().expect("app log buffer poisoned");
        if lines.len() == self.capacity {
            lines.pop_front();
        }
        lines.push_back(line);
        self.revision.fetch_add(1, Ordering::Relaxed);
    }

    /// Every buffered line, oldest first.
    pub fn snapshot(&self) -> Vec<AppLogLine> {
        self.lines
            .lock()
            .expect("app log buffer poisoned")
            .iter()
            .cloned()
            .collect()
    }

    /// Drop every buffered line.
    pub fn clear(&self) {
        self.lines.lock().expect("app log buffer poisoned").clear();
        self.revision.fetch_add(1, Ordering::Relaxed);
    }

    /// Bumped on every change; the UI polls it to know when to redraw.
    pub fn revision(&self) -> u64 {
        self.revision.load(Ordering::Relaxed)
    }
}

/// Process-wide buffer; the tracing layer and the UI both reach it here.
static BUFFER: AppLogBuffer = AppLogBuffer::new(2_000);

/// The shared buffer.
pub fn buffer() -> &'static AppLogBuffer {
    &BUFFER
}

/// Revision of the shared buffer, for change detection.
pub fn revision() -> u64 {
    BUFFER.revision()
}

/// Copy of the shared buffer's lines.
pub fn snapshot() -> Vec<AppLogLine> {
    BUFFER.snapshot()
}

/// Drop every buffered line.
pub fn clear() {
    BUFFER.clear();
}

/// A layer that copies events into the shared buffer.
pub fn layer<S>() -> UiLogLayer<S>
where
    S: Subscriber + for<'a> LookupSpan<'a>,
{
    UiLogLayer {
        _marker: std::marker::PhantomData,
    }
}

/// `tracing` layer feeding [`buffer`].
pub struct UiLogLayer<S> {
    _marker: std::marker::PhantomData<fn() -> S>,
}

impl<S> Layer<S> for UiLogLayer<S>
where
    S: Subscriber + for<'a> LookupSpan<'a>,
{
    fn on_event(&self, event: &Event<'_>, _ctx: Context<'_, S>) {
        let mut visitor = FieldVisitor::default();
        event.record(&mut visitor);

        let message = match (visitor.message.is_empty(), visitor.fields.is_empty()) {
            (true, true) => String::new(),
            (true, false) => visitor.fields.join(" "),
            (false, true) => visitor.message,
            (false, false) => format!("{} {}", visitor.message, visitor.fields.join(" ")),
        };

        BUFFER.push(AppLogLine {
            time: chrono::Local::now().format("%H:%M:%S").to_string(),
            level: *event.metadata().level(),
            target: event.metadata().target().to_string(),
            message,
        });
    }
}

/// Collects the `message` field and formats the rest as `key=value`.
#[derive(Default)]
struct FieldVisitor {
    message: String,
    fields: Vec<String>,
}

impl FieldVisitor {
    fn record(&mut self, field: &Field, rendered: String) {
        if field.name() == "message" {
            self.message = rendered;
        } else {
            self.fields.push(format!("{}={rendered}", field.name()));
        }
    }
}

impl Visit for FieldVisitor {
    fn record_str(&mut self, field: &Field, value: &str) {
        self.record(field, value.to_string());
    }

    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.record(field, format!("{value:?}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(message: &str) -> AppLogLine {
        AppLogLine {
            time: "12:00:00".to_string(),
            level: Level::INFO,
            target: "test".to_string(),
            message: message.to_string(),
        }
    }

    #[test]
    fn buffer_evicts_oldest_and_bumps_revision() {
        let buffer = AppLogBuffer::new(2);
        assert_eq!(buffer.revision(), 0);

        buffer.push(line("one"));
        buffer.push(line("two"));
        buffer.push(line("three"));

        let messages: Vec<_> = buffer.snapshot().into_iter().map(|l| l.message).collect();
        assert_eq!(messages, vec!["two", "three"]);
        assert_eq!(buffer.revision(), 3);

        buffer.clear();
        assert!(buffer.snapshot().is_empty());
        assert_eq!(buffer.revision(), 4);
    }
}
