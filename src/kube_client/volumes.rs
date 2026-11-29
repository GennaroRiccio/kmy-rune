//! Persistent volume operations.

use k8s_openapi::api::core::v1::{PersistentVolume, PersistentVolumeClaim};
use kube::{Api, ResourceExt};
use serde::{Deserialize, Serialize};
use tracing::instrument;

use super::KubeClient;
use crate::error::{Error, Result};

/// Summary of a PersistentVolume.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PvSummary {
    pub name: String,
    pub capacity: String,
    pub access_modes: Vec<String>,
    pub reclaim_policy: String,
    pub status: String,
    pub claim: Option<String>,
    pub storage_class: Option<String>,
    pub volume_mode: String,
    pub age_secs: i64,
}

/// Summary of a PersistentVolumeClaim.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PvcSummary {
    pub name: String,
    pub namespace: String,
    pub status: String,
    pub volume: Option<String>,
    pub capacity: Option<String>,
    pub access_modes: Vec<String>,
    pub storage_class: Option<String>,
    pub age_secs: i64,
}

impl KubeClient {
    /// List all PersistentVolumes in the cluster.
    #[instrument(skip(self))]
    pub async fn list_persistent_volumes(&self) -> Result<Vec<PvSummary>> {
        let api: Api<PersistentVolume> = Api::all(self.client().clone());
        let pvs = api
            .list(&Default::default())
            .await
            .map_err(Error::KubeClient)?;
        Ok(pvs.items.into_iter().map(pv_to_summary).collect())
    }

    /// List PersistentVolumeClaims in a namespace.
    #[instrument(skip(self))]
    pub async fn list_pvcs(&self, namespace: Option<&str>) -> Result<Vec<PvcSummary>> {
        let items: Vec<PersistentVolumeClaim> = match namespace {
            Some(ns) => {
                let api: Api<PersistentVolumeClaim> = Api::namespaced(self.client().clone(), ns);
                api.list(&Default::default())
                    .await
                    .map_err(Error::KubeClient)?
                    .items
            }
            None => {
                let api: Api<PersistentVolumeClaim> = Api::all(self.client().clone());
                api.list(&Default::default())
                    .await
                    .map_err(Error::KubeClient)?
                    .items
            }
        };
        Ok(items.into_iter().map(pvc_to_summary).collect())
    }
}

fn pv_to_summary(pv: PersistentVolume) -> PvSummary {
    let name = pv.name_any();
    let spec = pv.spec.as_ref();
    let status = pv.status.as_ref();

    let capacity = spec
        .and_then(|s| s.capacity.as_ref())
        .and_then(|c| c.get("storage"))
        .map(|q| q.0.clone())
        .unwrap_or_default();

    let access_modes = spec
        .and_then(|s| s.access_modes.as_ref())
        .cloned()
        .unwrap_or_default();

    let reclaim_policy = spec
        .and_then(|s| s.persistent_volume_reclaim_policy.as_deref())
        .unwrap_or("Delete")
        .to_string();

    let pv_status = status
        .and_then(|s| s.phase.as_deref())
        .unwrap_or("Unknown")
        .to_string();

    let claim = spec.and_then(|s| s.claim_ref.as_ref()).map(|cr| {
        format!(
            "{}/{}",
            cr.namespace.as_deref().unwrap_or(""),
            cr.name.as_deref().unwrap_or("")
        )
    });

    let storage_class = spec.and_then(|s| s.storage_class_name.clone());

    let volume_mode = spec
        .and_then(|s| s.volume_mode.as_deref())
        .unwrap_or("Filesystem")
        .to_string();

    let age_secs = pv
        .creation_timestamp()
        .map(|ts| (chrono::Utc::now() - ts.0).num_seconds())
        .unwrap_or(0);

    PvSummary {
        name,
        capacity,
        access_modes,
        reclaim_policy,
        status: pv_status,
        claim,
        storage_class,
        volume_mode,
        age_secs,
    }
}

fn pvc_to_summary(pvc: PersistentVolumeClaim) -> PvcSummary {
    let name = pvc.name_any();
    let namespace = pvc.namespace().unwrap_or_default();
    let spec = pvc.spec.as_ref();
    let status = pvc.status.as_ref();

    let pvc_status = status
        .and_then(|s| s.phase.as_deref())
        .unwrap_or("Unknown")
        .to_string();

    let volume = spec.and_then(|s| s.volume_name.clone());

    let capacity = status
        .and_then(|s| s.capacity.as_ref())
        .and_then(|c| c.get("storage"))
        .map(|q| q.0.clone());

    let access_modes = spec
        .and_then(|s| s.access_modes.as_ref())
        .cloned()
        .unwrap_or_default();

    let storage_class = spec.and_then(|s| s.storage_class_name.clone());

    let age_secs = pvc
        .creation_timestamp()
        .map(|ts| (chrono::Utc::now() - ts.0).num_seconds())
        .unwrap_or(0);

    PvcSummary {
        name,
        namespace,
        status: pvc_status,
        volume,
        capacity,
        access_modes,
        storage_class,
        age_secs,
    }
}
