//! Log streaming from pods.

use futures::{AsyncBufReadExt as _, StreamExt as _};
use k8s_openapi::api::core::v1::Pod;
use kube::{Api, api::LogParams};
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;
use tracing::instrument;

use super::KubeClient;
use crate::error::{Error, Result};

/// A single log line.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LogLine {
    pub container: String,
    pub line: String,
    pub level: LogLevel,
}

/// Detected log level (best-effort heuristic).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LogLevel {
    Error,
    Warn,
    Info,
    Debug,
    Trace,
    Unknown,
}

impl LogLine {
    fn detect_level(line: &str) -> LogLevel {
        let lower = line.to_lowercase();
        if lower.contains("error") || lower.contains("fatal") || lower.contains("crit") {
            LogLevel::Error
        } else if lower.contains("warn") {
            LogLevel::Warn
        } else if lower.contains("debug") {
            LogLevel::Debug
        } else if lower.contains("trace") {
            LogLevel::Trace
        } else if lower.contains("info") {
            LogLevel::Info
        } else {
            LogLevel::Unknown
        }
    }
}

impl KubeClient {
    /// Fetch the last N lines from a container's log.
    #[instrument(skip(self))]
    pub async fn get_pod_logs(
        &self,
        namespace: &str,
        pod: &str,
        container: Option<&str>,
        tail_lines: i64,
        previous: bool,
    ) -> Result<Vec<LogLine>> {
        let api: Api<Pod> = Api::namespaced(self.client().clone(), namespace);
        let params = LogParams {
            container: container.map(str::to_string),
            tail_lines: Some(tail_lines),
            timestamps: true,
            previous,
            ..Default::default()
        };

        let raw = api.logs(pod, &params).await.map_err(Error::from)?;
        let container_name = container.unwrap_or(pod).to_string();

        Ok(raw
            .lines()
            .map(|line| {
                let level = LogLine::detect_level(line);
                LogLine {
                    container: container_name.clone(),
                    line: line.to_string(),
                    level,
                }
            })
            .collect())
    }

    /// Stream logs from a container, sending lines to the returned channel.
    ///
    /// The stream stops when the channel receiver is dropped.
    pub async fn stream_pod_logs(
        &self,
        namespace: &str,
        pod: &str,
        container: Option<&str>,
        previous: bool,
    ) -> Result<mpsc::Receiver<LogLine>> {
        let api: Api<Pod> = Api::namespaced(self.client().clone(), namespace);
        let params = LogParams {
            container: container.map(str::to_string),
            // Previous-instance logs are a finite snapshot: the API rejects
            // `follow` together with `previous`.
            follow: !previous,
            previous,
            timestamps: true,
            ..Default::default()
        };

        let stream = api.log_stream(pod, &params).await.map_err(Error::from)?;
        let (tx, rx) = mpsc::channel(512);
        let container_name = container.unwrap_or(pod).to_string();

        tokio::spawn(async move {
            let mut lines = stream.lines();
            loop {
                let result = tokio::select! {
                    _ = tx.closed() => return,
                    line = lines.next() => match line { Some(line) => line, None => return },
                };
                match result {
                    Ok(line) => {
                        let level = LogLine::detect_level(&line);
                        let entry = LogLine {
                            container: container_name.clone(),
                            line,
                            level,
                        };
                        if tx.send(entry).await.is_err() {
                            // Receiver dropped; stop streaming.
                            return;
                        }
                    }
                    Err(e) => {
                        tracing::warn!("Log stream error: {e}");
                        return;
                    }
                }
            }
        });

        Ok(rx)
    }
}
