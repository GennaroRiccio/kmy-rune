# kmy-rune user guide

[Back to the README](../README.md) · [Operations](#operations) · [Permissions](#required-cluster-permissions) · [Configuration](#configuration)

## Operations

### Creating, editing and deleting resources

For **Pods** and **Services**, click a row and select **Manifest → Edit manifest**.
For **ConfigMaps, Secrets, StatefulSets, DaemonSets, Jobs and CronJobs**, use the Actions column to edit or delete a row, and the **Create …** button in the table header to add a new object.

To create a resource, edit the template (fill in `metadata.name`, which starts empty) and select **Validate & dry-run**. Kubernetes checks the manifest without saving it; the review shows the full object that will be created. **Confirm apply** creates it with a POST, so a duplicate name fails and never overwrites an existing object. Validation errors leave the draft open.

To edit an existing resource, change the live YAML, select **Validate & dry-run**, review the diff, then choose **Confirm apply**, **Edit** or **Cancel**. The editor sends a JSON merge patch pinned to the resource version read when you opened it. If the object changes meanwhile, copy your draft, cancel and reopen the editor to reconcile it with the latest version. Most Pod spec fields are immutable; edit the owning workload's template for lasting changes to managed Pods. Validation and save errors leave the draft open.

**Delete** asks for confirmation and uses Kubernetes' default propagation policy. Deleting a StatefulSet, DaemonSet, Job or CronJob therefore leaves the handling of owned Pods to Kubernetes' default. Secrets show their values as base64 YAML in the editor; handle that draft as sensitive.

Calico and Cilium resources in their tabs use the same manifest editor and confirmation flow, including delete dry-run review and explicit **Confirm delete**. Cilium write actions appear per kind only when the CRD/version is served and listed successfully; risk warnings require explicit acknowledgment before **Confirm apply**. Internal provider resources remain read-only.

### Applying a Deployment

Select the namespace first (All targets `default`), then open **Deployments → Apply YAML**.
Paste one or more YAML documents separated by `---` (for example a Deployment and
its Service), or choose a YAML/JSON file with **Choose file…** / enter a local path
and press **Load file**. The native file picker auto-loads the selected manifest.
Loaded files must be UTF-8, non-empty and at most 2 MiB; a UTF-8 BOM is stripped.
File errors leave the current draft untouched. **Validate & dry-run** parses every
document, rejects duplicate resources, cluster-scoped resources and objects targeting
another namespace, then asks Kubernetes to validate each namespaced resource and runs
server-side apply without persisting it. Review the per-resource diff against the live
objects. **Edit** discards the preview; **Confirm apply** submits the reviewed patches
in document order without forcing field ownership. Conflicts require a fresh preview.
If a later resource fails during apply, the error reports how many resources were
already applied. The diff omits status and server bookkeeping.

### Pod terminal and port forwarding

Both tools start from a pod:

1. Open **Pods** and click the pod (the row opens the inspector).
2. Select **Terminal & ports**. The app switches to **Networking → Connections** with that pod as the target and its containers listed.
3. For a shell, choose a container and press **Open sh** or **Open bash**. The image must contain the chosen shell; distroless and other minimal images have neither. Click the terminal pane to focus it, then type directly; **Ctrl+C** sends an interrupt and **Close** disconnects. Only one terminal session is kept at a time, so close the current one before opening another container.
4. For port forwarding, enter the **Pod port** and leave **Local (auto)** blank unless you need a specific local port. Press **Forward**. The row in **Connections** shows the `127.0.0.1` address, active clients and any forwarding error; **Stop** closes the listener and all active clients. Use **Choose pod** to return to Pods and retarget.

Leaving **Connections** keeps active sessions running so you can return to them later; use **Close** or **Stop** to end them. Switching clusters clears both the terminal and all forwards.

### Live updates

Each built-in resource list (including ConfigMaps, Secrets, StatefulSets, DaemonSets, Jobs and CronJobs) starts with a snapshot and follows Kubernetes Watch.
Changes are grouped over 100 ms. When a stream fails, the last snapshot stays
visible and the app retries with a new list at `ui.refresh_interval_secs`
(minimum 5 seconds). **Refresh** starts a fresh list immediately. Metrics,
Gateway API resources, Calico and Cilium summaries and alert evaluation still
run on the interval.

## Required cluster permissions

Grant access only to the resources and actions you need. `list` and `watch`
on Secrets can return their contents even when the inventory hides the values.
Treat `pods/exec` as permission to run commands inside containers.

| Verbs | Resources |
| --- | --- |
| `get`, `list` | `pods`, `nodes`, `namespaces`, `deployments`, `services`, `persistentvolumes`, `persistentvolumeclaims`, `events`, `configmaps`, `secrets`, `statefulsets`, `daemonsets`, `jobs`, `cronjobs` |
| `list` | `replicasets` (`apps`, to identify Pods owned by a Deployment) |
| `get`, `list` | `ingresses`, `networkpolicies` (`networking.k8s.io`), `endpointslices` (`discovery.k8s.io`), `ingressclasses` (optional) |
| `get`, `list` | `gateways`, `httproutes` (`gateway.networking.k8s.io`, optional — the tabs stay hidden without them) |
| `get`, `list` | `ippools`, `ipamblocks`, `blockaffinities`, `networkpolicies`, `globalnetworkpolicies`, `stagednetworkpolicies`, `stagedglobalnetworkpolicies`, `stagedkubernetesnetworkpolicies`, `bgpconfigurations`, `bgppeers`, `hostendpoints`, `networksets`, `globalnetworksets`, `felixconfigurations`, `kubecontrollersconfigurations`, `ipamconfigs`, `ipreservations`, `tiers`, `caliconodestatuses` (`crd.projectcalico.org`) and `installations` (`operator.tigera.io`) — optional read-only overview; `caliconodestatuses` supplies BGP session/peer diagnostics and the Calico tab stays hidden without the core CRDs |
| `get`, `list` | `ciliumnodes`, `ciliumnetworkpolicies`, `ciliumclusterwidenetworkpolicies`, `ciliumendpoints`, `ciliumidentities`, `ciliumcidrgroups`, `ciliumloadbalancerippools`, `ciliumnodeconfigs` (`cilium.io/v2`), `ciliumpodippools`, `ciliuml2announcementpolicies` (`cilium.io/v2alpha1`) and `configmaps` in `kube-system` (`cilium-config`) — optional Cilium overview; the Cilium tab stays hidden without the core CRDs (`ciliumnodes` / `ciliumnetworkpolicies`), and optional or refused kinds degrade into access warnings |
| `get`, `list`, `create`, `update`, `patch`, `delete` | `ciliumnetworkpolicies`, `ciliumclusterwidenetworkpolicies`, `ciliumcidrgroups`, `ciliumloadbalancerippools` (`cilium.io/v2`), `ciliumpodippools`, `ciliuml2announcementpolicies` (`cilium.io/v2alpha1`) — Cilium editor, dry-run validation and mutations. Editing is enabled per kind only when that CRD/version was listed successfully in the Cilium snapshot; absent or refused kinds hide action buttons and reject writes with a notice. `ciliumnodes`, `ciliumendpoints` and `ciliumidentities` remain read-only |
| `get`, `list`, `create`, `update`, `patch`, `delete` | `networkpolicies`, `globalnetworkpolicies`, `stagednetworkpolicies`, `stagedglobalnetworkpolicies`, `stagedkubernetesnetworkpolicies`, `ippools`, `bgpconfigurations`, `bgppeers`, `hostendpoints`, `networksets`, `globalnetworksets`, `felixconfigurations`, `kubecontrollersconfigurations`, `ipamconfigs`, `ipreservations`, `tiers` (`projectcalico.org/v3`) — Calico editor, dry-run validation and mutations; never writes to `crd.projectcalico.org`. Discovery of `projectcalico.org/v3` (`get` on the group/version) is required before edits are enabled; 404/403 show an explicit read-only notice |
| `watch` | `pods`, `nodes`, `namespaces`, `deployments`, `services`, `persistentvolumes`, `persistentvolumeclaims`, `events`, `ingresses`, `networkpolicies`, `endpointslices`, `configmaps`, `secrets`, `statefulsets`, `daemonsets`, `jobs`, `cronjobs` (optional; falls back to listing) |
| `create` | `namespaces`, `configmaps`, `secrets`, `statefulsets`, `daemonsets`, `jobs`, `cronjobs` |
| `delete` | `pods`, `namespaces`, `deployments`, `configmaps`, `secrets`, `statefulsets`, `daemonsets`, `jobs`, `cronjobs` |
| `patch` | `nodes` (cordon/uncordon), `deployments` (scale, restart, dry-run, apply) |
| `patch` | `pods`, `services`, `configmaps`, `secrets`, `statefulsets`, `daemonsets`, `jobs`, `cronjobs` (manifest dry-run and save) |
| `get` | `pods/log` (Logs tab), `pods/exec` (terminal and file reading), `pods/portforward` (TCP forwarding) |
| `create` | `pods/exec`, `pods/portforward` where required by the API server for WebSocket upgrades |
| `get`, `list` | `metrics.k8s.io` nodes and pods (optional) |

For multi-document apply, grant `get` and `patch` on each target resource.
Server-side dry-run requires the same authorization as a live request.

### Calico capability and security matrix

| Resource | Read path | Write path | Notes |
| --- | --- | --- | --- |
| `installations` (`operator.tigera.io/v1`) | `operator.tigera.io/v1` | none | Operator-managed, read-only; variant and status conditions are shown. |
| `networkpolicies`, `globalnetworkpolicies`, `stagednetworkpolicies`, `stagedglobalnetworkpolicies`, `stagedkubernetesnetworkpolicies`, `ippools`, `bgpconfigurations`, `bgppeers`, `hostendpoints`, `networksets`, `globalnetworksets`, `felixconfigurations`, `kubecontrollersconfigurations`, `ipamconfigs`, `ipreservations`, `tiers` | `crd.projectcalico.org/v1` | `projectcalico.org/v3` only | Discovered through the YAML editor and guarded by server-side dry-run, `resourceVersion` pinning, diff review, impact/risk summaries (risks require explicit acknowledgment) and exact confirmation. Deletes use a dry-run preview with removed manifest, impact and warnings before confirmation. |
| `ipamblocks`, `blockaffinities` | `crd.projectcalico.org/v1` | none | Internal IPAM state, read-only; IPAM blocks feed pool utilization and exhaustion diagnostics. |
| `caliconodestatuses` | `crd.projectcalico.org/v1` | none | Internal BGP/BIRD status, read-only; absent CRD or objects degrade gracefully. |

No code path writes to `crd.projectcalico.org`. `projectcalico.org/v3` availability is probed before edits are enabled (200 available; 404, 403 or probe failure shows a notice and disables write actions), and errors from v3 operations distinguish missing API (404) from authorization failures (403).

### Cilium capability matrix

| Resource | Read path | Write path | Gating | Notes, risks and limits |
| --- | --- | --- | --- | --- |
| `ciliumnetworkpolicies` | `cilium.io/v2` | `cilium.io/v2` | Listed in `available_kinds` (`CiliumNetworkPolicy`) and RBAC allowed | Namespaced policy exploration and editing through the shared manifest editor: server-side dry-run, `resourceVersion` pinning, diff review, impact/risk summaries with explicit acknowledgment and exact confirmation. Edits warn about broad selectors and disabled default-deny; deletes use the shared delete dry-run preview with risk review and explicit confirmation. Concurrent changes return a 409 conflict instead of overwriting. |
| `ciliumclusterwidenetworkpolicies` | `cilium.io/v2` | `cilium.io/v2` | Listed in `available_kinds` (`CiliumClusterwideNetworkPolicy`) and RBAC allowed | Clusterwide policy exploration and editing with cluster-wide risk warnings; same dry-run, diff, versioned patch and delete dry-run preview flow. Broad clusterwide rules can affect every namespace. |
| `ciliumcidrgroups` | `cilium.io/v2` | `cilium.io/v2` | Listed in `available_kinds` (`CiliumCIDRGroup`) and RBAC allowed | Optional, editable when served and listed; warns when CIDR groups have no CIDRs and lists referencing policies on edit/delete previews. Deleting a referenced group can change policy enforcement. |
| `ciliumloadbalancerippools` | `cilium.io/v2` | `cilium.io/v2` | Listed in `available_kinds` (`CiliumLoadBalancerIPPool`) and RBAC allowed | Optional, editable when served and listed; validates overlapping CIDRs against existing pools and within the manifest, warns about empty/disabled pools and `allowFirstLastIPs`, and flags deletion when only one pool remains. Risks include address collisions and losing the last pool for LoadBalancer services. |
| `ciliumpodippools` | `cilium.io/v2alpha1` | `cilium.io/v2alpha1` | Listed in `available_kinds` (`CiliumPodIPPool`) and RBAC allowed | Optional unstable API; editable only when the version is served and listed successfully. Validates overlapping CIDRs and warns about `allowFirstIP`/`allowLastIP` and deleting the only pool. Absent `v2alpha1` is skipped without an access warning. |
| `ciliuml2announcementpolicies` | `cilium.io/v2alpha1` | `cilium.io/v2alpha1` | Listed in `available_kinds` (`CiliumL2AnnouncementPolicy`) and RBAC allowed | Optional unstable API; editable only when the version is served and listed successfully, with warnings when both load-balancer and external-IP announcements are disabled. Changes affect L2 advertisement and require the Cilium L2/Helm feature to be enabled. |
| `ciliumnodes`, `ciliumendpoints`, `ciliumidentities`, `ciliumnodeconfigs` | `cilium.io/v2` (`ciliumnodeconfigs` also `v2alpha1`) | none | Read-only; first three listed in `available_kinds`, `ciliumnodeconfigs` not listed | Internal or node-level resources, always read-only. Node IPAM usage, depleted pod CIDRs and operator errors feed the diagnostics panel. Risks are limited to information disclosure; no write path exists in the app. |
| `configmaps` (`cilium-config` in `kube-system`) | `v1` | none | Optional read; refused read becomes an access warning | Parsed for display and configuration diagnostics only; never written by the Cilium integration. Missing data yields configuration warnings/defaults. |
| Pods, Events and Namespaces (core `v1` watches) | `v1` | none | Existing global watches and RBAC | Used for Cilium component pod health/restarts, optional Hubble Relay/UI pod presence and Cilium/Hubble events. Diagnostics do not exec into pods and never require `pods/exec`; visibility depends on the watched namespaces. |

Cilium editing writes through the public `cilium.io` CRDs. Actions are gated per kind by the snapshot's successfully listed resources (`available_kinds`): if a CRD or version is absent, or list access is refused, its buttons are hidden and the write guard rejects the action with a notice. API errors distinguish a missing CRD/object (404) from an RBAC denial (403) and name the failing `cilium.io` API version. Absent optional kinds are skipped and refused/failed reads become access warnings without breaking the rest of the view. Guardrails complement the server-side dry-run: manifest validation rejects malformed policy rules and pod/LB pool CIDR overlaps (including within one manifest), content-aware warnings cover broad policy selectors, disabled default-deny, empty pools/CIDR groups and risky pool options, and delete previews surface policy references to CIDR groups plus single-pool deletion warnings.

Partial-permission hardening is covered by mock tests: a 403 on one core resource still yields a snapshot when the other core resource is readable, absent `v2alpha1` kinds are skipped silently, and a refused `cilium-config` read becomes a warning. Write actions for unlisted kinds are rejected with a notice pointing to the partial-view warnings, while listed kinds remain editable. A dedicated test verifies that access warnings also appear in the diagnostics panel.

The **Cilium → Diagnostics** panel summarizes access warnings, Cilium component pod readiness/restarts and container states, non-ready or identity-less `CiliumEndpoint` objects, node IPAM operator errors, depleted pod CIDRs and missing CIDRs/pools, configuration anomalies (CNI chaining, invalid or conflicting kube-proxy replacement, missing IPAM, Hubble enabled without Relay), broad/disabled-default-deny policies, empty CIDR groups or pools, and recent Cilium/Hubble warning events. The optional **Hubble** section reports Relay and UI pod presence from the current pod snapshot without making Hubble a prerequisite, and recent Cilium/Hubble events are shown separately. Missing `pods/exec` permissions are not required; runtime diagnostics rely on the existing snapshot, pod list and events.

In **Cilium → Policies**, select a row to inspect a namespaced or clusterwide policy. Search matches names, selectors and rule details. Clusterwide policies remain visible with a namespace selected. Kubernetes `NetworkPolicy` objects stay in **Network Policies**.

The policy explorer shows each `spec` or `specs` entry separately, including selectors, entities, CIDR exceptions, port ranges and their HTTP/DNS filters. An empty `endpointSelector` selects all endpoints in scope. By default, a nonempty allow or deny list triggers default-deny for that direction: `[{}]` contributes no peers, while `[]` and omitted lists have no effect. The panel shows `enableDefaultDeny` overrides. Matching denies take precedence, and L7 restrictions can still apply when default-deny is disabled. These are per-policy settings; the explorer does not simulate effective traffic. When editing is available, the policy detail and supported resource rows expose the shared manifest editor and delete preview.

### Cilium limits and live validation

- `v2alpha1` resources (`CiliumPodIPPool`, `CiliumL2AnnouncementPolicy`) are optional and may change or be absent between Cilium releases; when unavailable their rows stay read-only or hidden and writes are rejected.
- `generic-veth` chaining runs Cilium on top of another CNI. Some Cilium dataplane features and debugging workflows differ, so the diagnostics report the chaining mode as informational context.
- Hubble Relay and UI are optional Helm-gated components. Their status is inferred from watched pod names/labels only; missing Hubble components do not disable Cilium networking, policies or edits.
- Diagnostics rely on the Cilium snapshot, watched pods and events. The app does not run `cilium-dbg` or exec into agent pods, and the policy explorer does not simulate effective traffic.
- Internal resources (`ciliumnodes`, `ciliumendpoints`, `ciliumidentities`, `ciliumnodeconfigs` and `cilium-config`) are never written by the app.

Live validation is opt-in and uses ignored tests when `KUBECONFIG` points at a test cluster:

```sh
cargo test --locked live_cilium_snapshot_reports_cluster_state -- --ignored --nocapture
cargo test --locked live_cilium_manifest_dry_run_roundtrip -- --ignored --nocapture
```

The snapshot test is read-only and checks that the cluster exposes the Cilium core kinds and nodes. The roundtrip test creates a uniquely named temporary namespace, previews a `CiliumNetworkPolicy` create/edit/delete through server-side dry-run, applies the changes, refreshes on 409 conflicts and deletes the namespace afterwards. Mock tests cover rule parsing, filtering, refresh, validation, guardrail warnings, diagnostics, Hubble/event sections, headless empty/partial views, partial permissions and Cilium CRUD/delete dry-run and versioned apply.

## Configuration

Create a `kmy-rune.toml` in the working directory, or pass `--config <path>`.

Select the context name in the toolbar to switch clusters. The app reads
`--kubeconfig`, `KUBECONFIG` (including platform-separated file lists), or
`~/.kube/config`. The initial context comes from `[kubernetes].context` or
the current context in that file. Switching never changes kubectl's context.
Close open editors first. The app checks `/version` before switching; if
that fails the current session stays active. A successful switch stops old
watches and log streams and opens Overview with all namespaces selected.
All keys can be overridden with `KMY_RUNE_` environment variables.

```toml
[kubernetes]
default_namespace = "production"
# Leave unset to use the kubeconfig's current context.
# context = "my-context"
request_timeout_secs = 30

[ui]
window_width = 1400
window_height = 900
theme = "dark"            # "dark" | "light" | "system"
refresh_interval_secs = 30
window_title = "My Kubernetes Manager"

[metrics]
enabled = true
scrape_interval_secs = 15

[alerting]
enabled = false # Configure a real notification channel before enabling alerts.
check_interval_secs = 60

[[alerting.notifications]]
name = "slack-ops"
type = "slack"
config = { webhook_url = "https://hooks.slack.com/services/..." }

[[alerting.rules]]
name = "pod-crashloop"
resource_type = "Pod"
condition = "CrashLoopBackOff"
severity = "critical"
channels = ["slack-ops"]
```

### Runtime UI state

The theme and the namespace filter are written to a separate file, so the
config above is never rewritten:

| Platform | Path |
| --- | --- |
| Linux | `$XDG_CONFIG_HOME/kmy-rune/ui-state.toml` (or `~/.config/…`) |
| macOS | `~/Library/Application Support/kmy-rune/ui-state.toml` |
| Windows | `%APPDATA%\kmy-rune\ui-state.toml` |
