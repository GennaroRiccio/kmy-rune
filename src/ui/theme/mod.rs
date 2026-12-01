//! Semantic colours layered over the OpenCode design tokens.
//!
//! `theme()` resolves the same `rune::Theme` shape the built-in `tok::theme`
//! returns, but every surface, border and text colour comes from OpenCode's
//! palette (Inter + IBM Plex Mono are loaded through `AppSpec`). Kubernetes
//! needs a few status colours it does not ship, so they are defined here once
//! and reused by every view.

use rune::oklch;
pub use rune::tok::Theme;
pub use rune::tok::{motion, radius, space, type_};

use crate::config::AlertSeverity;

/// The OpenCode design tokens for one appearance.
///
/// Drop-in replacement for `rune::tok::theme`: the widget code keeps reading
/// `Theme` fields, but they now carry the brand's colours.
pub fn theme(dark: bool) -> Theme {
    let c = rune_theme_opencode::kit(dark).c;
    Theme {
        bg: c.page,
        card: c.bg_base,
        card_border: c.border_muted,
        text: c.text_base,
        text_secondary: c.text_muted,
        separator: c.border_muted,
        control_track: c.layer_02,
        control_off: c.border_base,
        indicator: c.bg_accent,
        knob: c.knob,
        hover: c.hover,
        press: c.pressed,
        shadow: c.black.alpha(if dark { 0.42 } else { 0.16 }),
        shadow_soft: c.black.alpha(if dark { 0.28 } else { 0.07 }),
        edge: c.border_strong,
        knob_shadow: c.black.alpha(0.3),
    }
}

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opencode_tokens_resolve_for_both_appearances() {
        // `kit()` panics on a missing token, so this is a smoke test that the
        // bundled theme.json still matches the palette we read from.
        let dark = theme(true);
        let light = theme(false);
        assert_ne!(dark.bg, light.bg);
        assert_ne!(dark.text, light.text);
    }
}
