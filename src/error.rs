//! Error types for kmy-rune.

use std::fmt;

use thiserror::Error;

/// Result type alias for the application.
pub type Result<T> = std::result::Result<T, Error>;

/// Main error type for the application.
#[derive(Error, Debug)]
pub enum Error {
    #[error("Kubernetes client error: {0}")]
    KubeClient(#[from] kube::Error),

    #[error("Configuration error: {0}")]
    Config(#[from] figment::Error),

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
