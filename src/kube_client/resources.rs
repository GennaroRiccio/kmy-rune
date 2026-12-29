//! List/watch summaries for configuration and batch workloads.

use k8s_openapi::api::{
    apps::v1::{DaemonSet, StatefulSet},
    batch::v1::{CronJob, Job},
    core::v1::{ConfigMap, Secret},
};
use kube::ResourceExt;
use serde::{Deserialize, Serialize};

use crate::kube_client::age_from_timestamp;

macro_rules! meta {
    ($item:expr) => {{
        $item
            .metadata
            .creation_timestamp
            .clone()
            .map(|t| age_from_timestamp(t.0))
            .unwrap_or(0)
    }};
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConfigMapSummary {
    pub name: String,
    pub namespace: String,
    pub keys: Vec<String>,
    pub data_count: usize,
    pub binary_count: usize,
    pub immutable: bool,
    pub age_secs: i64,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SecretSummary {
    pub name: String,
    pub namespace: String,
    pub secret_type: String,
    pub keys: Vec<String>,
    pub size: usize,
    pub immutable: bool,
    pub age_secs: i64,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StatefulSetSummary {
    pub name: String,
    pub namespace: String,
    pub replicas: i32,
    pub ready_replicas: i32,
    pub updated_replicas: i32,
    pub available_replicas: i32,
    pub image: String,
    pub service_name: Option<String>,
    pub age_secs: i64,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DaemonSetSummary {
    pub name: String,
    pub namespace: String,
    pub desired: i32,
    pub ready: i32,
    pub available: i32,
    pub updated: i32,
    pub misscheduled: i32,
    pub image: String,
    pub age_secs: i64,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JobSummary {
    pub name: String,
    pub namespace: String,
    pub active: i32,
    pub succeeded: i32,
    pub failed: i32,
    pub completions: i32,
    pub parallelism: i32,
    pub image: String,
    pub condition: Option<String>,
    pub age_secs: i64,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CronJobSummary {
    pub name: String,
    pub namespace: String,
    pub schedule: String,
    pub suspend: bool,
    pub active: usize,
    pub last_schedule: Option<String>,
    pub image: String,
    pub age_secs: i64,
}

fn sorted(mut keys: Vec<String>) -> Vec<String> {
    keys.sort();
    keys
}
fn container_image(spec: Option<&k8s_openapi::api::core::v1::PodSpec>) -> String {
    spec.and_then(|s| s.containers.first())
        .map(|c| c.image.clone().unwrap_or_default())
        .unwrap_or_default()
}

pub(crate) fn config_map_to_summary(item: ConfigMap) -> ConfigMapSummary {
    let mut keys: Vec<_> = item
        .data
        .as_ref()
        .into_iter()
        .flat_map(|d| d.keys().cloned())
        .collect();
    let binary_count = item.binary_data.as_ref().map_or(0, |d| d.len());
    keys.extend(
        item.binary_data
            .as_ref()
            .into_iter()
            .flat_map(|d| d.keys().cloned()),
    );
    let data_count = keys.len();
    ConfigMapSummary {
        name: item.name_any(),
        namespace: item.namespace().unwrap_or_default(),
        keys: sorted(keys),
        data_count,
        binary_count,
        immutable: item.immutable.unwrap_or(false),
        age_secs: meta!(item),
    }
}
pub(crate) fn secret_to_summary(item: Secret) -> SecretSummary {
    let keys: Vec<_> = item
        .data
        .as_ref()
        .into_iter()
        .flat_map(|d| d.keys().cloned())
        .collect();
    let size = item
        .data
        .as_ref()
        .map_or(0, |d| d.values().map(|v| v.0.len()).sum());
    SecretSummary {
        name: item.name_any(),
        namespace: item.namespace().unwrap_or_default(),
        secret_type: item.type_.clone().unwrap_or_else(|| "Opaque".into()),
        keys: sorted(keys),
        size,
        immutable: item.immutable.unwrap_or(false),
        age_secs: meta!(item),
    }
}
pub(crate) fn stateful_set_to_summary(item: StatefulSet) -> StatefulSetSummary {
    let spec = item.spec.as_ref();
    let status = item.status.as_ref();
    StatefulSetSummary {
        name: item.name_any(),
        namespace: item.namespace().unwrap_or_default(),
        replicas: spec
            .and_then(|s| s.replicas)
            .or_else(|| status.map(|s| s.replicas))
            .unwrap_or(0),
        ready_replicas: status.and_then(|s| s.ready_replicas).unwrap_or(0),
        updated_replicas: status.and_then(|s| s.updated_replicas).unwrap_or(0),
        available_replicas: status.and_then(|s| s.available_replicas).unwrap_or(0),
        image: container_image(spec.and_then(|s| s.template.spec.as_ref())),
        service_name: spec.and_then(|s| s.service_name.clone()),
        age_secs: meta!(item),
    }
}
pub(crate) fn daemon_set_to_summary(item: DaemonSet) -> DaemonSetSummary {
    let spec = item.spec.as_ref();
    let status = item.status.as_ref();
    DaemonSetSummary {
        name: item.name_any(),
        namespace: item.namespace().unwrap_or_default(),
        desired: status.map(|s| s.desired_number_scheduled).unwrap_or(0),
        ready: status.map(|s| s.number_ready).unwrap_or(0),
        available: status.and_then(|s| s.number_available).unwrap_or(0),
        updated: status.and_then(|s| s.updated_number_scheduled).unwrap_or(0),
        misscheduled: status.map(|s| s.number_misscheduled).unwrap_or(0),
        image: container_image(spec.and_then(|s| s.template.spec.as_ref())),
        age_secs: meta!(item),
    }
}
pub(crate) fn job_to_summary(item: Job) -> JobSummary {
    let spec = item.spec.as_ref();
    let status = item.status.as_ref();
    let completions = spec.and_then(|s| s.completions).unwrap_or(1);
    let condition = status.and_then(|s| s.conditions.as_ref()).and_then(|cs| {
        let truthy = || cs.iter().filter(|c| c.status == "True");
        truthy()
            .find(|c| matches!(c.type_.as_str(), "Complete" | "Failed" | "Suspended"))
            .or_else(|| truthy().next())
            .map(|c| c.type_.clone())
    });
    let succeeded = status.and_then(|s| s.succeeded).unwrap_or(0);
    let active = status.and_then(|s| s.active).unwrap_or(0);
    let failed = status.and_then(|s| s.failed).unwrap_or(0);
    JobSummary {
        name: item.name_any(),
        namespace: item.namespace().unwrap_or_default(),
        active,
        succeeded,
        failed,
        completions,
        parallelism: spec.and_then(|s| s.parallelism).unwrap_or(1),
        image: container_image(spec.and_then(|s| s.template.spec.as_ref())),
        condition,
        age_secs: meta!(item),
    }
}
pub(crate) fn cron_job_to_summary(item: CronJob) -> CronJobSummary {
    let spec = item.spec.as_ref();
    let status = item.status.as_ref();
    let last = status
        .and_then(|s| s.last_schedule_time.as_ref())
        .map(|t| t.0.to_string());
    CronJobSummary {
        name: item.name_any(),
        namespace: item.namespace().unwrap_or_default(),
        schedule: spec.map(|s| s.schedule.clone()).unwrap_or_default(),
        suspend: spec.and_then(|s| s.suspend).unwrap_or(false),
        active: status.and_then(|s| s.active.as_ref()).map_or(0, Vec::len),
        last_schedule: last,
        image: container_image(
            spec.and_then(|s| s.job_template.spec.as_ref())
                .and_then(|j| j.template.spec.as_ref()),
        ),
        age_secs: meta!(item),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse<T: serde::de::DeserializeOwned>(value: serde_json::Value) -> T {
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn config_maps_and_secrets_expose_keys_without_values() {
        let cm: ConfigMap = parse(serde_json::json!({
            "metadata": {"name": "app", "namespace": "prod"},
            "data": {"Z": "last", "A": "first"},
            "binaryData": {"M": "AA=="},
            "immutable": true
        }));
        let summary = config_map_to_summary(cm);
        assert_eq!(summary.name, "app");
        assert_eq!(summary.namespace, "prod");
        assert_eq!(summary.keys, ["A", "M", "Z"]);
        assert_eq!((summary.data_count, summary.binary_count), (3, 1));
        assert!(summary.immutable);

        let secret: Secret = parse(serde_json::json!({
            "metadata": {"name": "token", "namespace": "prod"},
            "type": "kubernetes.io/tls",
            "data": {"tls.crt": "YWJj", "tls.key": "ZGVm"}
        }));
        let summary = secret_to_summary(secret);
        assert_eq!(summary.secret_type, "kubernetes.io/tls");
        assert_eq!(summary.keys, ["tls.crt", "tls.key"]);
        assert_eq!(summary.size, 6);
        assert!(!summary.immutable);
        assert_eq!(summary.age_secs, 0);

        let defaulted: Secret = parse(serde_json::json!({"metadata": {"name": "opaque"}}));
        assert_eq!(secret_to_summary(defaulted).secret_type, "Opaque");
    }

    #[test]
    fn workload_summaries_map_status_and_images() {
        let sts: StatefulSet = parse(serde_json::json!({
            "metadata": {"name": "db", "namespace": "prod"},
            "spec": {
                "replicas": 3,
                "serviceName": "db",
                "template": {"spec": {"containers": [{"name": "db", "image": "postgres:17"}]}}
            },
            "status": {"replicas": 3, "readyReplicas": 2, "updatedReplicas": 3, "availableReplicas": 2}
        }));
        let summary = stateful_set_to_summary(sts);
        assert_eq!((summary.replicas, summary.ready_replicas), (3, 2));
        assert_eq!(
            (summary.updated_replicas, summary.available_replicas),
            (3, 2)
        );
        assert_eq!(summary.image, "postgres:17");
        assert_eq!(summary.service_name.as_deref(), Some("db"));

        let ds: DaemonSet = parse(serde_json::json!({
            "metadata": {"name": "agent", "namespace": "prod"},
            "spec": {"template": {"spec": {"containers": [{"name": "agent", "image": "agent:1"}]}}},
            "status": {
                "desiredNumberScheduled": 4, "numberReady": 4, "numberAvailable": 3,
                "updatedNumberScheduled": 4, "numberMisscheduled": 1
            }
        }));
        let summary = daemon_set_to_summary(ds);
        assert_eq!(
            (
                summary.desired,
                summary.ready,
                summary.available,
                summary.updated,
                summary.misscheduled
            ),
            (4, 4, 3, 4, 1)
        );
        assert_eq!(summary.image, "agent:1");

        let job: Job = parse(serde_json::json!({
            "metadata": {"name": "migrate", "namespace": "prod"},
            "spec": {
                "completions": 2, "parallelism": 1,
                "template": {"spec": {"containers": [{"name": "migrate", "image": "app:2"}]}}
            },
            "status": {
                "active": 0, "succeeded": 2, "failed": 0, "ready": 2,
                "conditions": [{"type": "SuccessCriteriaMet", "status": "True"}, {"type": "Complete", "status": "True"}]
            }
        }));
        let summary = job_to_summary(job);
        assert_eq!(
            (summary.succeeded, summary.completions, summary.parallelism),
            (2, 2, 1)
        );
        assert_eq!(summary.condition.as_deref(), Some("Complete"));
        assert_eq!(summary.image, "app:2");

        let cron: CronJob = parse(serde_json::json!({
            "metadata": {"name": "backup", "namespace": "prod"},
            "spec": {
                "schedule": "0 2 * * *", "suspend": true,
                "jobTemplate": {"spec": {"template": {"spec": {
                    "containers": [{"name": "backup", "image": "backup:1"}]
                }}}}
            },
            "status": {
                "active": [{"apiVersion": "batch/v1", "kind": "Job", "name": "backup-1", "namespace": "prod"}],
                "lastScheduleTime": "2026-01-01T02:00:00Z"
            }
        }));
        let summary = cron_job_to_summary(cron);
        assert_eq!(summary.schedule, "0 2 * * *");
        assert!(summary.suspend);
        assert_eq!(summary.active, 1);
        assert!(summary.last_schedule.is_some());
        assert_eq!(summary.image, "backup:1");
    }
}
