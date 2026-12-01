//! Error types for kmy-rune.

use std::fmt;

use thiserror::Error;

/// Result type alias for the application.
pub type Result<T> = std::result::Result<T, Error>;

/// Main error type for the application.
///
/// The two foreign error types are boxed: `figment::Error` alone is 208 bytes,
/// which made every `Result<T, Error>` in the app carry that weight by value
/// (`clippy::result_large_err`). Boxing keeps `Error` small at the cost of one
/// allocation on the error path, which is the right trade for this program.
#[derive(Error, Debug)]
pub enum Error {
    #[error("Kubernetes client error: {0}")]
    KubeClient(Box<kube::Error>),

    #[error("Configuration error: {0}")]
    Config(Box<figment::Error>),

    #[error("Serialization error: {0}")]
    Serialization(#[from] serde_json::Error),

    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),

    #[error("Metrics error: {0}")]
    Metrics(String),

    #[error("Alerting error: {0}")]
    Alerting(String),

    #[error("UI error: {0}")]
    Ui(String),

    #[error("Invalid resource: {0}")]
    InvalidResource(String),

    #[error("Operation not permitted: {0}")]
    NotPermitted(String),

    #[error("Resource not found: {0}")]
    NotFound(String),

    #[error("Timeout: {0}")]
    Timeout(String),

    #[error("Internal error: {0}")]
    Internal(String),
}

impl From<kube::Error> for Error {
    fn from(error: kube::Error) -> Self {
        Self::KubeClient(Box::new(error))
    }
}

impl From<figment::Error> for Error {
    fn from(error: figment::Error) -> Self {
        Self::Config(Box::new(error))
    }
}

/// Trait for converting domain errors to user-facing messages.
pub trait UserFacingError {
    fn user_message(&self) -> String;
}

impl UserFacingError for Error {
    fn user_message(&self) -> String {
        match self {
            Error::KubeClient(e) => format!("Cluster connection failed: {e}"),
            Error::Config(e) => format!("Configuration error: {e}"),
            Error::Serialization(e) => format!("Data format error: {e}"),
            Error::Io(e) => format!("File system error: {e}"),
            Error::Metrics(e) => format!("Metrics error: {e}"),
            Error::Alerting(e) => format!("Alerting error: {e}"),
            Error::Ui(e) => format!("Interface error: {e}"),
            Error::InvalidResource(e) => format!("Invalid resource: {e}"),
            Error::NotPermitted(e) => format!("Permission denied: {e}"),
            Error::NotFound(e) => format!("Not found: {e}"),
            Error::Timeout(e) => format!("Operation timed out: {e}"),
            Error::Internal(e) => format!("Internal error: {e}"),
        }
    }
}

/// Extension trait for adding context to errors.
pub trait ErrorExt<T> {
    fn context<C>(self, context: C) -> Result<T>
    where
        C: fmt::Display + Send + Sync + 'static;
}

impl<T, E> ErrorExt<T> for std::result::Result<T, E>
where
    E: std::error::Error + Send + Sync + 'static,
{
    fn context<C>(self, context: C) -> Result<T>
    where
        C: fmt::Display + Send + Sync + 'static,
    {
        self.map_err(|e| Error::Internal(format!("{context}: {e}")))
    }
}
