//! Manifest CRUD and versioned JSON merge patches for editable resources.
//!
//! Built-in Kubernetes kinds and manageable Calico/Cilium resources are all
//! edited through the same dry-run and `resourceVersion`-pinned flow. Calico
//! writes use `projectcalico.org/v3`, never the internal
//! `crd.projectcalico.org` CRDs; Cilium writes use the public `cilium.io` CRDs.

use kube::{
    Api, ResourceExt,
    api::{DeleteParams, Patch, PatchParams, PostParams},
    core::{ApiResource, DynamicObject},
};
use serde_json::{Value, json};
use tracing::instrument;

use super::KubeClient;
use crate::error::{Error, Result};

/// Resource kinds supported by the manifest editor and CRUD commands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditableKind {
    Pod,
    Service,
    ConfigMap,
    Secret,
    StatefulSet,
    DaemonSet,
    Job,
    CronJob,
    NetworkPolicy,
    GlobalNetworkPolicy,
    StagedNetworkPolicy,
    StagedGlobalNetworkPolicy,
    StagedKubernetesNetworkPolicy,
    IpPool,
    BgpConfiguration,
    BgpPeer,
    HostEndpoint,
    NetworkSet,
    GlobalNetworkSet,
    FelixConfiguration,
    KubeControllersConfiguration,
    IpamConfig,
    IpReservation,
    Tier,
    CiliumNetworkPolicy,
    CiliumClusterwideNetworkPolicy,
    CiliumCIDRGroup,
    CiliumLoadBalancerIPPool,
    CiliumPodIPPool,
    CiliumL2AnnouncementPolicy,
}

impl EditableKind {
    /// Kubernetes or Calico CRD `Kind`.
    pub fn label(self) -> &'static str {
        match self {
            Self::Pod => "Pod",
            Self::Service => "Service",
            Self::ConfigMap => "ConfigMap",
            Self::Secret => "Secret",
            Self::StatefulSet => "StatefulSet",
            Self::DaemonSet => "DaemonSet",
            Self::Job => "Job",
            Self::CronJob => "CronJob",
            Self::NetworkPolicy => "NetworkPolicy",
            Self::GlobalNetworkPolicy => "GlobalNetworkPolicy",
            Self::StagedNetworkPolicy => "StagedNetworkPolicy",
            Self::StagedGlobalNetworkPolicy => "StagedGlobalNetworkPolicy",
            Self::StagedKubernetesNetworkPolicy => "StagedKubernetesNetworkPolicy",
            Self::IpPool => "IPPool",
            Self::BgpConfiguration => "BGPConfiguration",
            Self::BgpPeer => "BGPPeer",
            Self::HostEndpoint => "HostEndpoint",
            Self::NetworkSet => "NetworkSet",
            Self::GlobalNetworkSet => "GlobalNetworkSet",
            Self::FelixConfiguration => "FelixConfiguration",
            Self::KubeControllersConfiguration => "KubeControllersConfiguration",
            Self::IpamConfig => "IPAMConfig",
            Self::IpReservation => "IPReservation",
            Self::Tier => "Tier",
            Self::CiliumNetworkPolicy => "CiliumNetworkPolicy",
            Self::CiliumClusterwideNetworkPolicy => "CiliumClusterwideNetworkPolicy",
            Self::CiliumCIDRGroup => "CiliumCIDRGroup",
            Self::CiliumLoadBalancerIPPool => "CiliumLoadBalancerIPPool",
            Self::CiliumPodIPPool => "CiliumPodIPPool",
            Self::CiliumL2AnnouncementPolicy => "CiliumL2AnnouncementPolicy",
        }
    }

    fn plural(self) -> &'static str {
        match self {
            Self::Pod => "pods",
            Self::Service => "services",
            Self::ConfigMap => "configmaps",
            Self::Secret => "secrets",
            Self::StatefulSet => "statefulsets",
            Self::DaemonSet => "daemonsets",
            Self::Job => "jobs",
            Self::CronJob => "cronjobs",
            Self::NetworkPolicy => "networkpolicies",
            Self::GlobalNetworkPolicy => "globalnetworkpolicies",
            Self::StagedNetworkPolicy => "stagednetworkpolicies",
            Self::StagedGlobalNetworkPolicy => "stagedglobalnetworkpolicies",
            Self::StagedKubernetesNetworkPolicy => "stagedkubernetesnetworkpolicies",
            Self::IpPool => "ippools",
            Self::BgpConfiguration => "bgpconfigurations",
            Self::BgpPeer => "bgppeers",
            Self::HostEndpoint => "hostendpoints",
            Self::NetworkSet => "networksets",
            Self::GlobalNetworkSet => "globalnetworksets",
            Self::FelixConfiguration => "felixconfigurations",
            Self::KubeControllersConfiguration => "kubecontrollersconfigurations",
            Self::IpamConfig => "ipamconfigs",
            Self::IpReservation => "ipreservations",
            Self::Tier => "tiers",
            Self::CiliumNetworkPolicy => "ciliumnetworkpolicies",
            Self::CiliumClusterwideNetworkPolicy => "ciliumclusterwidenetworkpolicies",
            Self::CiliumCIDRGroup => "ciliumcidrgroups",
            Self::CiliumLoadBalancerIPPool => "ciliumloadbalancerippools",
            Self::CiliumPodIPPool => "ciliumpodippools",
            Self::CiliumL2AnnouncementPolicy => "ciliuml2announcementpolicies",
        }
    }

    fn group_version(self) -> (&'static str, &'static str) {
        match self {
            Self::Pod | Self::Service | Self::ConfigMap | Self::Secret => ("", "v1"),
            Self::StatefulSet | Self::DaemonSet => ("apps", "v1"),
            Self::Job | Self::CronJob => ("batch", "v1"),
            Self::NetworkPolicy
            | Self::GlobalNetworkPolicy
            | Self::StagedNetworkPolicy
            | Self::StagedGlobalNetworkPolicy
            | Self::StagedKubernetesNetworkPolicy
            | Self::IpPool
            | Self::BgpConfiguration
            | Self::BgpPeer
            | Self::HostEndpoint
            | Self::NetworkSet
            | Self::GlobalNetworkSet
            | Self::FelixConfiguration
            | Self::KubeControllersConfiguration
            | Self::IpamConfig
            | Self::IpReservation
            | Self::Tier => ("projectcalico.org", "v3"),
            Self::CiliumNetworkPolicy
            | Self::CiliumClusterwideNetworkPolicy
            | Self::CiliumCIDRGroup
            | Self::CiliumLoadBalancerIPPool => ("cilium.io", "v2"),
            Self::CiliumPodIPPool | Self::CiliumL2AnnouncementPolicy => ("cilium.io", "v2alpha1"),
        }
    }

    /// Fully qualified API version written in the manifest.
    pub fn api_version(self) -> &'static str {
        match self {
            Self::Pod | Self::Service | Self::ConfigMap | Self::Secret => "v1",
            Self::StatefulSet | Self::DaemonSet => "apps/v1",
            Self::Job | Self::CronJob => "batch/v1",
            Self::NetworkPolicy
            | Self::GlobalNetworkPolicy
            | Self::StagedNetworkPolicy
            | Self::StagedGlobalNetworkPolicy
            | Self::StagedKubernetesNetworkPolicy
            | Self::IpPool
            | Self::BgpConfiguration
            | Self::BgpPeer
            | Self::HostEndpoint
            | Self::NetworkSet
            | Self::GlobalNetworkSet
            | Self::FelixConfiguration
            | Self::KubeControllersConfiguration
            | Self::IpamConfig
            | Self::IpReservation
            | Self::Tier => "projectcalico.org/v3",
            Self::CiliumNetworkPolicy
            | Self::CiliumClusterwideNetworkPolicy
            | Self::CiliumCIDRGroup
            | Self::CiliumLoadBalancerIPPool => "cilium.io/v2",
            Self::CiliumPodIPPool | Self::CiliumL2AnnouncementPolicy => "cilium.io/v2alpha1",
        }
    }

    /// Whether the resource lives in a namespace.
    pub fn is_namespaced(self) -> bool {
        !matches!(
            self,
            Self::GlobalNetworkPolicy
                | Self::StagedGlobalNetworkPolicy
                | Self::IpPool
                | Self::BgpConfiguration
                | Self::BgpPeer
                | Self::HostEndpoint
                | Self::GlobalNetworkSet
                | Self::FelixConfiguration
                | Self::KubeControllersConfiguration
                | Self::IpamConfig
                | Self::IpReservation
                | Self::Tier
                | Self::CiliumClusterwideNetworkPolicy
                | Self::CiliumCIDRGroup
                | Self::CiliumLoadBalancerIPPool
                | Self::CiliumPodIPPool
                | Self::CiliumL2AnnouncementPolicy
        )
    }

    /// Whether this is a Calico resource edited through `projectcalico.org/v3`.
    pub fn is_calico(self) -> bool {
        matches!(
            self,
            Self::NetworkPolicy
                | Self::GlobalNetworkPolicy
                | Self::StagedNetworkPolicy
                | Self::StagedGlobalNetworkPolicy
                | Self::StagedKubernetesNetworkPolicy
                | Self::IpPool
                | Self::BgpConfiguration
                | Self::BgpPeer
                | Self::HostEndpoint
                | Self::NetworkSet
                | Self::GlobalNetworkSet
                | Self::FelixConfiguration
                | Self::KubeControllersConfiguration
                | Self::IpamConfig
                | Self::IpReservation
                | Self::Tier
        )
    }

    /// Map a Calico policy kind to its editable manifest kind.
    pub fn from_calico_policy_kind(kind: &str) -> Option<Self> {
        match kind {
            "NetworkPolicy" => Some(Self::NetworkPolicy),
            "GlobalNetworkPolicy" => Some(Self::GlobalNetworkPolicy),
            "StagedNetworkPolicy" => Some(Self::StagedNetworkPolicy),
            "StagedGlobalNetworkPolicy" => Some(Self::StagedGlobalNetworkPolicy),
            "StagedKubernetesNetworkPolicy" => Some(Self::StagedKubernetesNetworkPolicy),
            _ => None,
        }
    }

    /// Whether this is a Cilium resource edited through `cilium.io` CRDs.
    pub fn is_cilium(self) -> bool {
        matches!(
            self,
            Self::CiliumNetworkPolicy
                | Self::CiliumClusterwideNetworkPolicy
                | Self::CiliumCIDRGroup
                | Self::CiliumLoadBalancerIPPool
                | Self::CiliumPodIPPool
                | Self::CiliumL2AnnouncementPolicy
        )
    }

    /// Map a Cilium policy kind to its editable manifest kind.
    pub fn from_cilium_policy_kind(kind: &str) -> Option<Self> {
        match kind {
            "CiliumNetworkPolicy" => Some(Self::CiliumNetworkPolicy),
            "CiliumClusterwideNetworkPolicy" => Some(Self::CiliumClusterwideNetworkPolicy),
            _ => None,
        }
    }

    /// Map any editable Cilium resource kind to its manifest kind.
    pub fn from_cilium_kind(kind: &str) -> Option<Self> {
        match kind {
            "CiliumNetworkPolicy" => Some(Self::CiliumNetworkPolicy),
            "CiliumClusterwideNetworkPolicy" => Some(Self::CiliumClusterwideNetworkPolicy),
            "CiliumCIDRGroup" => Some(Self::CiliumCIDRGroup),
            "CiliumLoadBalancerIPPool" => Some(Self::CiliumLoadBalancerIPPool),
            "CiliumPodIPPool" => Some(Self::CiliumPodIPPool),
            "CiliumL2AnnouncementPolicy" => Some(Self::CiliumL2AnnouncementPolicy),
            _ => None,
        }
    }

    /// Map any Calico resource kind to its editable manifest kind.
    pub fn from_calico_kind(kind: &str) -> Option<Self> {
        match kind {
            "NetworkPolicy" => Some(Self::NetworkPolicy),
            "GlobalNetworkPolicy" => Some(Self::GlobalNetworkPolicy),
            "StagedNetworkPolicy" => Some(Self::StagedNetworkPolicy),
            "StagedGlobalNetworkPolicy" => Some(Self::StagedGlobalNetworkPolicy),
            "StagedKubernetesNetworkPolicy" => Some(Self::StagedKubernetesNetworkPolicy),
            "IPPool" => Some(Self::IpPool),
            "BGPConfiguration" => Some(Self::BgpConfiguration),
            "BGPPeer" => Some(Self::BgpPeer),
            "HostEndpoint" => Some(Self::HostEndpoint),
            "NetworkSet" => Some(Self::NetworkSet),
            "GlobalNetworkSet" => Some(Self::GlobalNetworkSet),
            "FelixConfiguration" => Some(Self::FelixConfiguration),
            "KubeControllersConfiguration" => Some(Self::KubeControllersConfiguration),
            "IPAMConfig" => Some(Self::IpamConfig),
            "IPReservation" => Some(Self::IpReservation),
            "Tier" => Some(Self::Tier),
            _ => None,
        }
    }

    /// Whether new objects of this kind can be created and deleted from the UI.
    pub fn supports_create(self) -> bool {
        !matches!(self, Self::Pod | Self::Service)
    }

    /// Whether this kind can be deleted from the UI.
    pub fn supports_delete(self) -> bool {
        self.supports_create()
    }
}

/// Human-readable reference used in dialogs, toasts and button keys.
pub fn resource_ref(kind: EditableKind, namespace: &str, name: &str) -> String {
    if kind.is_namespaced() {
        format!("{namespace}/{name}")
    } else {
        name.to_owned()
    }
}

#[derive(Debug, Clone)]
pub struct Snapshot {
    pub yaml: String,
    pub version: String,
}

/// A reviewed edit, including the exact patch submitted on confirmation.
#[derive(Debug, Clone)]
pub struct ManifestEditPreview {
    pub kind: EditableKind,
    pub namespace: String,
    pub name: String,
    pub diff: String,
    /// A create preview posts a new object instead of patching an existing one.
    pub creating: bool,
    /// Operational risks that require explicit acknowledgment before apply.
    pub warnings: Vec<String>,
    /// Human-readable summary of the fields and object touched by this change.
    pub impact: Vec<String>,
    payload: serde_json::Value,
}

impl ManifestEditPreview {
    #[cfg(test)]
    pub(crate) fn for_test(kind: EditableKind, namespace: &str, name: &str, diff: &str) -> Self {
        Self {
            kind,
            namespace: namespace.into(),
            name: name.into(),
            diff: diff.into(),
            creating: false,
            warnings: Vec::new(),
            impact: Vec::new(),
            payload: serde_json::Value::Null,
        }
    }

    #[cfg(test)]
    pub(crate) fn for_create_test(
        kind: EditableKind,
        namespace: &str,
        name: &str,
        diff: &str,
    ) -> Self {
        Self {
            kind,
            namespace: namespace.into(),
            name: name.into(),
            diff: diff.into(),
            creating: true,
            warnings: Vec::new(),
            impact: Vec::new(),
            payload: serde_json::Value::Null,
        }
    }
}

/// The resource that a confirmed create or edit was applied to.
#[derive(Debug, Clone)]
pub struct AppliedManifest {
    pub kind: EditableKind,
    pub namespace: String,
    pub name: String,
    pub creating: bool,
}

/// A reviewed delete, including the live object that would be removed.
#[derive(Debug, Clone)]
pub struct ManifestDeletePreview {
    pub kind: EditableKind,
    pub namespace: String,
    pub name: String,
    pub yaml: String,
    pub warnings: Vec<String>,
    pub impact: Vec<String>,
}

/// Starting manifest for a new editable resource.
pub fn create_template(kind: EditableKind, namespace: &str) -> String {
    let body = match kind {
        EditableKind::ConfigMap => "data:\n  key: value\n",
        EditableKind::Secret => "type: Opaque\nstringData:\n  key: value\n",
        EditableKind::StatefulSet => {
            "spec:\n  serviceName: app\n  replicas: 1\n  selector:\n    matchLabels:\n      app: app\n  template:\n    metadata:\n      labels:\n        app: app\n    spec:\n      containers:\n        - name: app\n          image: nginx:1.27\n"
        }
        EditableKind::DaemonSet => {
            "spec:\n  selector:\n    matchLabels:\n      app: app\n  template:\n    metadata:\n      labels:\n        app: app\n    spec:\n      containers:\n        - name: app\n          image: nginx:1.27\n"
        }
        EditableKind::Job => {
            "spec:\n  template:\n    spec:\n      restartPolicy: Never\n      containers:\n        - name: job\n          image: busybox:1.36\n          command: [\"sh\", \"-c\", \"echo done\"]\n"
        }
        EditableKind::CronJob => {
            "spec:\n  schedule: \"*/5 * * * *\"\n  jobTemplate:\n    spec:\n      template:\n        spec:\n          restartPolicy: Never\n          containers:\n            - name: job\n              image: busybox:1.36\n              command: [\"sh\", \"-c\", \"echo done\"]\n"
        }
        EditableKind::NetworkPolicy
        | EditableKind::GlobalNetworkPolicy
        | EditableKind::StagedNetworkPolicy
        | EditableKind::StagedGlobalNetworkPolicy
        | EditableKind::StagedKubernetesNetworkPolicy => {
            "spec:\n  selector: all()\n  types:\n    - Ingress\n  ingress:\n    - action: Allow\n"
        }
        EditableKind::IpPool => {
            "spec:\n  cidr: 10.0.0.0/16\n  blockSize: 26\n  natOutgoing: true\n"
        }
        EditableKind::BgpConfiguration => "spec:\n  asNumber: 64512\n",
        EditableKind::BgpPeer => "spec:\n  peerIP: 192.0.2.1\n  asNumber: 64512\n",
        EditableKind::HostEndpoint => "spec:\n  node: node-1\n  interfaceName: eth0\n",
        EditableKind::NetworkSet | EditableKind::GlobalNetworkSet => {
            "spec:\n  nets:\n    - 10.0.0.0/24\n"
        }
        EditableKind::FelixConfiguration => "spec:\n  logSeverityScreen: Info\n",
        EditableKind::KubeControllersConfiguration => "spec: {}\n",
        EditableKind::IpamConfig => "spec:\n  strictAffinity: false\n  autoAllocateBlocks: true\n",
        EditableKind::IpReservation => "spec:\n  reservedCIDRs:\n    - 10.0.0.1/32\n",
        EditableKind::Tier => "spec:\n  order: 500\n",
        EditableKind::CiliumNetworkPolicy | EditableKind::CiliumClusterwideNetworkPolicy => {
            "spec:\n  endpointSelector:\n    matchLabels:\n      app: app\n  ingress:\n    - fromEndpoints:\n        - matchLabels:\n            app: client\n"
        }
        EditableKind::CiliumCIDRGroup => "spec:\n  externalCIDRs:\n    - 10.0.0.0/24\n",
        EditableKind::CiliumLoadBalancerIPPool => "spec:\n  blocks:\n    - cidr: 192.0.2.0/24\n",
        EditableKind::CiliumPodIPPool => {
            "spec:\n  ipv4:\n    cidrs:\n      - 10.0.0.0/16\n    maskSize: 24\n"
        }
        EditableKind::CiliumL2AnnouncementPolicy => {
            "spec:\n  interfaces:\n    - eth0\n  loadBalancerIPs: true\n  externalIPs: false\n"
        }
        EditableKind::Pod | EditableKind::Service => return String::new(),
    };
    if kind.is_namespaced() {
        format!(
            "apiVersion: {}\nkind: {}\nmetadata:\n  name: \"\"\n  namespace: {namespace}\n{body}",
            kind.api_version(),
            kind.label()
        )
    } else {
        format!(
            "apiVersion: {}\nkind: {}\nmetadata:\n  name: \"\"\n{body}",
            kind.api_version(),
            kind.label()
        )
    }
}

impl KubeClient {
    fn editable_api(&self, kind: EditableKind, namespace: &str) -> Api<DynamicObject> {
        let (group, version) = kind.group_version();
        let resource = ApiResource {
            group: group.into(),
            version: version.into(),
            api_version: kind.api_version().into(),
            kind: kind.label().into(),
            plural: kind.plural().into(),
        };
        if kind.is_namespaced() {
            Api::namespaced_with(self.client().clone(), namespace, &resource)
        } else {
            Api::all_with(self.client().clone(), &resource)
        }
    }

    /// Keep the version outside the editable YAML for both patch requests.
    #[instrument(skip(self))]
    pub async fn get_editable_manifest(
        &self,
        kind: EditableKind,
        namespace: &str,
        name: &str,
    ) -> Result<Snapshot> {
        let api = self.editable_api(kind, namespace);
        let object = api
            .get(name)
            .await
            .map_err(|error| api_error(kind, error))?;
        let version = object
            .resource_version()
            .ok_or_else(|| Error::InvalidResource("Missing resourceVersion".into()))?;
        let yaml = editable_yaml(object)?;
        Ok(Snapshot { yaml, version })
    }

    #[instrument(skip(self, yaml, original))]
    pub async fn preview_manifest_edit(
        &self,
        kind: EditableKind,
        namespace: &str,
        name: &str,
        original: &Snapshot,
        yaml: &str,
    ) -> Result<ManifestEditPreview> {
        let (name, mut edited) = parse_manifest_edit(kind, namespace, name, yaml)?;
        validate_calico_object(kind, &edited)?;
        validate_cilium_object(kind, &edited)?;
        let (_, before) = parse_manifest_edit(kind, namespace, &name, &original.yaml)?;
        // Remove individual annotations, preserving hidden kubectl bookkeeping.
        if before["metadata"]["annotations"].is_object()
            && edited["metadata"]["annotations"].is_null()
        {
            edited["metadata"]["annotations"] = json!({});
        }
        let mut patch = merge_delta(&before, &edited);
        patch["metadata"]["resourceVersion"] = original.version.clone().into();
        let proposed = self
            .editable_api(kind, namespace)
            .patch(&name, &apply_params().dry_run(), &Patch::Merge(&patch))
            .await
            .map_err(|error| api_error(kind, error))?;
        let before = &original.yaml;
        let after = editable_yaml(proposed)?;
        let diff = similar::TextDiff::from_lines(before, &after)
            .unified_diff()
            .context_radius(3)
            .header("live", "dry-run")
            .to_string();
        let mut warnings = calico_warnings(kind, &name);
        warnings.extend(cilium_warnings(kind, &name, &edited));
        let impact = change_impact(kind, namespace, &name, &patch, false);
        Ok(ManifestEditPreview {
            kind,
            namespace: namespace.into(),
            name,
            diff,
            creating: false,
            warnings,
            impact,
            payload: patch,
        })
    }

    /// Validate a new manifest with a dry-run create and review what will be created.
    #[instrument(skip(self, yaml))]
    pub async fn preview_manifest_create(
        &self,
        kind: EditableKind,
        namespace: &str,
        yaml: &str,
    ) -> Result<ManifestEditPreview> {
        if !kind.supports_create() {
            return Err(Error::InvalidResource(format!(
                "Creating {} is not supported",
                kind.label()
            )));
        }
        let (name, object) = parse_manifest_create(kind, namespace, yaml)?;
        validate_calico_object(kind, &object)?;
        validate_cilium_object(kind, &object)?;
        let dynamic = dynamic_object(object.clone())?;
        let proposed = self
            .editable_api(kind, namespace)
            .create(
                &PostParams {
                    dry_run: true,
                    ..Default::default()
                },
                &dynamic,
            )
            .await
            .map_err(|error| api_error(kind, error))?;
        let after = editable_yaml(proposed)?;
        let diff = similar::TextDiff::from_lines("", &after)
            .unified_diff()
            .context_radius(3)
            .header("new", "dry-run")
            .to_string();
        let mut warnings = calico_warnings(kind, &name);
        warnings.extend(cilium_warnings(kind, &name, &object));
        let impact = change_impact(kind, namespace, &name, &object, true);
        Ok(ManifestEditPreview {
            kind,
            namespace: namespace.into(),
            name,
            diff,
            creating: true,
            warnings,
            impact,
            payload: object,
        })
    }

    /// Submit the exact patch or new object that was previewed.
    ///
    /// An edit's `resourceVersion` turns a concurrent change into a conflict,
    /// and a create is a POST so it can never overwrite an existing object.
    #[instrument(skip(self, preview))]
    pub async fn apply_manifest_edit(
        &self,
        preview: ManifestEditPreview,
    ) -> Result<AppliedManifest> {
        let api = self.editable_api(preview.kind, &preview.namespace);
        if preview.creating {
            let object = dynamic_object(preview.payload)?;
            api.create(&PostParams::default(), &object)
                .await
                .map_err(|error| api_error(preview.kind, error))?;
        } else {
            api.patch(
                &preview.name,
                &apply_params(),
                &Patch::Merge(&preview.payload),
            )
            .await
            .map_err(|error| api_error(preview.kind, error))?;
        }
        Ok(AppliedManifest {
            kind: preview.kind,
            namespace: preview.namespace,
            name: preview.name,
            creating: preview.creating,
        })
    }

    /// Delete one object with Kubernetes' default propagation policy.
    #[instrument(skip(self))]
    pub async fn delete_resource(
        &self,
        kind: EditableKind,
        namespace: &str,
        name: &str,
    ) -> Result<()> {
        if !kind.supports_delete() {
            return Err(Error::InvalidResource(format!(
                "Deleting {} is not supported",
                kind.label()
            )));
        }
        self.editable_api(kind, namespace)
            .delete(name, &DeleteParams::default())
            .await
            .map_err(|error| api_error(kind, error))?;
        Ok(())
    }

    /// Fetch the live object and ask the API server to dry-run its deletion.
    #[instrument(skip(self))]
    pub async fn preview_delete_resource(
        &self,
        kind: EditableKind,
        namespace: &str,
        name: &str,
    ) -> Result<ManifestDeletePreview> {
        if !kind.supports_delete() {
            return Err(Error::InvalidResource(format!(
                "Deleting {} is not supported",
                kind.label()
            )));
        }
        let snapshot = self.get_editable_manifest(kind, namespace, name).await?;
        self.editable_api(kind, namespace)
            .delete(
                name,
                &DeleteParams {
                    dry_run: true,
                    ..Default::default()
                },
            )
            .await
            .map_err(|error| api_error(kind, error))?;
        let mut warnings = calico_delete_warnings(kind, name);
        warnings.extend(cilium_delete_warnings(kind, name));
        let impact = vec![
            format!("Deletes {} {}", kind.label(), resource_ref(kind, namespace, name)),
            "Kubernetes removes the object with the default propagation policy; this cannot be undone."
                .into(),
        ];
        Ok(ManifestDeletePreview {
            kind,
            namespace: namespace.into(),
            name: name.into(),
            yaml: snapshot.yaml,
            warnings,
            impact,
        })
    }
}

/// Parse an IPv4/IPv6 CIDR into `(is_ipv4, network_address, prefix_length)`.
fn parse_cidr(cidr: &str) -> Option<(bool, u128, u8)> {
    let (address, prefix) = cidr.split_once('/')?;
    let address: std::net::IpAddr = address.parse().ok()?;
    let prefix: u8 = prefix.parse().ok()?;
    let (is_v4, bits, value) = match address {
        std::net::IpAddr::V4(ip) => (true, 32, u32::from(ip) as u128),
        std::net::IpAddr::V6(ip) => (false, 128, u128::from(ip)),
    };
    if prefix > bits {
        return None;
    }
    Some((is_v4, value, prefix))
}

/// Whether two IPv4/IPv6 CIDRs overlap.
pub fn cidr_overlaps(left: &str, right: &str) -> bool {
    let (Some((left_v4, left_addr, left_prefix)), Some((right_v4, right_addr, right_prefix))) =
        (parse_cidr(left), parse_cidr(right))
    else {
        return false;
    };
    if left_v4 != right_v4 {
        return false;
    }
    let bits = if left_v4 { 32u32 } else { 128u32 };
    let prefix = left_prefix.min(right_prefix) as u32;
    let mask = if prefix == 0 {
        0
    } else {
        let all = if bits == 128 {
            u128::MAX
        } else {
            (1u128 << bits) - 1
        };
        let host_bits = bits - prefix;
        let host = (1u128 << host_bits) - 1;
        all ^ host
    };
    (left_addr & mask) == (right_addr & mask)
}

/// Validate Calico-specific fields before a dry-run request is sent.
fn validate_calico_object(kind: EditableKind, object: &Value) -> Result<()> {
    if !kind.is_calico() {
        return Ok(());
    }
    let spec = &object["spec"];
    match kind {
        EditableKind::IpPool => {
            let cidr = spec["cidr"]
                .as_str()
                .ok_or_else(|| Error::InvalidResource("IPPool spec.cidr is required".into()))?;
            let (is_v4, _, prefix) = parse_cidr(cidr).ok_or_else(|| {
                Error::InvalidResource(format!("Invalid IPPool spec.cidr: {cidr}"))
            })?;
            if let Some(block_size) = spec.get("blockSize")
                && !block_size.is_null()
            {
                let block_size = block_size.as_i64().ok_or_else(|| {
                    Error::InvalidResource("IPPool spec.blockSize must be an integer".into())
                })?;
                let (min, max) = if is_v4 { (20, 32) } else { (116, 128) };
                if block_size < min || block_size > max || (block_size as u8) < prefix {
                    return Err(Error::InvalidResource(format!(
                        "IPPool spec.blockSize {block_size} is invalid for {cidr} (expected {min}..={max} and >= prefix /{prefix})"
                    )));
                }
            }
        }
        EditableKind::BgpConfiguration | EditableKind::BgpPeer => {
            if let Some(asn) = spec.get("asNumber")
                && !asn.is_null()
            {
                let asn = asn.as_i64().ok_or_else(|| {
                    Error::InvalidResource("BGP spec.asNumber must be an integer".into())
                })?;
                if !(1..=4_294_967_295).contains(&asn) {
                    return Err(Error::InvalidResource(format!(
                        "BGP spec.asNumber {asn} is outside 1..=4294967295"
                    )));
                }
            }
            if kind == EditableKind::BgpPeer
                && let Some(peer_ip) = spec.get("peerIP")
                && !peer_ip.is_null()
            {
                let peer_ip = peer_ip.as_str().ok_or_else(|| {
                    Error::InvalidResource("BGPPeer spec.peerIP must be an IP address".into())
                })?;
                if peer_ip.parse::<std::net::IpAddr>().is_err() {
                    return Err(Error::InvalidResource(format!(
                        "Invalid BGPPeer spec.peerIP: {peer_ip}"
                    )));
                }
            }
        }
        _ => {}
    }
    Ok(())
}

/// Validate Cilium-specific fields before a dry-run request is sent.
///
/// The API dry-run remains the source of truth for the full CRD schema; these
/// checks catch common mistakes early with a clear message.
fn validate_cilium_object(kind: EditableKind, object: &Value) -> Result<()> {
    if !kind.is_cilium() {
        return Ok(());
    }
    let spec = object.get("spec");
    match kind {
        EditableKind::CiliumNetworkPolicy | EditableKind::CiliumClusterwideNetworkPolicy => {
            validate_cilium_policy_rules(kind, object)?;
        }
        EditableKind::CiliumCIDRGroup => {
            let spec = require_object(kind, "spec", spec)?;
            let cidrs = spec
                .get("externalCIDRs")
                .ok_or_else(|| invalid(kind, "spec.externalCIDRs is required"))?;
            let cidrs = cidrs
                .as_array()
                .ok_or_else(|| invalid(kind, "spec.externalCIDRs must be a list"))?;
            for (index, cidr) in cidrs.iter().enumerate() {
                let cidr = cidr.as_str().ok_or_else(|| {
                    invalid(
                        kind,
                        format!("spec.externalCIDRs[{index}] must be a CIDR string"),
                    )
                })?;
                if parse_cidr(cidr).is_none() {
                    return Err(invalid(
                        kind,
                        format!("Invalid spec.externalCIDRs[{index}] CIDR: {cidr}"),
                    ));
                }
            }
        }
        EditableKind::CiliumLoadBalancerIPPool => {
            let spec = require_object(kind, "spec", spec)?;
            if let Some(mode) = spec.get("allowFirstLastIPs")
                && !mode.is_null()
                && !matches!(mode.as_str(), Some("Yes" | "No"))
            {
                return Err(invalid(kind, "spec.allowFirstLastIPs must be Yes or No"));
            }
            if let Some(disabled) = spec.get("disabled")
                && !disabled.is_null()
                && !disabled.is_boolean()
            {
                return Err(invalid(kind, "spec.disabled must be a boolean"));
            }
            if let Some(blocks) = spec.get("blocks")
                && !blocks.is_null()
            {
                let blocks = blocks
                    .as_array()
                    .ok_or_else(|| invalid(kind, "spec.blocks must be a list"))?;
                for (index, block) in blocks.iter().enumerate() {
                    if !block.is_object() {
                        return Err(invalid(
                            kind,
                            format!("spec.blocks[{index}] must be an object"),
                        ));
                    }
                    for key in ["cidr", "start", "stop"] {
                        let Some(value) = block.get(key) else {
                            continue;
                        };
                        if value.is_null() {
                            continue;
                        }
                        let value = value.as_str().ok_or_else(|| {
                            invalid(kind, format!("spec.blocks[{index}].{key} must be a string"))
                        })?;
                        let valid = if key == "cidr" {
                            parse_cidr(value).is_some()
                        } else {
                            value.parse::<std::net::IpAddr>().is_ok()
                        };
                        if !valid {
                            return Err(invalid(
                                kind,
                                format!("Invalid spec.blocks[{index}].{key}: {value}"),
                            ));
                        }
                    }
                }
            }
        }
        EditableKind::CiliumPodIPPool => {
            let spec = require_object(kind, "spec", spec)?;
            let mut families = 0;
            for (family, is_v4, max_mask) in [("ipv4", true, 32i64), ("ipv6", false, 128i64)] {
                let Some(block) = spec.get(family) else {
                    continue;
                };
                if block.is_null() {
                    continue;
                }
                families += 1;
                let block = block
                    .as_object()
                    .ok_or_else(|| invalid(kind, format!("spec.{family} must be an object")))?;
                let cidrs = block
                    .get("cidrs")
                    .and_then(Value::as_array)
                    .filter(|cidrs| !cidrs.is_empty())
                    .ok_or_else(|| {
                        invalid(
                            kind,
                            format!("spec.{family}.cidrs must be a non-empty list"),
                        )
                    })?;
                let mut prefixes = Vec::with_capacity(cidrs.len());
                for (index, cidr) in cidrs.iter().enumerate() {
                    let cidr = cidr.as_str().ok_or_else(|| {
                        invalid(
                            kind,
                            format!("spec.{family}.cidrs[{index}] must be a CIDR string"),
                        )
                    })?;
                    let (actual_v4, _, prefix) = parse_cidr(cidr).ok_or_else(|| {
                        invalid(
                            kind,
                            format!("Invalid spec.{family}.cidrs[{index}] CIDR: {cidr}"),
                        )
                    })?;
                    if actual_v4 != is_v4 {
                        return Err(invalid(
                            kind,
                            format!("spec.{family}.cidrs[{index}] has the wrong IP family: {cidr}"),
                        ));
                    }
                    prefixes.push((index, prefix));
                }
                let mask_size = block
                    .get("maskSize")
                    .and_then(Value::as_i64)
                    .ok_or_else(|| {
                        invalid(kind, format!("spec.{family}.maskSize must be an integer"))
                    })?;
                if !(1..=max_mask).contains(&mask_size) {
                    return Err(invalid(
                        kind,
                        format!("spec.{family}.maskSize {mask_size} is outside 1..={max_mask}"),
                    ));
                }
                for (index, prefix) in prefixes {
                    if mask_size < i64::from(prefix) {
                        return Err(invalid(
                            kind,
                            format!(
                                "spec.{family}.maskSize {mask_size} is smaller than spec.{family}.cidrs[{index}] prefix /{prefix}"
                            ),
                        ));
                    }
                }
            }
            if families == 0 {
                return Err(invalid(kind, "spec requires ipv4 or ipv6"));
            }
            for key in ["allowFirstIP", "allowLastIP"] {
                if let Some(value) = spec.get(key)
                    && !value.is_null()
                    && !value.is_boolean()
                {
                    return Err(invalid(kind, format!("spec.{key} must be a boolean")));
                }
            }
        }
        EditableKind::CiliumL2AnnouncementPolicy => {
            let spec = require_object(kind, "spec", spec)?;
            if let Some(interfaces) = spec.get("interfaces")
                && !interfaces.is_null()
            {
                let interfaces = interfaces
                    .as_array()
                    .ok_or_else(|| invalid(kind, "spec.interfaces must be a list"))?;
                if interfaces.iter().any(|value| !value.is_string()) {
                    return Err(invalid(kind, "spec.interfaces must contain only strings"));
                }
            }
            for key in ["loadBalancerIPs", "externalIPs"] {
                if let Some(value) = spec.get(key)
                    && !value.is_null()
                    && !value.is_boolean()
                {
                    return Err(invalid(kind, format!("spec.{key} must be a boolean")));
                }
            }
        }
        _ => {}
    }
    Ok(())
}

fn invalid(kind: EditableKind, message: impl std::fmt::Display) -> Error {
    Error::InvalidResource(format!("{} {message}", kind.label()))
}

fn require_object<'a>(
    kind: EditableKind,
    field: &str,
    value: Option<&'a Value>,
) -> Result<&'a serde_json::Map<String, Value>> {
    value
        .and_then(Value::as_object)
        .ok_or_else(|| invalid(kind, format!("{field} must be an object")))
}

fn validate_cilium_policy_rules(kind: EditableKind, object: &Value) -> Result<()> {
    let spec = object.get("spec").filter(|value| !value.is_null());
    let specs = object.get("specs").filter(|value| !value.is_null());
    if spec.is_none() && specs.is_none() {
        return Err(invalid(kind, "requires spec or specs"));
    }
    let mut rules: Vec<(String, &Value)> = Vec::new();
    if let Some(spec) = spec {
        rules.push(("spec".into(), spec));
    }
    if let Some(specs) = specs {
        let list = specs
            .as_array()
            .ok_or_else(|| invalid(kind, "specs must be a list"))?;
        if spec.is_none() && list.is_empty() {
            return Err(invalid(kind, "specs must not be empty when spec is absent"));
        }
        for (index, rule) in list.iter().enumerate() {
            rules.push((format!("specs[{index}]"), rule));
        }
    }
    for (path, rule) in rules {
        let rule = rule
            .as_object()
            .ok_or_else(|| invalid(kind, format!("{path} must be an object")))?;
        let has_selector = ["endpointSelector", "nodeSelector"]
            .iter()
            .any(|key| rule.get(*key).is_some_and(Value::is_object));
        if !has_selector {
            return Err(invalid(
                kind,
                format!("{path} requires endpointSelector or nodeSelector"),
            ));
        }
        let has_direction = ["ingress", "egress", "ingressDeny", "egressDeny"]
            .iter()
            .any(|key| rule.contains_key(*key));
        if !has_direction {
            return Err(invalid(
                kind,
                format!("{path} requires ingress, egress, ingressDeny or egressDeny"),
            ));
        }
        for key in ["ingress", "egress", "ingressDeny", "egressDeny"] {
            if let Some(value) = rule.get(key)
                && !value.is_null()
            {
                let list = value
                    .as_array()
                    .ok_or_else(|| invalid(kind, format!("{path}.{key} must be a list")))?;
                if list.iter().any(|entry| !entry.is_object()) {
                    return Err(invalid(
                        kind,
                        format!("{path}.{key} must contain rule objects"),
                    ));
                }
            }
        }
    }
    Ok(())
}

/// Validate a manifest before the UI dispatches a dry-run request.
pub fn validate_manifest_yaml(kind: EditableKind, namespace: &str, yaml: &str) -> Result<()> {
    let (_, object) = parse_manifest_create(kind, namespace, yaml)?;
    validate_calico_object(kind, &object)?;
    validate_cilium_object(kind, &object)
}

fn calico_warnings(kind: EditableKind, name: &str) -> Vec<String> {
    match kind {
        EditableKind::IpPool if name.starts_with("default-") => vec![
            "Default IP pool: changing it can affect pod IP allocation and routing cluster-wide."
                .into(),
        ],
        EditableKind::IpPool => vec![
            "IP pool changes can affect pod IP allocation, routing and existing IPAM blocks."
                .into(),
        ],
        EditableKind::GlobalNetworkPolicy | EditableKind::StagedGlobalNetworkPolicy => vec![
            "Global network policy applies cluster-wide across all namespaces and host endpoints. Review selectors and rule order carefully."
                .into(),
        ],
        EditableKind::BgpConfiguration | EditableKind::BgpPeer => vec![
            "BGP changes can disrupt node-to-node routing and peer sessions. Verify AS numbers, peer IPs and mesh settings."
                .into(),
        ],
        _ => Vec::new(),
    }
}

fn cilium_warnings(kind: EditableKind, _name: &str, object: &Value) -> Vec<String> {
    let mut warnings = match kind {
        EditableKind::CiliumNetworkPolicy => vec![
            "Cilium network policy changes can alter traffic enforcement for matching endpoints. Review selectors, rule order, deny rules and default-deny settings."
                .into(),
        ],
        EditableKind::CiliumClusterwideNetworkPolicy => vec![
            "Cluster-wide Cilium network policy applies across all namespaces. Review selectors, rule order, deny rules and default-deny settings carefully."
                .into(),
        ],
        EditableKind::CiliumCIDRGroup => vec![
            "CIDR group changes affect every policy that references this group.".into(),
        ],
        EditableKind::CiliumLoadBalancerIPPool => vec![
            "Load balancer IP pool changes can affect Service IP allocation and existing announcements."
                .into(),
        ],
        EditableKind::CiliumPodIPPool => vec![
            "Pod IP pool changes can affect pod IP allocation and may strand existing addresses."
                .into(),
        ],
        EditableKind::CiliumL2AnnouncementPolicy => vec![
            "L2 announcement policy changes can affect Service reachability on the network.".into(),
        ],
        _ => Vec::new(),
    };
    if !kind.is_cilium() {
        return warnings;
    }
    let spec = object.get("spec").filter(|value| value.is_object());
    match kind {
        EditableKind::CiliumNetworkPolicy | EditableKind::CiliumClusterwideNetworkPolicy => {
            let mut specs: Vec<&Value> = Vec::new();
            if let Some(spec) = spec {
                specs.push(spec);
            }
            if let Some(list) = object.get("specs").and_then(Value::as_array) {
                specs.extend(list.iter());
            }
            let mut empty_selector = false;
            let mut disabled_directions = Vec::new();
            for rule in specs.into_iter().filter(|rule| rule.is_object()) {
                let selector = rule.get("endpointSelector");
                let has_node_selector = rule
                    .get("nodeSelector")
                    .is_some_and(|value| !value.is_null());
                if !has_node_selector
                    && selector
                        .and_then(Value::as_object)
                        .is_some_and(serde_json::Map::is_empty)
                {
                    empty_selector = true;
                }
                if let Some(enable) = rule.get("enableDefaultDeny").and_then(Value::as_object) {
                    for direction in ["ingress", "egress"] {
                        if enable.get(direction) == Some(&Value::Bool(false))
                            && !disabled_directions.contains(&direction)
                        {
                            disabled_directions.push(direction);
                        }
                    }
                }
            }
            if empty_selector {
                warnings.push(
                    "A policy spec has an empty endpointSelector and selects every endpoint in scope."
                        .into(),
                );
            }
            if !disabled_directions.is_empty() {
                warnings.push(format!(
                    "Policy explicitly disables default-deny for {}; unmatched traffic in that direction may be allowed.",
                    disabled_directions.join(" and ")
                ));
            }
        }
        EditableKind::CiliumCIDRGroup => {
            if let Some(spec) = spec
                && spec
                    .get("externalCIDRs")
                    .and_then(Value::as_array)
                    .is_none_or(|cidrs| cidrs.is_empty())
            {
                warnings.push(
                    "CIDR group has no externalCIDRs; rules referencing it match no CIDRs.".into(),
                );
            }
        }
        EditableKind::CiliumLoadBalancerIPPool => {
            if let Some(spec) = spec {
                if spec
                    .get("blocks")
                    .and_then(Value::as_array)
                    .is_none_or(|blocks| blocks.is_empty())
                {
                    warnings.push(
                        "Load balancer IP pool defines no blocks; it will not allocate addresses."
                            .into(),
                    );
                }
                if spec.get("allowFirstLastIPs").and_then(Value::as_str) == Some("Yes") {
                    warnings.push(
                        "allowFirstLastIPs is Yes; network, broadcast or reserved addresses in pool blocks may be allocated."
                            .into(),
                    );
                }
                if spec.get("disabled").and_then(Value::as_bool) == Some(true) {
                    warnings.push(
                        "Pool is disabled; no addresses will be allocated while disabled.".into(),
                    );
                }
            }
        }
        EditableKind::CiliumPodIPPool => {
            if let Some(spec) = spec
                && (spec.get("allowFirstIP").and_then(Value::as_bool) == Some(true)
                    || spec.get("allowLastIP").and_then(Value::as_bool) == Some(true))
            {
                warnings.push(
                    "allowFirstIP or allowLastIP is enabled; network or broadcast addresses may be assigned to pods."
                        .into(),
                );
            }
        }
        EditableKind::CiliumL2AnnouncementPolicy => {
            if let Some(spec) = spec
                && spec.get("loadBalancerIPs").and_then(Value::as_bool) == Some(false)
                && spec.get("externalIPs").and_then(Value::as_bool) == Some(false)
            {
                warnings.push(
                    "L2 announcement policy disables both loadBalancerIPs and externalIPs; it will not announce any addresses."
                        .into(),
                );
            }
        }
        _ => {}
    }
    warnings
}

fn cilium_delete_warnings(kind: EditableKind, _name: &str) -> Vec<String> {
    match kind {
        EditableKind::CiliumNetworkPolicy => vec![
            "Deleting a Cilium network policy removes its ingress/egress enforcement for matching endpoints."
                .into(),
        ],
        EditableKind::CiliumClusterwideNetworkPolicy => vec![
            "Deleting a cluster-wide Cilium network policy removes cluster-wide rules immediately."
                .into(),
        ],
        EditableKind::CiliumCIDRGroup => vec![
            "Deleting a CIDR group can break policies that reference it.".into(),
        ],
        EditableKind::CiliumLoadBalancerIPPool => vec![
            "Deleting a load balancer IP pool can stop Service IP allocation and affect existing Services."
                .into(),
        ],
        EditableKind::CiliumPodIPPool => vec![
            "Deleting a pod IP pool can strand pod IPs and break allocation for pods using it."
                .into(),
        ],
        EditableKind::CiliumL2AnnouncementPolicy => vec![
            "Deleting an L2 announcement policy can withdraw Service announcements and affect reachability."
                .into(),
        ],
        _ => Vec::new(),
    }
}

fn calico_delete_warnings(kind: EditableKind, name: &str) -> Vec<String> {
    match kind {
        EditableKind::IpPool if name.starts_with("default-") => vec![
            "Deleting the default IP pool can stop new pod IP allocation and disrupt existing workloads."
                .into(),
        ],
        EditableKind::IpPool => vec![
            "Deleting an IP pool can break IPAM for pods using its addresses or orphan its IPAM blocks."
                .into(),
        ],
        EditableKind::GlobalNetworkPolicy | EditableKind::StagedGlobalNetworkPolicy => vec![
            "Deleting a global policy removes cluster-wide ingress/egress enforcement immediately."
                .into(),
        ],
        EditableKind::BgpConfiguration | EditableKind::BgpPeer => vec![
            "Deleting BGP configuration can interrupt routing and active BGP sessions.".into(),
        ],
        EditableKind::Tier => vec![
            "Deleting a tier can remove or break policies associated with that tier.".into(),
        ],
        _ => Vec::new(),
    }
}

fn collect_change_paths(value: &Value, prefix: &str, out: &mut Vec<String>) {
    if let Some(map) = value.as_object() {
        if map.is_empty() {
            if !prefix.is_empty() {
                out.push(prefix.to_owned());
            }
            return;
        }
        for (key, child) in map {
            let path = if prefix.is_empty() {
                key.clone()
            } else {
                format!("{prefix}.{key}")
            };
            if child.is_object() {
                collect_change_paths(child, &path, out);
            } else if child.is_null() {
                out.push(format!("remove {path}"));
            } else {
                out.push(path);
            }
        }
    } else if !prefix.is_empty() {
        out.push(prefix.to_owned());
    }
}

fn change_impact(
    kind: EditableKind,
    namespace: &str,
    name: &str,
    change: &Value,
    creating: bool,
) -> Vec<String> {
    let mut fields = Vec::new();
    for (key, value) in change.as_object().into_iter().flatten() {
        if matches!(key.as_str(), "metadata" | "apiVersion" | "kind") {
            continue;
        }
        collect_change_paths(value, key, &mut fields);
    }
    let mut impact = vec![format!(
        "{} {} {}",
        if creating { "Creates" } else { "Updates" },
        kind.label(),
        resource_ref(kind, namespace, name)
    )];
    if fields.is_empty() {
        impact.push("No spec or data fields change.".into());
    } else {
        let shown = fields.len().min(12);
        let mut list = fields[..shown].join(", ");
        if fields.len() > shown {
            list.push_str(&format!(" … (+{} more)", fields.len() - shown));
        }
        impact.push(format!("Fields: {list}"));
    }
    impact
}

fn api_error(kind: EditableKind, error: kube::Error) -> Error {
    if kind.is_calico() {
        match &error {
            kube::Error::Api(status) if status.code == 404 => {
                return Error::NotFound(format!(
                    "projectcalico.org/v3 {} is unavailable or the object was not found (404). Check the Calico API server or native v3 CRDs and the resource name.",
                    kind.label()
                ));
            }
            kube::Error::Api(status) if status.code == 403 => {
                return Error::NotPermitted(format!(
                    "projectcalico.org/v3 {} is forbidden (403). Check RBAC for projectcalico.org.",
                    kind.label()
                ));
            }
            _ => {}
        }
    } else if kind.is_cilium() {
        match &error {
            kube::Error::Api(status) if status.code == 404 => {
                return Error::NotFound(format!(
                    "{} {} is unavailable or the object was not found (404). Check the Cilium CRDs and the resource name.",
                    kind.api_version(),
                    kind.label()
                ));
            }
            kube::Error::Api(status) if status.code == 403 => {
                return Error::NotPermitted(format!(
                    "{} {} is forbidden (403). Check RBAC for cilium.io.",
                    kind.api_version(),
                    kind.label()
                ));
            }
            _ => {}
        }
    }
    Error::from(error)
}

fn apply_params() -> PatchParams {
    PatchParams::default().validation_strict()
}

fn dynamic_object(value: Value) -> Result<DynamicObject> {
    serde_json::from_value(value).map_err(|e| Error::InvalidResource(e.to_string()))
}

pub(crate) fn editable_yaml(object: DynamicObject) -> Result<String> {
    let mut value =
        serde_json::to_value(object).map_err(|e| Error::InvalidResource(e.to_string()))?;
    clean_manifest(&mut value);
    render_manifest(&value)
}

// RFC 7396: omitted keys survive, null deletes a key, arrays are replaced as a unit.
fn merge_delta(before: &Value, after: &Value) -> Value {
    let (Some(old), Some(new)) = (before.as_object(), after.as_object()) else {
        return after.clone();
    };
    let mut patch = json!({});
    for key in old.keys().filter(|key| !new.contains_key(*key)) {
        patch[key] = Value::Null;
    }
    for (key, value) in new {
        if old.get(key) != Some(value) {
            patch[key] = merge_delta(&before[key], value);
        }
    }
    patch
}

/// Parse an edited YAML manifest and check it still identifies the same
/// namespaced resource. Unknown fields stay in the JSON patch so strict
/// validation can report typos instead of silently dropping them.
fn parse_manifest(
    kind: EditableKind,
    namespace: &str,
    yaml: &str,
) -> Result<(String, serde_json::Value)> {
    let value: serde_yaml::Value =
        serde_yaml::from_str(yaml).map_err(|e| Error::InvalidResource(e.to_string()))?;
    let mut patch =
        serde_json::to_value(value).map_err(|e| Error::InvalidResource(e.to_string()))?;
    if patch["apiVersion"] != kind.api_version() || patch["kind"] != kind.label() {
        return Err(Error::InvalidResource(format!(
            "Expected a {} {} manifest",
            kind.api_version(),
            kind.label()
        )));
    }
    let name = patch["metadata"]["name"]
        .as_str()
        .filter(|s| {
            !s.is_empty()
                && s.split('.').all(|part| {
                    !part.is_empty()
                        && !part.starts_with('-')
                        && !part.ends_with('-')
                        && part
                            .bytes()
                            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
                })
        })
        .ok_or_else(|| Error::InvalidResource("Missing or invalid metadata.name".into()))?
        .to_owned();
    if kind.is_namespaced() {
        if !patch["metadata"]["namespace"].is_null() && patch["metadata"]["namespace"] != namespace
        {
            return Err(Error::InvalidResource(format!(
                "metadata.namespace must match {namespace}"
            )));
        }
        patch["metadata"]["namespace"] = namespace.into();
    } else {
        let declared = &patch["metadata"]["namespace"];
        if !declared.is_null() && declared.as_str() != Some("") {
            return Err(Error::InvalidResource(format!(
                "{} is cluster-scoped and must not set metadata.namespace",
                kind.label()
            )));
        }
        if let Some(metadata) = patch.get_mut("metadata").and_then(Value::as_object_mut) {
            metadata.remove("namespace");
        }
    }
    clean_manifest(&mut patch);
    Ok((name, patch))
}

fn parse_manifest_edit(
    kind: EditableKind,
    namespace: &str,
    expected_name: &str,
    yaml: &str,
) -> Result<(String, serde_json::Value)> {
    let (name, patch) = parse_manifest(kind, namespace, yaml)?;
    if name != expected_name {
        return Err(Error::InvalidResource(format!(
            "metadata.name must stay {expected_name}"
        )));
    }
    Ok((expected_name.to_owned(), patch))
}

fn parse_manifest_create(
    kind: EditableKind,
    namespace: &str,
    yaml: &str,
) -> Result<(String, serde_json::Value)> {
    parse_manifest(kind, namespace, yaml)
}

/// Remove status and server bookkeeping that a manifest edit cannot own.
fn clean_manifest(value: &mut serde_json::Value) {
    let Some(object) = value.as_object_mut() else {
        return;
    };
    object.remove("status");
    let Some(metadata) = object.get_mut("metadata").and_then(|m| m.as_object_mut()) else {
        return;
    };
    for key in [
        "managedFields",
        "creationTimestamp",
        "resourceVersion",
        "generation",
        "uid",
        "selfLink",
    ] {
        metadata.remove(key);
    }
    let remove_annotations = if let Some(annotations) = metadata
        .get_mut("annotations")
        .and_then(|a| a.as_object_mut())
    {
        annotations.remove("kubectl.kubernetes.io/last-applied-configuration");
        annotations.is_empty()
    } else {
        false
    };
    if remove_annotations {
        metadata.remove("annotations");
    }
}

/// Render JSON as YAML with `apiVersion`, `kind` and `metadata` first so
/// diffs stay readable and stable.
fn render_manifest(value: &serde_json::Value) -> Result<String> {
    let yaml = serde_yaml::to_value(value).map_err(|e| Error::InvalidResource(e.to_string()))?;
    let serde_yaml::Value::Mapping(mut map) = yaml else {
        return Err(Error::InvalidResource("Manifest must be an object".into()));
    };
    let mut ordered = serde_yaml::Mapping::new();
    for key in ["apiVersion", "kind", "metadata"] {
        if let Some(item) = map.remove(key) {
            ordered.insert(serde_yaml::Value::String(key.into()), item);
        }
    }
    for (key, item) in map {
        ordered.insert(key, item);
    }
    serde_yaml::to_string(&serde_yaml::Value::Mapping(ordered))
        .map_err(|e| Error::InvalidResource(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONFIG_MAP: &str = "\
apiVersion: v1
kind: ConfigMap
metadata:
  name: app-config
  namespace: prod
  resourceVersion: \"12\"
  managedFields: []
  annotations:
    kubectl.kubernetes.io/last-applied-configuration: old
status: ignored
data:
  APP_ENV: prod
  UNKNOWN_FIELD: keep
";

    #[test]
    fn parse_edit_preserves_unknown_fields_and_drops_server_fields() {
        let (name, patch) =
            parse_manifest_edit(EditableKind::ConfigMap, "prod", "app-config", CONFIG_MAP).unwrap();
        assert_eq!(name, "app-config");
        assert_eq!(patch["data"]["UNKNOWN_FIELD"], "keep");
        assert_eq!(patch["metadata"]["namespace"], "prod");
        assert!(patch["status"].is_null());
        assert!(patch["metadata"]["managedFields"].is_null());
        assert!(patch["metadata"]["resourceVersion"].is_null());
        assert!(patch["metadata"]["annotations"].is_null());
    }

    #[test]
    fn parse_edit_rejects_wrong_or_ambiguous_targets() {
        for invalid in [
            CONFIG_MAP.replace("ConfigMap", "Pod"),
            CONFIG_MAP.replace("apiVersion: v1", "apiVersion: apps/v1"),
            CONFIG_MAP.replace("app-config", "other"),
            CONFIG_MAP.replace("namespace: prod", "namespace: dev"),
            CONFIG_MAP.replace("app-config", "../bad"),
            format!("{CONFIG_MAP}---\n{CONFIG_MAP}"),
            "metadata: [".into(),
            "".into(),
        ] {
            assert!(
                parse_manifest_edit(EditableKind::ConfigMap, "prod", "app-config", &invalid)
                    .is_err(),
                "{invalid}"
            );
        }
    }

    #[test]
    fn clean_and_render_are_canonical_and_readable() {
        let mut value = json!({
            "apiVersion": "v1",
            "kind": "Pod",
            "metadata": {
                "name": "web-0",
                "namespace": "prod",
                "uid": "abc",
                "resourceVersion": "9",
                "creationTimestamp": "2026-01-01T00:00:00Z",
                "generation": 2,
                "managedFields": [{"manager": "x"}],
                "labels": {"app": "web"}
            },
            "status": {"phase": "Running"},
            "spec": {"containers": [{"name": "web", "image": "nginx"}]}
        });
        clean_manifest(&mut value);
        let yaml = render_manifest(&value).unwrap();
        assert!(!yaml.contains("status:"));
        assert!(!yaml.contains("uid:"));
        assert!(!yaml.contains("resourceVersion:"));
        assert!(!yaml.contains("managedFields:"));
        assert!(yaml.contains("labels:"));
        assert!(yaml.contains("app: web"));
        assert!(yaml.starts_with("apiVersion: v1\nkind: Pod\nmetadata:\n"));
        assert_eq!(yaml, render_manifest(&value).unwrap());
    }

    #[tokio::test]
    async fn dry_run_and_confirmation_send_the_same_versioned_changes() {
        use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let client = kube::Client::try_from(kube::Config::new(url.parse().unwrap())).unwrap();
        let kube = KubeClient::from_client(client);
        let server = tokio::spawn(async move {
            for step in 0..3 {
                let (socket, _) = listener.accept().await.unwrap();
                let mut stream = BufReader::new(socket);
                let mut line = String::new();
                stream.read_line(&mut line).await.unwrap();
                let method = if step == 0 { "GET" } else { "PATCH" };
                assert!(
                    line.starts_with(&format!("{method} /api/v1/namespaces/prod/configmaps/app "))
                        || line.starts_with(&format!(
                            "{method} /api/v1/namespaces/prod/configmaps/app?"
                        )),
                    "{line}"
                );
                assert_eq!(line.contains("dryRun=All"), step == 1);
                if step != 0 {
                    assert!(line.contains("fieldValidation=Strict"));
                }
                let mut length = 0;
                loop {
                    line.clear();
                    assert!(stream.read_line(&mut line).await.unwrap() > 0);
                    if line == "\r\n" {
                        break;
                    }
                    if let Some(size) = line.to_lowercase().strip_prefix("content-length:") {
                        length = size.trim().parse().unwrap();
                    }
                }
                if step != 0 {
                    let mut body = vec![0; length];
                    stream.read_exact(&mut body).await.unwrap();
                    assert_eq!(
                        serde_json::from_slice::<Value>(&body).unwrap(),
                        json!({"metadata":{"resourceVersion":"42"},"data":{"remove":null,"setting":"new"}})
                    );
                }
                let data = if step == 0 {
                    json!({"remove":"x","setting":"old","keep":"a"})
                } else {
                    json!({"setting":"new","keep":"a"})
                };
                let body = json!({"apiVersion":"v1","kind":"ConfigMap","metadata":{"name":"app","namespace":"prod","resourceVersion":"42"},"data":data}).to_string();
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                );
                stream
                    .get_mut()
                    .write_all(response.as_bytes())
                    .await
                    .unwrap();
            }
        });
        let kind = EditableKind::ConfigMap;
        let original = kube
            .get_editable_manifest(kind, "prod", "app")
            .await
            .unwrap();
        let draft = original
            .yaml
            .replace("setting: old", "setting: new")
            .replace("  remove: x\n", "");
        let review = kube
            .preview_manifest_edit(kind, "prod", "app", &original, &draft)
            .await
            .unwrap();
        assert!(review.diff.contains("+  setting: new"));
        kube.apply_manifest_edit(review).await.unwrap();
        server.await.unwrap();
    }
    #[test]
    fn create_parses_every_supported_kind_and_checks_identity() {
        for kind in [
            EditableKind::ConfigMap,
            EditableKind::Secret,
            EditableKind::StatefulSet,
            EditableKind::DaemonSet,
            EditableKind::Job,
            EditableKind::CronJob,
        ] {
            let draft = create_template(kind, "prod").replace("name: \"\"", "name: demo");
            let (name, value) = parse_manifest_create(kind, "prod", &draft).unwrap();
            assert_eq!(name, "demo");
            assert_eq!(value["apiVersion"], kind.api_version());
            assert_eq!(value["kind"], kind.label());
            assert_eq!(value["metadata"]["namespace"], "prod");
        }
        assert!(parse_manifest_create(EditableKind::Pod, "prod", "x").is_err());
        let wrong =
            "apiVersion: apps/v1\nkind: StatefulSet\nmetadata:\n  name: demo\n  namespace: prod\n";
        assert!(parse_manifest_create(EditableKind::DaemonSet, "prod", wrong).is_err());
        assert!(parse_manifest_create(EditableKind::StatefulSet, "prod", wrong).is_ok());
        assert!(parse_manifest_create(EditableKind::StatefulSet, "dev", wrong).is_err());
        assert!(!EditableKind::Pod.supports_create());
        assert!(!EditableKind::Service.supports_create());
        assert!(EditableKind::ConfigMap.supports_delete());
        assert!(!create_template(EditableKind::Pod, "prod").contains("kind:"));
    }

    #[tokio::test]
    async fn create_preview_and_confirmation_post_the_same_manifest() {
        use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let client = kube::Client::try_from(kube::Config::new(url.parse().unwrap())).unwrap();
        let kube = KubeClient::from_client(client);
        let submitted = json!({
            "apiVersion": "apps/v1",
            "kind": "StatefulSet",
            "metadata": {"name": "demo", "namespace": "prod"},
            "spec": {"replicas": 1}
        });
        let server = tokio::spawn(async move {
            for step in 0..2 {
                let (socket, _) = listener.accept().await.unwrap();
                let mut stream = BufReader::new(socket);
                let mut line = String::new();
                stream.read_line(&mut line).await.unwrap();
                assert!(
                    line.starts_with("POST /apis/apps/v1/namespaces/prod/statefulsets"),
                    "{line}"
                );
                assert_eq!(line.contains("dryRun=All"), step == 0);
                let mut length = 0;
                loop {
                    line.clear();
                    assert!(stream.read_line(&mut line).await.unwrap() > 0);
                    if line == "\r\n" {
                        break;
                    }
                    if let Some(size) = line.to_lowercase().strip_prefix("content-length:") {
                        length = size.trim().parse().unwrap();
                    }
                }
                let mut body = vec![0; length];
                stream.read_exact(&mut body).await.unwrap();
                assert_eq!(
                    serde_json::from_slice::<Value>(&body).unwrap(),
                    submitted,
                    "POST body step {step}"
                );
                let response_body = json!({
                    "apiVersion": "apps/v1",
                    "kind": "StatefulSet",
                    "metadata": {
                        "name": "demo",
                        "namespace": "prod",
                        "uid": "abc",
                        "resourceVersion": "7",
                        "creationTimestamp": "2026-01-01T00:00:00Z"
                    },
                    "spec": {"replicas": 1},
                    "status": {"readyReplicas": 0}
                })
                .to_string();
                let response = format!(
                    "HTTP/1.1 201 Created\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{response_body}",
                    response_body.len()
                );
                stream
                    .get_mut()
                    .write_all(response.as_bytes())
                    .await
                    .unwrap();
            }
        });
        let draft = r#"apiVersion: apps/v1
kind: StatefulSet
metadata:
  name: demo
  namespace: prod
  resourceVersion: "99"
  managedFields: []
spec:
  replicas: 1
status:
  readyReplicas: 5
"#;
        let preview = kube
            .preview_manifest_create(EditableKind::StatefulSet, "prod", draft)
            .await
            .unwrap();
        assert!(preview.creating);
        assert_eq!(preview.name, "demo");
        assert!(preview.diff.contains("+kind: StatefulSet"));
        assert!(!preview.diff.contains("resourceVersion"));
        assert!(!preview.diff.contains("uid:"));
        assert!(!preview.diff.contains("status:"));
        let applied = kube.apply_manifest_edit(preview).await.unwrap();
        assert!(applied.creating);
        assert_eq!(applied.kind, EditableKind::StatefulSet);
        server.await.unwrap();
    }

    #[test]
    fn calico_templates_and_scopes_match_projectcalico_v3() {
        for kind in [
            EditableKind::NetworkPolicy,
            EditableKind::GlobalNetworkPolicy,
            EditableKind::StagedNetworkPolicy,
            EditableKind::StagedGlobalNetworkPolicy,
            EditableKind::StagedKubernetesNetworkPolicy,
            EditableKind::IpPool,
            EditableKind::BgpConfiguration,
            EditableKind::BgpPeer,
            EditableKind::HostEndpoint,
            EditableKind::NetworkSet,
            EditableKind::GlobalNetworkSet,
            EditableKind::FelixConfiguration,
            EditableKind::KubeControllersConfiguration,
            EditableKind::IpamConfig,
            EditableKind::IpReservation,
            EditableKind::Tier,
        ] {
            assert!(kind.is_calico());
            assert_eq!(kind.api_version(), "projectcalico.org/v3");
            let draft = create_template(kind, "prod").replace("name: \"\"", "name: demo");
            assert!(draft.contains("apiVersion: projectcalico.org/v3"));
            if kind.is_namespaced() {
                assert!(draft.contains("namespace: prod"), "{draft}");
            } else {
                assert!(!draft.contains("namespace:"), "{draft}");
            }
            let (name, value) = parse_manifest_create(kind, "prod", &draft).unwrap();
            assert_eq!(name, "demo");
            assert_eq!(value["apiVersion"], "projectcalico.org/v3");
            assert_eq!(value["kind"], kind.label());
            if kind.is_namespaced() {
                assert_eq!(value["metadata"]["namespace"], "prod");
            } else {
                assert!(value["metadata"].get("namespace").is_none(), "{draft}");
            }
        }
        assert_eq!(
            EditableKind::from_calico_policy_kind("GlobalNetworkPolicy"),
            Some(EditableKind::GlobalNetworkPolicy)
        );
        assert_eq!(EditableKind::from_calico_policy_kind("Unknown"), None);
        assert_eq!(
            EditableKind::from_calico_kind("HostEndpoint"),
            Some(EditableKind::HostEndpoint)
        );
        assert_eq!(
            EditableKind::from_calico_kind("Tier"),
            Some(EditableKind::Tier)
        );
        assert_eq!(EditableKind::from_calico_kind("Installation"), None);
        assert_eq!(resource_ref(EditableKind::Tier, "", "security"), "security");
        assert_eq!(
            resource_ref(EditableKind::NetworkSet, "prod", "partners"),
            "prod/partners"
        );
        let cluster_with_namespace = r#"apiVersion: projectcalico.org/v3
kind: IPPool
metadata:
  name: demo
  namespace: prod
spec:
  cidr: 10.0.0.0/16
"#;
        assert!(parse_manifest_create(EditableKind::IpPool, "", cluster_with_namespace).is_err());
        let namespaced = r#"apiVersion: projectcalico.org/v3
kind: NetworkPolicy
metadata:
  name: web
  namespace: prod
spec:
  selector: all()
"#;
        assert!(parse_manifest_create(EditableKind::NetworkPolicy, "prod", namespaced).is_ok());
        assert!(parse_manifest_create(EditableKind::NetworkPolicy, "dev", namespaced).is_err());
    }

    #[tokio::test]
    async fn calico_cluster_edit_uses_projectcalico_v3_and_pins_version() {
        use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let client = kube::Client::try_from(kube::Config::new(url.parse().unwrap())).unwrap();
        let kube = KubeClient::from_client(client);
        let server = tokio::spawn(async move {
            for step in 0..3 {
                let (socket, _) = listener.accept().await.unwrap();
                let mut stream = BufReader::new(socket);
                let mut line = String::new();
                stream.read_line(&mut line).await.unwrap();
                let method = if step == 0 { "GET" } else { "PATCH" };
                assert!(
                    line.starts_with(&format!(
                        "{method} /apis/projectcalico.org/v3/ippools/default"
                    )),
                    "{line}"
                );
                assert_eq!(line.contains("dryRun=All"), step == 1);
                if step != 0 {
                    assert!(line.contains("fieldValidation=Strict"));
                }
                let mut length = 0;
                loop {
                    line.clear();
                    assert!(stream.read_line(&mut line).await.unwrap() > 0);
                    if line == "\r\n" {
                        break;
                    }
                    if let Some(size) = line.to_lowercase().strip_prefix("content-length:") {
                        length = size.trim().parse().unwrap();
                    }
                }
                if step != 0 {
                    let mut body = vec![0; length];
                    stream.read_exact(&mut body).await.unwrap();
                    assert_eq!(
                        serde_json::from_slice::<Value>(&body).unwrap(),
                        json!({
                            "metadata": {"resourceVersion": "7"},
                            "spec": {"blockSize": 27}
                        })
                    );
                }
                let block_size = if step == 0 { 26 } else { 27 };
                let body = json!({
                    "apiVersion": "projectcalico.org/v3",
                    "kind": "IPPool",
                    "metadata": {"name": "default", "resourceVersion": "7"},
                    "spec": {
                        "cidr": "10.244.0.0/16",
                        "blockSize": block_size,
                        "natOutgoing": true
                    }
                })
                .to_string();
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                );
                stream
                    .get_mut()
                    .write_all(response.as_bytes())
                    .await
                    .unwrap();
            }
        });
        let original = kube
            .get_editable_manifest(EditableKind::IpPool, "", "default")
            .await
            .unwrap();
        assert_eq!(original.version, "7");
        let draft = original.yaml.replace("blockSize: 26", "blockSize: 27");
        let review = kube
            .preview_manifest_edit(EditableKind::IpPool, "", "default", &original, &draft)
            .await
            .unwrap();
        assert!(review.diff.contains("+  blockSize: 27"));
        assert!(!review.warnings.is_empty());
        assert!(
            review
                .impact
                .iter()
                .any(|line| line.contains("Updates IPPool default")),
            "{:?}",
            review.impact
        );
        assert!(
            review
                .impact
                .iter()
                .any(|line| line.contains("spec.blockSize")),
            "{:?}",
            review.impact
        );
        let applied = kube.apply_manifest_edit(review).await.unwrap();
        assert_eq!(applied.kind, EditableKind::IpPool);
        assert_eq!(applied.namespace, "");
        server.await.unwrap();
    }

    #[tokio::test]
    async fn calico_namespaced_create_and_delete_use_projectcalico_v3() {
        use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let client = kube::Client::try_from(kube::Config::new(url.parse().unwrap())).unwrap();
        let kube = KubeClient::from_client(client);
        let submitted = json!({
            "apiVersion": "projectcalico.org/v3",
            "kind": "NetworkPolicy",
            "metadata": {"name": "demo", "namespace": "prod"},
            "spec": {"selector": "all()"}
        });
        let submitted_for_server = submitted.clone();
        let server = tokio::spawn(async move {
            for step in 0..2 {
                let (socket, _) = listener.accept().await.unwrap();
                let mut stream = BufReader::new(socket);
                let mut line = String::new();
                stream.read_line(&mut line).await.unwrap();
                assert!(
                    line.starts_with(
                        "POST /apis/projectcalico.org/v3/namespaces/prod/networkpolicies"
                    ),
                    "{line}"
                );
                assert_eq!(line.contains("dryRun=All"), step == 0);
                let mut length = 0;
                loop {
                    line.clear();
                    assert!(stream.read_line(&mut line).await.unwrap() > 0);
                    if line == "\r\n" {
                        break;
                    }
                    if let Some(size) = line.to_lowercase().strip_prefix("content-length:") {
                        length = size.trim().parse().unwrap();
                    }
                }
                let mut body = vec![0; length];
                stream.read_exact(&mut body).await.unwrap();
                assert_eq!(
                    serde_json::from_slice::<Value>(&body).unwrap(),
                    submitted_for_server
                );
                let response_body = json!({
                    "apiVersion": "projectcalico.org/v3",
                    "kind": "NetworkPolicy",
                    "metadata": {
                        "name": "demo",
                        "namespace": "prod",
                        "resourceVersion": "4",
                        "uid": "abc"
                    },
                    "spec": {"selector": "all()"}
                })
                .to_string();
                let response = format!(
                    "HTTP/1.1 201 Created\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{response_body}",
                    response_body.len()
                );
                stream
                    .get_mut()
                    .write_all(response.as_bytes())
                    .await
                    .unwrap();
            }
            let (socket, _) = listener.accept().await.unwrap();
            let mut stream = BufReader::new(socket);
            let mut line = String::new();
            stream.read_line(&mut line).await.unwrap();
            assert!(
                line.starts_with(
                    "DELETE /apis/projectcalico.org/v3/namespaces/prod/networkpolicies/demo"
                ),
                "{line}"
            );
            let response = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: 2\r\n\r\n{}";
            stream
                .get_mut()
                .write_all(response.as_bytes())
                .await
                .unwrap();
        });
        let draft = r#"apiVersion: projectcalico.org/v3
kind: NetworkPolicy
metadata:
  name: demo
  namespace: prod
spec:
  selector: all()
"#;
        let preview = kube
            .preview_manifest_create(EditableKind::NetworkPolicy, "prod", draft)
            .await
            .unwrap();
        assert!(preview.creating);
        assert_eq!(preview.name, "demo");
        kube.apply_manifest_edit(preview).await.unwrap();
        kube.delete_resource(EditableKind::NetworkPolicy, "prod", "demo")
            .await
            .unwrap();
        server.await.unwrap();
    }

    #[test]
    fn calico_api_errors_explain_missing_v3_and_rbac() {
        let status = |code: u16, reason: &str| -> kube::Error {
            let status: kube::core::Status = serde_json::from_value(json!({
                "apiVersion": "v1",
                "kind": "Status",
                "metadata": {},
                "status": "Failure",
                "message": "denied",
                "reason": reason,
                "code": code
            }))
            .unwrap();
            kube::Error::Api(status.into())
        };
        let missing = api_error(EditableKind::Tier, status(404, "NotFound"));
        assert!(matches!(
            missing,
            Error::NotFound(message)
                if message.contains("projectcalico.org/v3") && message.contains("404")
        ));
        let forbidden = api_error(EditableKind::HostEndpoint, status(403, "Forbidden"));
        assert!(matches!(
            forbidden,
            Error::NotPermitted(message)
                if message.contains("projectcalico.org/v3") && message.contains("403")
        ));
        let builtin = api_error(EditableKind::ConfigMap, status(404, "NotFound"));
        assert!(matches!(builtin, Error::KubeClient(_)));
    }

    #[test]
    fn calico_guardrail_validation_rejects_invalid_fields() {
        let pool = |cidr: &str, block_size: &str| {
            format!(
                "apiVersion: projectcalico.org/v3\nkind: IPPool\nmetadata:\n  name: demo\nspec:\n  cidr: {cidr}\n  blockSize: {block_size}\n"
            )
        };
        for valid in [pool("10.0.0.0/16", "26"), pool("fd00::/64", "122")] {
            validate_manifest_yaml(EditableKind::IpPool, "", &valid).unwrap();
        }
        for invalid in [
            pool("10.0.0.0/16", "18"),
            pool("10.0.0.0/16", "40"),
            pool("not-a-cidr", "26"),
            pool("10.0.0.0/28", "24"),
            "apiVersion: projectcalico.org/v3\nkind: IPPool\nmetadata:\n  name: demo\nspec:\n  blockSize: 26\n".into(),
        ] {
            assert!(
                validate_manifest_yaml(EditableKind::IpPool, "", &invalid).is_err(),
                "{invalid}"
            );
        }
        let bgp = |fields: &str| {
            format!(
                "apiVersion: projectcalico.org/v3\nkind: BGPConfiguration\nmetadata:\n  name: default\nspec:\n{fields}"
            )
        };
        validate_manifest_yaml(
            EditableKind::BgpConfiguration,
            "",
            &bgp("  asNumber: 64512\n"),
        )
        .unwrap();
        for invalid in [
            bgp("  asNumber: 0\n"),
            bgp("  asNumber: 4294967296\n"),
            bgp("  asNumber: fast\n"),
        ] {
            assert!(
                validate_manifest_yaml(EditableKind::BgpConfiguration, "", &invalid).is_err(),
                "{invalid}"
            );
        }
        let peer = |ip: &str| {
            format!(
                "apiVersion: projectcalico.org/v3\nkind: BGPPeer\nmetadata:\n  name: rack-1\nspec:\n  peerIP: {ip}\n  asNumber: 64512\n"
            )
        };
        validate_manifest_yaml(EditableKind::BgpPeer, "", &peer("192.0.2.10")).unwrap();
        validate_manifest_yaml(EditableKind::BgpPeer, "", &peer("2001:db8::1")).unwrap();
        assert!(validate_manifest_yaml(EditableKind::BgpPeer, "", &peer("not-an-ip")).is_err());
    }

    #[test]
    fn cidr_overlap_handles_ipv4_and_ipv6() {
        assert!(cidr_overlaps("10.0.0.0/16", "10.0.1.0/24"));
        assert!(cidr_overlaps("10.0.1.0/24", "10.0.0.0/16"));
        assert!(!cidr_overlaps("10.0.0.0/16", "10.1.0.0/16"));
        assert!(cidr_overlaps("fd00::/64", "fd00::1/128"));
        assert!(!cidr_overlaps("fd00::/64", "fd00:0:0:1::/64"));
        assert!(!cidr_overlaps("fd00::/64", "fe00::/64"));
        assert!(!cidr_overlaps("10.0.0.0/16", "fd00::/64"));
        assert!(!cidr_overlaps("bogus", "10.0.0.0/16"));
    }

    #[tokio::test]
    async fn calico_delete_preview_runs_server_side_dry_run() {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let client = kube::Client::try_from(kube::Config::new(url.parse().unwrap())).unwrap();
        let kube = KubeClient::from_client(client);
        let server = tokio::spawn(async move {
            for step in 0..2 {
                let (socket, _) = listener.accept().await.unwrap();
                let mut stream = BufReader::new(socket);
                let mut line = String::new();
                stream.read_line(&mut line).await.unwrap();
                if step == 0 {
                    assert!(line.starts_with("GET /apis/projectcalico.org/v3/ippools/default"));
                } else {
                    assert!(
                        line.starts_with("DELETE /apis/projectcalico.org/v3/ippools/default"),
                        "{line}"
                    );
                }
                let mut length = 0;
                loop {
                    line.clear();
                    assert!(stream.read_line(&mut line).await.unwrap() > 0);
                    if line == "\r\n" {
                        break;
                    }
                    if let Some(size) = line.to_lowercase().strip_prefix("content-length:") {
                        length = size.trim().parse().unwrap();
                    }
                }
                if step == 1 {
                    use tokio::io::AsyncReadExt;
                    let mut body = vec![0; length];
                    stream.read_exact(&mut body).await.unwrap();
                    assert_eq!(
                        serde_json::from_slice::<Value>(&body).unwrap()["dryRun"],
                        json!(["All"])
                    );
                }
                let body = if step == 0 {
                    json!({
                        "apiVersion": "projectcalico.org/v3",
                        "kind": "IPPool",
                        "metadata": {"name": "default", "resourceVersion": "7"},
                        "spec": {"cidr": "10.244.0.0/16", "blockSize": 26}
                    })
                    .to_string()
                } else {
                    json!({
                        "apiVersion": "v1",
                        "kind": "Status",
                        "metadata": {},
                        "status": "Success",
                        "code": 200
                    })
                    .to_string()
                };
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                );
                stream
                    .get_mut()
                    .write_all(response.as_bytes())
                    .await
                    .unwrap();
            }
        });
        let preview = kube
            .preview_delete_resource(EditableKind::IpPool, "", "default")
            .await
            .unwrap();
        assert!(preview.yaml.contains("kind: IPPool"));
        assert!(preview.yaml.contains("10.244.0.0/16"));
        assert!(!preview.warnings.is_empty());
        assert!(
            preview
                .impact
                .iter()
                .any(|line| line.contains("Deletes IPPool default"))
        );
        server.await.unwrap();
    }

    #[test]
    fn cilium_kinds_map_templates_and_scopes() {
        let cases = [
            (EditableKind::CiliumNetworkPolicy, "cilium.io/v2", true),
            (
                EditableKind::CiliumClusterwideNetworkPolicy,
                "cilium.io/v2",
                false,
            ),
            (EditableKind::CiliumCIDRGroup, "cilium.io/v2", false),
            (
                EditableKind::CiliumLoadBalancerIPPool,
                "cilium.io/v2",
                false,
            ),
            (EditableKind::CiliumPodIPPool, "cilium.io/v2alpha1", false),
            (
                EditableKind::CiliumL2AnnouncementPolicy,
                "cilium.io/v2alpha1",
                false,
            ),
        ];
        for (kind, api_version, namespaced) in cases {
            assert!(kind.is_cilium());
            assert!(!kind.is_calico());
            assert_eq!(kind.api_version(), api_version);
            assert_eq!(kind.is_namespaced(), namespaced);
            let namespace = if namespaced { "prod" } else { "" };
            let draft = create_template(kind, "prod").replace("name: \"\"", "name: demo");
            assert!(
                draft.contains(&format!("apiVersion: {api_version}")),
                "{draft}"
            );
            if namespaced {
                assert!(draft.contains("namespace: prod"), "{draft}");
            } else {
                assert!(!draft.contains("namespace:"), "{draft}");
            }
            validate_manifest_yaml(kind, namespace, &draft).unwrap();
            let (name, value) = parse_manifest_create(kind, namespace, &draft).unwrap();
            assert_eq!(name, "demo");
            assert_eq!(value["apiVersion"], api_version);
            assert_eq!(value["kind"], kind.label());
            if namespaced {
                assert_eq!(value["metadata"]["namespace"], "prod");
            } else {
                assert!(value["metadata"].get("namespace").is_none(), "{draft}");
            }
        }
        assert_eq!(
            EditableKind::from_cilium_policy_kind("CiliumNetworkPolicy"),
            Some(EditableKind::CiliumNetworkPolicy)
        );
        assert_eq!(
            EditableKind::from_cilium_policy_kind("CiliumClusterwideNetworkPolicy"),
            Some(EditableKind::CiliumClusterwideNetworkPolicy)
        );
        assert_eq!(
            EditableKind::from_cilium_policy_kind("CiliumCIDRGroup"),
            None
        );
        assert_eq!(
            EditableKind::from_cilium_kind("CiliumPodIPPool"),
            Some(EditableKind::CiliumPodIPPool)
        );
        assert_eq!(EditableKind::from_cilium_kind("CiliumNode"), None);
        assert_eq!(
            resource_ref(EditableKind::CiliumNetworkPolicy, "prod", "web"),
            "prod/web"
        );
        assert_eq!(
            resource_ref(EditableKind::CiliumCIDRGroup, "", "partners"),
            "partners"
        );
        let cluster_with_namespace = r#"apiVersion: cilium.io/v2
kind: CiliumCIDRGroup
metadata:
  name: demo
  namespace: prod
spec:
  externalCIDRs:
    - 10.0.0.0/24
"#;
        assert!(
            parse_manifest_create(EditableKind::CiliumCIDRGroup, "", cluster_with_namespace)
                .is_err()
        );
        let namespaced = r#"apiVersion: cilium.io/v2
kind: CiliumNetworkPolicy
metadata:
  name: web
  namespace: prod
spec:
  endpointSelector: {}
  ingress:
    - {}
"#;
        assert!(
            parse_manifest_create(EditableKind::CiliumNetworkPolicy, "prod", namespaced).is_ok()
        );
        assert!(
            parse_manifest_create(EditableKind::CiliumNetworkPolicy, "dev", namespaced).is_err()
        );
    }

    #[tokio::test]
    async fn cilium_cluster_edit_uses_v2alpha1_and_pins_version() {
        use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let client = kube::Client::try_from(kube::Config::new(url.parse().unwrap())).unwrap();
        let kube = KubeClient::from_client(client);
        let server = tokio::spawn(async move {
            for step in 0..3 {
                let (socket, _) = listener.accept().await.unwrap();
                let mut stream = BufReader::new(socket);
                let mut line = String::new();
                stream.read_line(&mut line).await.unwrap();
                let method = if step == 0 { "GET" } else { "PATCH" };
                assert!(
                    line.starts_with(&format!(
                        "{method} /apis/cilium.io/v2alpha1/ciliumpodippools/demo"
                    )),
                    "{line}"
                );
                assert_eq!(line.contains("dryRun=All"), step == 1);
                if step != 0 {
                    assert!(line.contains("fieldValidation=Strict"));
                }
                let mut length = 0;
                loop {
                    line.clear();
                    assert!(stream.read_line(&mut line).await.unwrap() > 0);
                    if line == "\r\n" {
                        break;
                    }
                    if let Some(size) = line.to_lowercase().strip_prefix("content-length:") {
                        length = size.trim().parse().unwrap();
                    }
                }
                if step != 0 {
                    let mut body = vec![0; length];
                    stream.read_exact(&mut body).await.unwrap();
                    assert_eq!(
                        serde_json::from_slice::<Value>(&body).unwrap(),
                        json!({
                            "metadata": {"resourceVersion": "11"},
                            "spec": {"ipv4": {"maskSize": 26}}
                        })
                    );
                }
                let mask_size = if step == 0 { 24 } else { 26 };
                let body = json!({
                    "apiVersion": "cilium.io/v2alpha1",
                    "kind": "CiliumPodIPPool",
                    "metadata": {"name": "demo", "resourceVersion": "11"},
                    "spec": {
                        "ipv4": {"cidrs": ["10.0.0.0/16"], "maskSize": mask_size}
                    }
                })
                .to_string();
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                );
                stream
                    .get_mut()
                    .write_all(response.as_bytes())
                    .await
                    .unwrap();
            }
        });
        let original = kube
            .get_editable_manifest(EditableKind::CiliumPodIPPool, "", "demo")
            .await
            .unwrap();
        assert_eq!(original.version, "11");
        let draft = original.yaml.replace("maskSize: 24", "maskSize: 26");
        let review = kube
            .preview_manifest_edit(EditableKind::CiliumPodIPPool, "", "demo", &original, &draft)
            .await
            .unwrap();
        assert!(review.diff.contains("+    maskSize: 26"));
        assert!(!review.warnings.is_empty());
        assert!(
            review
                .impact
                .iter()
                .any(|line| line.contains("Updates CiliumPodIPPool demo")),
            "{:?}",
            review.impact
        );
        let applied = kube.apply_manifest_edit(review).await.unwrap();
        assert_eq!(applied.kind, EditableKind::CiliumPodIPPool);
        assert_eq!(applied.namespace, "");
        server.await.unwrap();
    }

    #[tokio::test]
    async fn cilium_namespaced_create_and_delete_use_v2() {
        use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let client = kube::Client::try_from(kube::Config::new(url.parse().unwrap())).unwrap();
        let kube = KubeClient::from_client(client);
        let draft = r#"apiVersion: cilium.io/v2
kind: CiliumNetworkPolicy
metadata:
  name: demo
  namespace: prod
spec:
  endpointSelector:
    matchLabels:
      app: app
  ingress:
    - fromEndpoints:
        - matchLabels:
            app: client
"#;
        let submitted = json!({
            "apiVersion": "cilium.io/v2",
            "kind": "CiliumNetworkPolicy",
            "metadata": {"name": "demo", "namespace": "prod"},
            "spec": {
                "endpointSelector": {"matchLabels": {"app": "app"}},
                "ingress": [{"fromEndpoints": [{"matchLabels": {"app": "client"}}]}]
            }
        });
        let submitted_for_server = submitted.clone();
        let server = tokio::spawn(async move {
            for step in 0..2 {
                let (socket, _) = listener.accept().await.unwrap();
                let mut stream = BufReader::new(socket);
                let mut line = String::new();
                stream.read_line(&mut line).await.unwrap();
                assert!(
                    line.starts_with(
                        "POST /apis/cilium.io/v2/namespaces/prod/ciliumnetworkpolicies"
                    ),
                    "{line}"
                );
                assert_eq!(line.contains("dryRun=All"), step == 0);
                let mut length = 0;
                loop {
                    line.clear();
                    assert!(stream.read_line(&mut line).await.unwrap() > 0);
                    if line == "\r\n" {
                        break;
                    }
                    if let Some(size) = line.to_lowercase().strip_prefix("content-length:") {
                        length = size.trim().parse().unwrap();
                    }
                }
                let mut body = vec![0; length];
                stream.read_exact(&mut body).await.unwrap();
                assert_eq!(
                    serde_json::from_slice::<Value>(&body).unwrap(),
                    submitted_for_server
                );
                let mut response_body = submitted_for_server.clone();
                response_body["metadata"]["resourceVersion"] = json!("4");
                response_body["metadata"]["uid"] = json!("abc");
                let response_body = response_body.to_string();
                let response = format!(
                    "HTTP/1.1 201 Created\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{response_body}",
                    response_body.len()
                );
                stream
                    .get_mut()
                    .write_all(response.as_bytes())
                    .await
                    .unwrap();
            }
            let (socket, _) = listener.accept().await.unwrap();
            let mut stream = BufReader::new(socket);
            let mut line = String::new();
            stream.read_line(&mut line).await.unwrap();
            assert!(
                line.starts_with(
                    "DELETE /apis/cilium.io/v2/namespaces/prod/ciliumnetworkpolicies/demo"
                ),
                "{line}"
            );
            let response = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: 2\r\n\r\n{}";
            stream
                .get_mut()
                .write_all(response.as_bytes())
                .await
                .unwrap();
        });
        let preview = kube
            .preview_manifest_create(EditableKind::CiliumNetworkPolicy, "prod", draft)
            .await
            .unwrap();
        assert!(preview.creating);
        assert_eq!(preview.name, "demo");
        assert!(!preview.warnings.is_empty());
        kube.apply_manifest_edit(preview).await.unwrap();
        kube.delete_resource(EditableKind::CiliumNetworkPolicy, "prod", "demo")
            .await
            .unwrap();
        server.await.unwrap();
    }

    #[test]
    fn cilium_api_errors_explain_missing_crd_and_rbac() {
        let status = |code: u16, reason: &str| -> kube::Error {
            let status: kube::core::Status = serde_json::from_value(json!({
                "apiVersion": "v1",
                "kind": "Status",
                "metadata": {},
                "status": "Failure",
                "message": "denied",
                "reason": reason,
                "code": code
            }))
            .unwrap();
            kube::Error::Api(status.into())
        };
        let missing = api_error(EditableKind::CiliumNetworkPolicy, status(404, "NotFound"));
        assert!(matches!(
            missing,
            Error::NotFound(message)
                if message.contains("cilium.io/v2") && message.contains("404")
        ));
        let forbidden = api_error(EditableKind::CiliumPodIPPool, status(403, "Forbidden"));
        assert!(matches!(
            forbidden,
            Error::NotPermitted(message)
                if message.contains("cilium.io/v2alpha1") && message.contains("403")
        ));
    }

    #[test]
    fn cilium_validation_rejects_invalid_fields() {
        let cnp = |spec: &str| {
            format!(
                "apiVersion: cilium.io/v2\nkind: CiliumNetworkPolicy\nmetadata:\n  name: demo\n  namespace: prod\nspec:\n{spec}"
            )
        };
        validate_manifest_yaml(
            EditableKind::CiliumNetworkPolicy,
            "prod",
            &cnp("  endpointSelector: {}\n  ingress:\n    - {}\n"),
        )
        .unwrap();
        let valid_specs = "apiVersion: cilium.io/v2\nkind: CiliumNetworkPolicy\nmetadata:\n  name: demo\n  namespace: prod\nspecs:\n  - endpointSelector: {}\n    egress:\n      - toEntities:\n          - world\n";
        validate_manifest_yaml(EditableKind::CiliumNetworkPolicy, "prod", valid_specs).unwrap();
        for invalid in [
            "apiVersion: cilium.io/v2\nkind: CiliumNetworkPolicy\nmetadata:\n  name: demo\n  namespace: prod\n".into(),
            cnp("  ingress: []\n"),
            cnp("  endpointSelector: {}\n"),
            cnp("  endpointSelector: {}\n  ingress: not-a-list\n"),
            cnp("  endpointSelector: {}\n  ingress:\n    - string\n"),
            "apiVersion: cilium.io/v2\nkind: CiliumNetworkPolicy\nmetadata:\n  name: demo\n  namespace: prod\nspecs: []\n".into(),
            "apiVersion: cilium.io/v2\nkind: CiliumNetworkPolicy\nmetadata:\n  name: demo\n  namespace: prod\nspecs: {}\n".into(),
        ] {
            assert!(
                validate_manifest_yaml(EditableKind::CiliumNetworkPolicy, "prod", &invalid)
                    .is_err(),
                "{invalid}"
            );
        }
        let cidr_group = |body: &str| {
            format!(
                "apiVersion: cilium.io/v2\nkind: CiliumCIDRGroup\nmetadata:\n  name: demo\nspec:\n{body}"
            )
        };
        validate_manifest_yaml(
            EditableKind::CiliumCIDRGroup,
            "",
            &cidr_group("  externalCIDRs: []\n"),
        )
        .unwrap();
        for invalid in [
            "apiVersion: cilium.io/v2\nkind: CiliumCIDRGroup\nmetadata:\n  name: demo\nspec: {}\n"
                .into(),
            cidr_group("  externalCIDRs: not-a-list\n"),
            cidr_group("  externalCIDRs:\n    - not-a-cidr\n"),
        ] {
            assert!(
                validate_manifest_yaml(EditableKind::CiliumCIDRGroup, "", &invalid).is_err(),
                "{invalid}"
            );
        }
        let lb = |body: &str| {
            format!(
                "apiVersion: cilium.io/v2\nkind: CiliumLoadBalancerIPPool\nmetadata:\n  name: demo\nspec:\n{body}"
            )
        };
        validate_manifest_yaml(
            EditableKind::CiliumLoadBalancerIPPool,
            "",
            &lb("  blocks:\n    - cidr: 192.0.2.0/24\n  allowFirstLastIPs: No\n"),
        )
        .unwrap();
        for invalid in [
            lb("  blocks: {}\n"),
            lb("  blocks:\n    - cidr: not-a-cidr\n"),
            lb("  blocks:\n    - start: not-an-ip\n"),
            lb("  blocks:\n    - string\n"),
            lb("  allowFirstLastIPs: Maybe\n"),
            lb("  disabled: maybe\n"),
        ] {
            assert!(
                validate_manifest_yaml(EditableKind::CiliumLoadBalancerIPPool, "", &invalid)
                    .is_err(),
                "{invalid}"
            );
        }
        let pod_pool = |body: &str| {
            format!(
                "apiVersion: cilium.io/v2alpha1\nkind: CiliumPodIPPool\nmetadata:\n  name: demo\nspec:\n{body}"
            )
        };
        validate_manifest_yaml(
            EditableKind::CiliumPodIPPool,
            "",
            &pod_pool("  ipv4:\n    cidrs:\n      - 10.0.0.0/16\n    maskSize: 24\n"),
        )
        .unwrap();
        validate_manifest_yaml(
            EditableKind::CiliumPodIPPool,
            "",
            &pod_pool("  ipv6:\n    cidrs:\n      - fd00::/64\n    maskSize: 96\n"),
        )
        .unwrap();
        for invalid in [
            pod_pool("  {}\n"),
            pod_pool("  ipv4:\n    cidrs: []\n    maskSize: 24\n"),
            pod_pool("  ipv4:\n    cidrs:\n      - 10.0.0.0/16\n"),
            pod_pool("  ipv4:\n    cidrs:\n      - 10.0.0.0/16\n    maskSize: 33\n"),
            pod_pool("  ipv4:\n    cidrs:\n      - 10.0.0.0/16\n    maskSize: 12\n"),
            pod_pool("  ipv4:\n    cidrs:\n      - fd00::/64\n    maskSize: 96\n"),
            pod_pool("  ipv6:\n    cidrs:\n      - fd00::/64\n    maskSize: 129\n"),
            pod_pool("  ipv4:\n    cidrs:\n      - not-a-cidr\n    maskSize: 24\n"),
            pod_pool(
                "  ipv4:\n    cidrs:\n      - 10.0.0.0/16\n    maskSize: 24\n  allowFirstIP: maybe\n",
            ),
        ] {
            assert!(
                validate_manifest_yaml(EditableKind::CiliumPodIPPool, "", &invalid).is_err(),
                "{invalid}"
            );
        }
        let l2 = |body: &str| {
            format!(
                "apiVersion: cilium.io/v2alpha1\nkind: CiliumL2AnnouncementPolicy\nmetadata:\n  name: demo\nspec:\n{body}"
            )
        };
        validate_manifest_yaml(
            EditableKind::CiliumL2AnnouncementPolicy,
            "",
            &l2("  interfaces:\n    - eth0\n  loadBalancerIPs: true\n"),
        )
        .unwrap();
        for invalid in [
            l2("  interfaces: eth0\n"),
            l2("  interfaces:\n    - 1\n"),
            l2("  externalIPs: yes-please\n"),
        ] {
            assert!(
                validate_manifest_yaml(EditableKind::CiliumL2AnnouncementPolicy, "", &invalid)
                    .is_err(),
                "{invalid}"
            );
        }
    }

    #[test]
    fn cilium_warnings_flag_risky_manifest_shapes() {
        let draft = |kind: &str, api: &str, spec: &str| {
            format!("apiVersion: {api}\nkind: {kind}\nmetadata:\n  name: demo\nspec:\n{spec}")
        };
        let policy = draft(
            "CiliumNetworkPolicy",
            "cilium.io/v2",
            "  endpointSelector: {}\n  enableDefaultDeny:\n    ingress: false\n  ingress:\n    - {}\n",
        )
        .replace("  name: demo\n", "  name: demo\n  namespace: prod\n");
        let (_, object) =
            parse_manifest_create(EditableKind::CiliumNetworkPolicy, "prod", &policy).unwrap();
        let warnings = cilium_warnings(EditableKind::CiliumNetworkPolicy, "demo", &object);
        assert!(
            warnings
                .iter()
                .any(|warning| warning.contains("empty endpointSelector")),
            "{warnings:?}"
        );
        assert!(
            warnings
                .iter()
                .any(|warning| warning.contains("disables default-deny for ingress")),
            "{warnings:?}"
        );

        let group = "apiVersion: cilium.io/v2\nkind: CiliumCIDRGroup\nmetadata:\n  name: demo\nspec:\n  externalCIDRs: []\n";
        let (_, object) = parse_manifest_create(EditableKind::CiliumCIDRGroup, "", group).unwrap();
        assert!(
            cilium_warnings(EditableKind::CiliumCIDRGroup, "demo", &object)
                .iter()
                .any(|warning| warning.contains("no externalCIDRs"))
        );

        let lb = draft(
            "CiliumLoadBalancerIPPool",
            "cilium.io/v2",
            "  blocks: []\n  allowFirstLastIPs: Yes\n  disabled: true\n",
        );
        let (_, object) =
            parse_manifest_create(EditableKind::CiliumLoadBalancerIPPool, "", &lb).unwrap();
        let warnings = cilium_warnings(EditableKind::CiliumLoadBalancerIPPool, "demo", &object);
        assert!(
            warnings.iter().any(|w| w.contains("no blocks")),
            "{warnings:?}"
        );
        assert!(
            warnings.iter().any(|w| w.contains("allowFirstLastIPs")),
            "{warnings:?}"
        );
        assert!(
            warnings.iter().any(|w| w.contains("disabled")),
            "{warnings:?}"
        );

        let pod_pool = draft(
            "CiliumPodIPPool",
            "cilium.io/v2alpha1",
            "  ipv4:\n    cidrs:\n      - 10.0.0.0/16\n    maskSize: 24\n  allowFirstIP: true\n",
        );
        let (_, object) =
            parse_manifest_create(EditableKind::CiliumPodIPPool, "", &pod_pool).unwrap();
        assert!(
            cilium_warnings(EditableKind::CiliumPodIPPool, "demo", &object)
                .iter()
                .any(|warning| warning.contains("allowFirstIP"))
        );

        let l2 = draft(
            "CiliumL2AnnouncementPolicy",
            "cilium.io/v2alpha1",
            "  interfaces:\n    - eth0\n  loadBalancerIPs: false\n  externalIPs: false\n",
        );
        let (_, object) =
            parse_manifest_create(EditableKind::CiliumL2AnnouncementPolicy, "", &l2).unwrap();
        assert!(
            cilium_warnings(EditableKind::CiliumL2AnnouncementPolicy, "demo", &object)
                .iter()
                .any(|warning| warning.contains("will not announce"))
        );
    }

    #[tokio::test]
    async fn cilium_delete_preview_runs_server_side_dry_run() {
        use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let client = kube::Client::try_from(kube::Config::new(url.parse().unwrap())).unwrap();
        let kube = KubeClient::from_client(client);
        let server = tokio::spawn(async move {
            for step in 0..2 {
                let (socket, _) = listener.accept().await.unwrap();
                let mut stream = BufReader::new(socket);
                let mut line = String::new();
                stream.read_line(&mut line).await.unwrap();
                if step == 0 {
                    assert!(
                        line.starts_with("GET /apis/cilium.io/v2/ciliumcidrgroups/partners"),
                        "{line}"
                    );
                } else {
                    assert!(
                        line.starts_with("DELETE /apis/cilium.io/v2/ciliumcidrgroups/partners"),
                        "{line}"
                    );
                }
                let mut length = 0;
                loop {
                    line.clear();
                    assert!(stream.read_line(&mut line).await.unwrap() > 0);
                    if line == "\r\n" {
                        break;
                    }
                    if let Some(size) = line.to_lowercase().strip_prefix("content-length:") {
                        length = size.trim().parse().unwrap();
                    }
                }
                if step == 1 {
                    let mut body = vec![0; length];
                    stream.read_exact(&mut body).await.unwrap();
                    assert_eq!(
                        serde_json::from_slice::<Value>(&body).unwrap()["dryRun"],
                        json!(["All"])
                    );
                }
                let body = if step == 0 {
                    json!({
                        "apiVersion": "cilium.io/v2",
                        "kind": "CiliumCIDRGroup",
                        "metadata": {"name": "partners", "resourceVersion": "9"},
                        "spec": {"externalCIDRs": ["10.0.0.0/24"]}
                    })
                    .to_string()
                } else {
                    json!({
                        "apiVersion": "v1",
                        "kind": "Status",
                        "metadata": {},
                        "status": "Success",
                        "code": 200
                    })
                    .to_string()
                };
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                );
                stream
                    .get_mut()
                    .write_all(response.as_bytes())
                    .await
                    .unwrap();
            }
        });
        let preview = kube
            .preview_delete_resource(EditableKind::CiliumCIDRGroup, "", "partners")
            .await
            .unwrap();
        assert!(preview.yaml.contains("kind: CiliumCIDRGroup"));
        assert!(preview.yaml.contains("10.0.0.0/24"));
        assert!(
            preview
                .warnings
                .iter()
                .any(|warning| warning.contains("Deleting a CIDR group"))
        );
        assert!(
            preview
                .impact
                .iter()
                .any(|line| line.contains("Deletes CiliumCIDRGroup partners"))
        );
        server.await.unwrap();
    }
}
