//! Metrics collection: polls Kubernetes metrics-server and stores time-series
//! data in memory for display in the UI.

use std::{
    collections::{HashMap, VecDeque},
    sync::Arc,
};

use serde::{Deserialize, Serialize};
use tokio::sync::RwLock;
use tracing::{instrument, warn};

use crate::kube_client::KubeClient;

/// A single metrics sample.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MetricsSample {
    pub timestamp: chrono::DateTime<chrono::Utc>,
    /// CPU usage in millicores.
    pub cpu_millicores: u64,
    /// Memory usage in bytes.
    pub memory_bytes: u64,
}

/// Ring-buffer of metrics samples for one resource.
#[derive(Debug, Default)]
pub struct MetricsHistory {
    samples: VecDeque<MetricsSample>,
    /// Maximum samples to retain per resource.
    capacity: usize,
}

impl MetricsHistory {
    pub fn new(capacity: usize) -> Self {
        Self {
            samples: VecDeque::with_capacity(capacity),
            capacity,
        }
    }

    pub fn push(&mut self, sample: MetricsSample) {
        if self.samples.len() >= self.capacity {
            self.samples.pop_front();
        }
        self.samples.push_back(sample);
    }

    pub fn latest(&self) -> Option<&MetricsSample> {
        self.samples.back()
    }

    pub fn history(&self) -> &VecDeque<MetricsSample> {
        &self.samples
    }
}

/// One resource's time series, ready for the UI's sparklines.
#[derive(Debug, Clone)]
pub struct MetricSeries {
    /// Resource name (`worker-1` for nodes).
    pub key: String,
    pub samples: Vec<MetricsSample>,
}

/// Current usage for one pod, used by the "top pods" table.
#[derive(Debug, Clone)]
pub struct PodUsage {
    pub namespace: String,
    pub name: String,
    pub cpu_millicores: u64,
    pub memory_bytes: u64,
}

/// A cheap copy of the store handed to the UI thread, which cannot `.await`.
#[derive(Debug, Clone, Default)]
pub struct MetricsSnapshot {
    pub nodes: Vec<MetricSeries>,
    pub pods: Vec<PodUsage>,
}

/// Cluster-wide metrics store.
pub struct MetricsCollector {
    kube: Arc<KubeClient>,
    /// Keyed by "{kind}/{namespace}/{name}", e.g. "node/worker-1".
    store: RwLock<HashMap<String, MetricsHistory>>,
    /// Max samples per resource (derived from retention / scrape interval).
    capacity: usize,
}

impl MetricsCollector {
    pub fn new(kube: Arc<KubeClient>) -> Self {
        Self {
            kube,
            store: RwLock::new(HashMap::new()),
            // 1 hour at 15s scrape = 240 samples
            capacity: 240,
        }
    }

    /// Return the latest CPU + memory for a resource key.
    pub async fn latest(&self, key: &str) -> Option<MetricsSample> {
        self.store.read().await.get(key)?.latest().cloned()
    }

    /// Return full history for sparkline rendering.
    pub async fn history(&self, key: &str) -> Vec<MetricsSample> {
        self.store
            .read()
            .await
            .get(key)
            .map(|h| h.history().iter().cloned().collect())
            .unwrap_or_default()
    }

    /// Poll the Kubernetes metrics-server for node metrics and store them.
    ///
    /// Uses the `metrics.k8s.io/v1beta1` API. Falls back gracefully if
    /// metrics-server is not installed.
    #[instrument(skip(self))]
    pub async fn scrape_nodes(&self) {
        // metrics.k8s.io is not part of k8s-openapi; we query the raw API.
        let client = self.kube.client();

        let raw: serde_json::Value = match client
            .request_text(
                http::Request::builder()
                    .uri("/apis/metrics.k8s.io/v1beta1/nodes")
                    .body(vec![])
                    .unwrap(),
            )
            .await
        {
            Ok(text) => match serde_json::from_str(&text) {
                Ok(v) => v,
                Err(e) => {
                    warn!("Failed to parse node metrics: {e}");
                    return;
                }
            },
            Err(e) => {
                warn!("metrics-server not available (node metrics): {e}");
                return;
            }
        };

        if let Some(items) = raw.get("items").and_then(|v| v.as_array()) {
            let mut store = self.store.write().await;
            for item in items {
                let name = item
                    .pointer("/metadata/name")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default();
                let cpu_str = item
                    .pointer("/usage/cpu")
                    .and_then(|v| v.as_str())
                    .unwrap_or("0");
                let mem_str = item
                    .pointer("/usage/memory")
                    .and_then(|v| v.as_str())
                    .unwrap_or("0");

                let key = format!("node/{name}");
                let entry = store
                    .entry(key)
                    .or_insert_with(|| MetricsHistory::new(self.capacity));

                entry.push(MetricsSample {
                    timestamp: chrono::Utc::now(),
                    cpu_millicores: parse_cpu(cpu_str),
                    memory_bytes: parse_memory(mem_str),
                });
            }
        }
    }

    /// Poll pod metrics from metrics-server.
    #[instrument(skip(self))]
    pub async fn scrape_pods(&self, namespace: Option<&str>) {
        let client = self.kube.client();
        let uri = match namespace {
            Some(ns) => format!("/apis/metrics.k8s.io/v1beta1/namespaces/{ns}/pods"),
            None => "/apis/metrics.k8s.io/v1beta1/pods".to_string(),
        };

        let raw: serde_json::Value = match client
            .request_text(http::Request::builder().uri(uri).body(vec![]).unwrap())
            .await
        {
            Ok(text) => match serde_json::from_str(&text) {
                Ok(v) => v,
                Err(e) => {
                    warn!("Failed to parse pod metrics: {e}");
                    return;
                }
            },
            Err(e) => {
                warn!("metrics-server not available (pod metrics): {e}");
                return;
            }
        };

        if let Some(items) = raw.get("items").and_then(|v| v.as_array()) {
            let mut store = self.store.write().await;
            for item in items {
                let ns = item
                    .pointer("/metadata/namespace")
                    .and_then(|v| v.as_str())
                    .unwrap_or("default");
                let name = item
                    .pointer("/metadata/name")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default();

                let (cpu_total, mem_total) = item
                    .pointer("/containers")
                    .and_then(|v| v.as_array())
                    .map(|containers| {
                        containers.iter().fold((0u64, 0u64), |(cpu, mem), c| {
                            let c_cpu = c
                                .pointer("/usage/cpu")
                                .and_then(|v| v.as_str())
                                .map(parse_cpu)
                                .unwrap_or(0);
                            let c_mem = c
                                .pointer("/usage/memory")
                                .and_then(|v| v.as_str())
                                .map(parse_memory)
                                .unwrap_or(0);
                            (cpu + c_cpu, mem + c_mem)
                        })
                    })
                    .unwrap_or((0, 0));

                let key = format!("pod/{ns}/{name}");
                let entry = store
                    .entry(key)
                    .or_insert_with(|| MetricsHistory::new(self.capacity));

                entry.push(MetricsSample {
                    timestamp: chrono::Utc::now(),
                    cpu_millicores: cpu_total,
                    memory_bytes: mem_total,
                });
            }
        }
    }

    /// Copy the store into a UI-friendly snapshot.
    ///
    /// Nodes keep their full history (there are few of them); pods keep only their
    /// latest sample, sorted by CPU so the view can show a "top pods" table.
    pub async fn snapshot(&self) -> MetricsSnapshot {
        let store = self.store.read().await;
        let mut nodes = Vec::new();
        let mut pods = Vec::new();

        for (key, history) in store.iter() {
            if let Some(name) = key.strip_prefix("node/") {
                nodes.push(MetricSeries {
                    key: name.to_string(),
                    samples: history.history().iter().cloned().collect(),
                });
            } else if let Some(rest) = key.strip_prefix("pod/") {
                let Some(latest) = history.latest() else {
                    continue;
                };
                let (namespace, name) = rest.split_once('/').unwrap_or(("default", rest));
                pods.push(PodUsage {
                    namespace: namespace.to_string(),
                    name: name.to_string(),
                    cpu_millicores: latest.cpu_millicores,
                    memory_bytes: latest.memory_bytes,
                });
            }
        }

        nodes.sort_by_key(|series| series.key.clone());
        pods.sort_by_key(|pod| std::cmp::Reverse(pod.cpu_millicores));

        MetricsSnapshot { nodes, pods }
    }
}

/// Parse CPU string like "123m" (millicores) or "2" (cores) into millicores.
fn parse_cpu(s: &str) -> u64 {
    if let Some(n) = s.strip_suffix('n') {
        n.parse::<u64>().unwrap_or(0).div_ceil(1_000_000)
    } else if let Some(u) = s.strip_suffix('u') {
        u.parse::<u64>().unwrap_or(0).div_ceil(1_000)
    } else if let Some(m) = s.strip_suffix('m') {
        m.parse().unwrap_or(0)
    } else {
        s.parse::<f64>().map(|c| (c * 1000.0) as u64).unwrap_or(0)
    }
}

/// Parse memory string like "512Mi", "1Gi", "1024Ki" into bytes.
pub(crate) fn parse_memory(s: &str) -> u64 {
    if let Some(v) = s.strip_suffix("Ki") {
        v.parse::<u64>().unwrap_or(0) * 1024
    } else if let Some(v) = s.strip_suffix("Mi") {
        v.parse::<u64>().unwrap_or(0) * 1024 * 1024
    } else if let Some(v) = s.strip_suffix("Gi") {
        v.parse::<u64>().unwrap_or(0) * 1024 * 1024 * 1024
    } else if let Some(v) = s.strip_suffix('k') {
        v.parse::<u64>().unwrap_or(0) * 1000
    } else if let Some(v) = s.strip_suffix('M') {
        v.parse::<u64>().unwrap_or(0) * 1_000_000
    } else if let Some(v) = s.strip_suffix('G') {
        v.parse::<u64>().unwrap_or(0) * 1_000_000_000
    } else {
        s.parse().unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_cpu() {
        assert_eq!(parse_cpu("500m"), 500);
        assert_eq!(parse_cpu("123000000n"), 123);
        assert_eq!(parse_cpu("50200u"), 51);
        assert_eq!(parse_cpu("2"), 2000);
        assert_eq!(parse_cpu("0"), 0);
    }

    #[test]
    fn test_parse_memory() {
        assert_eq!(parse_memory("512Ki"), 512 * 1024);
        assert_eq!(parse_memory("1Mi"), 1024 * 1024);
        assert_eq!(parse_memory("2Gi"), 2 * 1024 * 1024 * 1024);
    }

    #[test]
    fn test_history_capacity() {
        let mut h = MetricsHistory::new(3);
        for i in 0..5u64 {
            h.push(MetricsSample {
                timestamp: chrono::Utc::now(),
                cpu_millicores: i * 10,
                memory_bytes: i * 100,
            });
        }
        assert_eq!(h.history().len(), 3);
        assert_eq!(h.latest().unwrap().cpu_millicores, 40);
    }
}
