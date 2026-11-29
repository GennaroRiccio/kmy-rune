//! Semantic colours layered over Rune's built-in token theme.
//!
//! Rune's `tok::theme(dark)` covers surfaces and text; Kubernetes needs a few
//! status colours it does not ship, so they are defined here once and reused
//! by every view.

use rune::oklch;
pub use rune::tok::Theme;
pub use rune::tok::{motion, radius, space, type_};

use crate::config::AlertSeverity;

/// Healthy / ready / running.
pub fn good() -> rune::Color {
    oklch(0.72, 0.15, 150.0)
}

/// Degraded / pending / warning.
pub fn warn() -> rune::Color {
    oklch(0.79, 0.14, 78.0)
}

/// Failed / critical.
pub fn bad() -> rune::Color {
    oklch(0.63, 0.21, 25.0)
}

/// Informational accent.
pub fn info() -> rune::Color {
    oklch(0.68, 0.15, 256.0)
}

/// Pick a status colour from a boolean health signal.
pub fn health(ok: bool) -> rune::Color {
    if ok { good() } else { bad() }
}

/// Colour for an alert severity.
pub fn severity(severity: AlertSeverity) -> rune::Color {
    match severity {
        AlertSeverity::Critical => bad(),
        AlertSeverity::Warning => warn(),
        AlertSeverity::Info => info(),
    }
}

/// Label for an alert severity.
pub fn severity_label(severity: AlertSeverity) -> &'static str {
    match severity {
        AlertSeverity::Critical => "CRITICAL",
        AlertSeverity::Warning => "WARNING",
        AlertSeverity::Info => "INFO",
    }
}
