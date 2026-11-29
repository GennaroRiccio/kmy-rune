//! Logging configuration and initialization.

pub use setup::init_tracing;

mod setup {
    use tracing_subscriber::{EnvFilter, fmt, prelude::*};

    /// Initialize tracing subscriber based on the application config.
    pub fn init_tracing(json: bool, level: &str) {
        let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(level));

        if json {
            tracing_subscriber::registry()
                .with(filter)
                .with(fmt::layer().json())
                .init();
        } else {
            tracing_subscriber::registry()
                .with(filter)
                .with(fmt::layer().pretty())
                .init();
        }
    }
}
