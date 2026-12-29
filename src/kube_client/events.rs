//! Kubernetes Event operations and summary conversion.

use k8s_openapi::api::core::v1::Event;
use kube::{Api, ResourceExt};
use serde::{Deserialize, Serialize};
use tracing::instrument;

use super::KubeClient;
use crate::error::{Error, Result};

/// Severity/classification of a Kubernetes Event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum EventType {
    Normal,
    Warning,
    Other(String),
}

impl std::fmt::Display for EventType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            EventType::Normal => f.write_str("Normal"),
            EventType::Warning => f.write_str("Warning"),
            EventType::Other(s) => f.write_str(s),
        }
    }
}

/// Summary of a Kubernetes Event.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct EventSummary {
    pub name: String,
    pub namespace: String,
    pub event_type: EventType,
    pub reason: String,
    pub object: String,
    #[serde(default)]
    pub object_uid: Option<String>,
    pub message: String,
    pub source: String,
    pub count: i32,
    pub age_secs: i64,
}

impl KubeClient {
    /// List events in a namespace, or across all namespaces when `namespace` is `None`.
    /// Results are sorted most-recent-first.
    #[instrument(skip(self))]
    pub async fn list_events(&self, namespace: Option<&str>) -> Result<Vec<EventSummary>> {
        let items: Vec<Event> = match namespace {
            Some(ns) => {
                let api: Api<Event> = Api::namespaced(self.client().clone(), ns);
                api.list(&Default::default())
                    .await
                    .map_err(Error::from)?
                    .items
            }
            None => {
                let api: Api<Event> = Api::all(self.client().clone());
                api.list(&Default::default())
                    .await
                    .map_err(Error::from)?
                    .items
            }
        };

        let mut summaries: Vec<EventSummary> = items.into_iter().map(event_to_summary).collect();
        sort_events(&mut summaries);
        Ok(summaries)
    }
}

pub(crate) fn sort_events(summaries: &mut [EventSummary]) {
    summaries.sort_by(|a, b| {
        a.age_secs
            .cmp(&b.age_secs)
            .then_with(|| a.namespace.cmp(&b.namespace))
            .then_with(|| a.name.cmp(&b.name))
    });
}

pub(crate) fn event_to_summary(event: Event) -> EventSummary {
    let name = event.name_any();
    let namespace = event
        .namespace()
        .or_else(|| event.involved_object.namespace.clone())
        .unwrap_or_default();

    let event_type = match event.type_.as_deref() {
        Some("Warning") => EventType::Warning,
        Some("Normal") | None => EventType::Normal,
        Some(other) => EventType::Other(other.to_string()),
    };

    let reason = event.reason.clone().unwrap_or_else(|| "-".to_string());

    let object = match (
        event.involved_object.kind.as_deref(),
        event.involved_object.name.as_deref(),
    ) {
        (Some(kind), Some(name)) => format!("{kind}/{name}"),
        (None, Some(name)) => name.to_string(),
        (Some(kind), None) => kind.to_string(),
        (None, None) => "-".to_string(),
    };

    let message = event.message.clone().unwrap_or_default();

    let source = event
        .source
        .as_ref()
        .and_then(|s| s.component.clone())
        .or_else(|| event.reporting_component.clone())
        .unwrap_or_else(|| "-".to_string());

    let count = event
        .series
        .as_ref()
        .and_then(|s| s.count)
        .or(event.count)
        .unwrap_or(1);

    let last_ts = event
        .last_timestamp
        .as_ref()
        .map(|t| t.0)
        .or_else(|| {
            event
                .series
                .as_ref()
                .and_then(|s| s.last_observed_time.as_ref().map(|t| t.0))
        })
        .or_else(|| event.event_time.as_ref().map(|t| t.0))
        .or_else(|| event.first_timestamp.as_ref().map(|t| t.0));

    let age_secs = match last_ts {
        Some(ts) => super::age_from_timestamp(ts),
        None => super::age_secs(&event),
    };

    EventSummary {
        name,
        namespace,
        event_type,
        reason,
        object,
        object_uid: event.involved_object.uid,
        message,
        source,
        count,
        age_secs,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use k8s_openapi::api::core::v1::{EventSource, ObjectReference};
    use k8s_openapi::apimachinery::pkg::apis::meta::v1::{ObjectMeta, Time};

    #[test]
    fn converts_event_fields_and_defaults() {
        let now = k8s_openapi::jiff::Timestamp::now();
        let event = Event {
            metadata: ObjectMeta {
                name: Some("pod-oom.1234".to_string()),
                namespace: Some("production".to_string()),
                ..Default::default()
            },
            involved_object: ObjectReference {
                kind: Some("Pod".to_string()),
                name: Some("api-0".to_string()),
                ..Default::default()
            },
            type_: Some("Warning".to_string()),
            reason: Some("BackOff".to_string()),
            message: Some("Back-off restarting failed container".to_string()),
            source: Some(EventSource {
                component: Some("kubelet".to_string()),
                ..Default::default()
            }),
            count: Some(4),
            last_timestamp: Some(Time(now)),
            ..Default::default()
        };

        let summary = event_to_summary(event);
        assert_eq!(summary.name, "pod-oom.1234");
        assert_eq!(summary.namespace, "production");
        assert_eq!(summary.event_type, EventType::Warning);
        assert_eq!(summary.reason, "BackOff");
        assert_eq!(summary.object, "Pod/api-0");
        assert_eq!(summary.source, "kubelet");
        assert_eq!(summary.count, 4);
        assert!(summary.age_secs >= 0 && summary.age_secs <= 5);
    }
}
