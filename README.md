# kmy-rune

A Kubernetes cluster management GUI built in Rust, with a native GPU-rendered UI via the [Rune](https://github.com/anomalyco/rune) framework. The interface follows the OpenCode design system (`rune-kit` + `rune-theme-opencode`).

## Features

- **Overview** — headline cluster counters, pod phase distribution with a per-namespace breakdown, workload readiness bars for Deployments, StatefulSets, DaemonSets and Jobs (plus a CronJob summary), needs-attention items and recent alerts
- **Command palette** — press `Ctrl+K` (⌘K on macOS) to jump to any tab or run Refresh, Toggle theme and Create namespace from the keyboard
- **Nodes** — list, cordon, uncordon, and an inspector with capacity/allocatable, addresses, taints, conditions, labels, recent events and YAML manifest
- **Namespaces** — list, create, delete, browse the pods of a namespace, and an inspector with conditions, labels, recent events and manifest
- **Pods** — list, delete, phase tracking (CrashLoopBackOff, ImagePullBackOff, Terminating, …), plus a detail panel with a describe view (node, IPs, QoS, conditions, containers, volumes, labels) and the live manifest as YAML
- **Deployments** — list, scale, restart, delete, apply YAML via server-side apply, and inspect rollout status, replica counts, conditions, owned Pods, recent Deployment events and the live YAML manifest
- **StatefulSets, DaemonSets, Jobs and CronJobs** — live inventories with replica/readiness health, completion/failure counts, schedules, images and age; create, edit and delete them from the table
- **ConfigMaps and Secrets** — live inventories with keys, data size, type, immutability and age. Values are loaded only when you open the manifest editor; Secret values are shown as base64 YAML there. Create, edit and delete both from the table.
- **Create resources** — create ConfigMaps, Secrets, StatefulSets, DaemonSets, Jobs and CronJobs from a YAML template, validate with a dry-run, review the diff and confirm
- **Edit manifest** — edit existing Pods, Services, ConfigMaps, Secrets, StatefulSets, DaemonSets, Jobs and CronJobs in YAML, validate against the cluster and review the diff before saving. Deleting supported mutable resources asks for confirmation.
- **Services** — list with type, cluster IP and ports, the number of Ingresses routing to it and its endpoint health, plus an inspector with ports, selector, labels, recent events and manifest
- **Ingresses** — hosts, class, paths and backends, TLS, load-balancer address, with a rule-by-rule detail panel and dangling-backend detection
- **Endpoints** — ready / not-ready addresses per Service (via EndpointSlices), the fastest answer to "the Service exists but nothing answers"
- **Network Policies** — selectors, ingress/egress rules and ports in plain language, with the pods each policy actually covers
- **Calico** — operator Installation and component status, IP pools and IPAM blocks, BGP configurations/peers, a policy explorer (namespaced, global and staged) with readable rules, plus host endpoints, network sets, Felix/controllers/IPAM configs, IP reservations and tiers; shown only when Calico CRDs are detected. Policies, IP pools, BGP configurations/peers, host endpoints, network sets, Felix/kube-controllers/IPAM configs, IP reservations and tiers can be created, edited and deleted through `projectcalico.org/v3` using the shared YAML editor with server-side dry-run, `resourceVersion` pinning and diff confirmation. Availability of `projectcalico.org/v3` is probed explicitly: when missing (404), forbidden (403) or unreachable, the overview stays readable, a clear notice is shown and edit actions are disabled. Calico list calls tolerate partial permissions: readable resources still render while refused or failed kinds are listed in a "Partial Calico view" notice and access diagnostics, and an unreadable core (neither Installation nor IPPool readable) is reported as an error instead of being mistaken for an absent installation. A diagnostics panel highlights operator Installation conditions (degraded/unavailable), component pod failures/restarts, IPAM pool utilization and exhausted blocks, non-established BGP peer sessions from `CalicoNodeStatus` objects, and recent Calico warning events; Installation conditions, IPAM utilization per pool and BGP agent/peer state are displayed in dedicated sections. Safe edits include guardrails: IP pool CIDR, block size and cross-pool overlap checks plus BGP AS number/peer IP validation run before dry-run; every edit preview shows an impact summary and risk warnings (default IP pools, global policies, BGP changes) that must be acknowledged before applying; Calico deletes run a server-side dry-run and show the removed manifest, impact and warnings (including allocated IPAM blocks for pools in use) before confirmation. Internal IPAM blocks, the operator Installation and `crd.projectcalico.org` objects remain read-only
- **Cilium** — read-only overview shown only when Cilium CRDs are detected: `cilium-config` configuration (chaining, routing, IPAM, kube-proxy replacement, Hubble, masquerade), Cilium component pods, `CiliumNode` addresses/IPAM pools, `CiliumEndpoint` and identity counts, a searchable `CiliumNetworkPolicy`/`CiliumClusterwideNetworkPolicy` explorer with L3/L4/L7 rules and directional default-deny settings, `CiliumCIDRGroup`, load balancer IP pools, Pod IP pools and L2 announcement policies. Optional CRDs and `v2alpha1` kinds degrade gracefully when absent; partial permissions render the readable subset with a "Partial Cilium view" notice and access warnings, while an unreadable core is reported as an error rather than mistaken for an absent installation
- **Gateways / HTTP Routes** — Gateway API resources, shown only when the CRDs are installed (v1 or v1beta1)
- **Volumes** — PersistentVolumes and PersistentVolumeClaims
- **Metrics** — node CPU and RAM (GiB), peaks, sample values on hover, 5/15/60-minute or full history, top 50 pods by CPU or RAM via metrics-server (optional). History holds up to 240 samples per node in memory.
- **Terminal** — open **Pods**, click a pod, choose **Terminal & ports** in the inspector, pick a container and start `sh` or `bash` if the image includes it. The terminal opens in **Networking → Connections**. Click the terminal to focus it; use **Close** to disconnect.
- **Port forwarding** — from the same **Terminal & ports** panel, enter a TCP pod port (1–65535) and optionally a local port (leave blank for automatic assignment), then press **Forward**. The `127.0.0.1` listener and its live status appear in **Connections**, with active client counts, errors and **Stop**. Each client starts a separate Kubernetes stream; **Stop** closes the listener and its clients. Switching clusters closes all forwards and the terminal.
- **Logs** — live tail with level colours, container picker (including init containers), previous-instance logs after a restart, case-insensitive search filter, pause/resume with buffered lines, copy to clipboard, and export the visible lines to a `.log` file
- **Read a file inside a container** — through `pods/exec` (`cat`, capped at 256 KiB)
- **Events** — filter warnings only, inspect the full message
- **Alerts** — active alerts from the rule engine
- **App Logs** — the application's own `tracing` output, in a tab
- **Search and namespace filter** — the filter persists across launches, as does the theme

Virtualised pod and event tables stay responsive with thousands of rows.

### Creating, editing and deleting resources

For **Pods** and **Services**, click a row and select **Manifest → Edit manifest**.
For **ConfigMaps, Secrets, StatefulSets, DaemonSets, Jobs and CronJobs**, use the Actions column to edit or delete a row, and the **Create …** button in the table header to add a new object.

To create a resource, edit the template (fill in `metadata.name`, which starts empty) and select **Validate & dry-run**. Kubernetes checks the manifest without saving it; the review shows the full object that will be created. **Confirm apply** creates it with a POST, so a duplicate name fails and never overwrites an existing object. Validation errors leave the draft open.

To edit an existing resource, change the live YAML, select **Validate & dry-run**, review the diff, then choose **Confirm apply**, **Edit** or **Cancel**. The editor sends a JSON merge patch pinned to the resource version read when you opened it. If the object changes meanwhile, copy your draft, cancel and reopen the editor to reconcile it with the latest version. Most Pod spec fields are immutable; edit the owning workload's template for lasting changes to managed Pods. Validation and save errors leave the draft open.

**Delete** asks for confirmation and uses Kubernetes' default propagation policy. Deleting a StatefulSet, DaemonSet, Job or CronJob therefore leaves the handling of owned Pods to Kubernetes' default. Secrets show their values as base64 YAML in the editor; handle that draft as sensitive.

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

## Requirements

- Rust (edition 2024)
- A reachable Kubernetes cluster, or `~/.kube/config` for local dev
- On Linux: Wayland or X11, with WGPU-compatible GPU drivers (for the Rune UI)
- metrics-server in the cluster is **optional** — only needed for CPU/memory data

### Required cluster permissions

| Verbs | Resources |
| --- | --- |
| `get`, `list` | `pods`, `nodes`, `namespaces`, `deployments`, `services`, `persistentvolumes`, `persistentvolumeclaims`, `events`, `configmaps`, `secrets`, `statefulsets`, `daemonsets`, `jobs`, `cronjobs` |
| `list` | `replicasets` (`apps`, to identify Pods owned by a Deployment) |
| `get`, `list` | `ingresses`, `networkpolicies` (`networking.k8s.io`), `endpointslices` (`discovery.k8s.io`), `ingressclasses` (optional) |
| `get`, `list` | `gateways`, `httproutes` (`gateway.networking.k8s.io`, optional — the tabs stay hidden without them) |
| `get`, `list` | `ippools`, `ipamblocks`, `blockaffinities`, `networkpolicies`, `globalnetworkpolicies`, `stagednetworkpolicies`, `stagedglobalnetworkpolicies`, `stagedkubernetesnetworkpolicies`, `bgpconfigurations`, `bgppeers`, `hostendpoints`, `networksets`, `globalnetworksets`, `felixconfigurations`, `kubecontrollersconfigurations`, `ipamconfigs`, `ipreservations`, `tiers`, `caliconodestatuses` (`crd.projectcalico.org`) and `installations` (`operator.tigera.io`) — optional read-only overview; `caliconodestatuses` supplies BGP session/peer diagnostics and the Calico tab stays hidden without the core CRDs |
| `get`, `list` | `ciliumnodes`, `ciliumnetworkpolicies`, `ciliumclusterwidenetworkpolicies`, `ciliumendpoints`, `ciliumidentities`, `ciliumcidrgroups`, `ciliumloadbalancerippools`, `ciliumnodeconfigs` (`cilium.io/v2`), `ciliumpodippools`, `ciliuml2announcementpolicies` (`cilium.io/v2alpha1`) and `configmaps` in `kube-system` (`cilium-config`) — optional read-only Cilium overview; the Cilium tab stays hidden without the core CRDs (`ciliumnodes` / `ciliumnetworkpolicies`), and optional or refused kinds degrade into access warnings |
| `get`, `list`, `create`, `update`, `patch`, `delete` | `networkpolicies`, `globalnetworkpolicies`, `stagednetworkpolicies`, `stagedglobalnetworkpolicies`, `stagedkubernetesnetworkpolicies`, `ippools`, `bgpconfigurations`, `bgppeers`, `hostendpoints`, `networksets`, `globalnetworksets`, `felixconfigurations`, `kubecontrollersconfigurations`, `ipamconfigs`, `ipreservations`, `tiers` (`projectcalico.org/v3`) — Calico editor, dry-run validation and mutations; never writes to `crd.projectcalico.org`. Discovery of `projectcalico.org/v3` (`get` on the group/version) is required before edits are enabled; 404/403 show an explicit read-only notice |
| `watch` | `pods`, `nodes`, `namespaces`, `deployments`, `services`, `persistentvolumes`, `persistentvolumeclaims`, `events`, `ingresses`, `networkpolicies`, `endpointslices`, `configmaps`, `secrets`, `statefulsets`, `daemonsets`, `jobs`, `cronjobs` (optional; falls back to listing) |
| `create` | `namespaces`, `configmaps`, `secrets`, `statefulsets`, `daemonsets`, `jobs`, `cronjobs` |
| `delete` | `pods`, `namespaces`, `deployments`, `configmaps`, `secrets`, `statefulsets`, `daemonsets`, `jobs`, `cronjobs` |
| `patch` | `nodes` (cordon/uncordon), `deployments` (scale, restart, dry-run, apply) |
| `patch` | `pods`, `services`, `configmaps`, `secrets`, `statefulsets`, `daemonsets`, `jobs`, `cronjobs` (manifest dry-run and save) |
| `get` | `pods/log` (Logs tab), `pods/exec` (terminal and file reading), `pods/portforward` (TCP forwarding) |
| `create` | `pods/exec`, `pods/portforward` where required by the API server for WebSocket upgrades |
| `get`, `list` | `metrics.k8s.io` nodes and pods (optional) |

A read-only role works for everything except actions: the UI shows the API error and keeps running.

### Calico capability and security matrix

| Resource | Read path | Write path | Notes |
| --- | --- | --- | --- |
| `installations` (`operator.tigera.io/v1`) | `operator.tigera.io/v1` | none | Operator-managed, read-only; variant and status conditions are shown. |
| `networkpolicies`, `globalnetworkpolicies`, `stagednetworkpolicies`, `stagedglobalnetworkpolicies`, `stagedkubernetesnetworkpolicies`, `ippools`, `bgpconfigurations`, `bgppeers`, `hostendpoints`, `networksets`, `globalnetworksets`, `felixconfigurations`, `kubecontrollersconfigurations`, `ipamconfigs`, `ipreservations`, `tiers` | `crd.projectcalico.org/v1` | `projectcalico.org/v3` only | Discovered through the YAML editor and guarded by server-side dry-run, `resourceVersion` pinning, diff review, impact/risk summaries (risks require explicit acknowledgment) and exact confirmation. Deletes use a dry-run preview with removed manifest, impact and warnings before confirmation. |
| `ipamblocks`, `blockaffinities` | `crd.projectcalico.org/v1` | none | Internal IPAM state, read-only; IPAM blocks feed pool utilization and exhaustion diagnostics. |
| `caliconodestatuses` | `crd.projectcalico.org/v1` | none | Internal BGP/BIRD status, read-only; absent CRD or objects degrade gracefully. |

No code path writes to `crd.projectcalico.org`. `projectcalico.org/v3` availability is probed before edits are enabled (200 available; 404, 403 or probe failure shows a notice and disables write actions), and errors from v3 operations distinguish missing API (404) from authorization failures (403).

### Cilium capability matrix (Phase 2)

| Resource | Read path | Write path | Notes |
| --- | --- | --- | --- |
| `ciliumnodes`, `ciliumnetworkpolicies` | `cilium.io/v2` | none | Core detection and namespaced policy exploration. |
| `ciliumclusterwidenetworkpolicies`, `ciliumendpoints`, `ciliumidentities`, `ciliumcidrgroups`, `ciliumloadbalancerippools`, `ciliumnodeconfigs` | `cilium.io/v2` | none | Optional; absent CRDs are skipped and refused/failed reads become access warnings. |
| `ciliumpodippools`, `ciliuml2announcementpolicies` | `cilium.io/v2alpha1` | none | Optional unstable APIs; only read when served by the cluster. |
| `configmaps` (`cilium-config` in `kube-system`) | `v1` | none | Parsed for display only; a refused read becomes an access warning. |

In **Cilium → Policies**, select a row to inspect a namespaced or clusterwide policy. Search matches names, selectors and rule details. Clusterwide policies remain visible with a namespace selected. Kubernetes `NetworkPolicy` objects stay in **Network Policies**.

The read-only explorer shows each `spec` or `specs` entry separately, including selectors, entities, CIDR exceptions, port ranges and their HTTP/DNS filters. An empty `endpointSelector` selects all endpoints in scope. By default, a nonempty allow or deny list triggers default-deny for that direction: `[{}]` contributes no peers, while `[]` and omitted lists have no effect. The panel shows `enableDefaultDeny` overrides. Matching denies take precedence, and L7 restrictions can still apply when default-deny is disabled. These are per-policy settings; the explorer does not simulate effective traffic. Tests cover rule parsing, filtering, refresh and headless detail navigation.

## Build & Run

```sh
cargo build --release
cargo run -- --help
```

```
Options:
  --kubeconfig <PATH>   Path to kubeconfig (default: ~/.kube/config or KUBECONFIG env)
  --config <PATH>       Path to kmy-rune.toml (default: ./kmy-rune.toml)
  --log-level <LEVEL>   Tracing level: trace, debug, info, warn, error
  --json-logs           Emit JSON-formatted logs
```

`--log-level debug` also fills the App Logs tab with everything the worker does.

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
enabled = true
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

## Development

```sh
cargo check       # fast typecheck
cargo test        # unit tests (no cluster needed)
cargo clippy      # lint
cargo fmt         # format
```

The tests cover manifest validation, create/edit/delete flows and versioned patches against a mock API, multi-document Deployment Apply YAML preview/apply, loading from local files and the file picker, Calico dynamic parsing/filtering/policy selection, missing-CRD detection, `projectcalico.org/v3` availability probing (200/403/404), explicit 403/404 error messages, disabled-edit UI state, `projectcalico.org/v3` dry-run/create/delete flows, Calico field validation, CIDR overlap checks, risk-acknowledgment gates, delete dry-run preview and affected IPAM block warnings, Calico diagnostics (Installation conditions, pod/container issues, IPAM utilization/exhaustion, BGP peer state from `CalicoNodeStatus`, warning events), partial-permission snapshots (optional 403 responses record access warnings while readable core data loads, unreadable core remains an error), Forbidden/Error v3 read-only UI coverage, access-warning rendering and diagnostics, full risky-edit confirm dispatch, delete-preview error/cancel states, Cilium dynamic parsing, missing-CRD detection, partial-permission snapshots with access warnings, read-only Cilium overview rendering and optional-tab gating, watch updates, CPU/memory parsing, the metrics ring buffer, filtering
and namespace selection, dialogs, toasts, theme/namespace persistence, the
app log buffer, the `Ctrl+K` palette, Node/Service/Namespace inspectors,
Logs search/pause/copy/export, the Overview workload distribution helpers, port validation and the terminal/port-forward session relays — none of them need a cluster. Integration checks (list, scale,
logs, exec) require `KUBECONFIG` pointing to a live cluster. A read-only Calico live smoke test is opt-in:
`cargo test --locked live_calico_snapshot_reports_cluster_state -- --ignored --nocapture`; the Cilium equivalent is `cargo test --locked live_cilium_snapshot_reports_cluster_state -- --ignored --nocapture`.

CI builds and tests on Linux, Windows and macOS (`.github/workflows/rust.yml`)
and lints with `clippy --all-targets`.

## Status

Feature-complete for day-to-day cluster operations: every tab is backed by real
API calls, destructive actions ask for confirmation, and the result of each
action is reported with a toast. The UI uses the OpenCode design system
(`rune-kit`), with a runtime theme toggle and persisted preferences.

Motion comes from Rune's spring tokens: table rows rise 4 pt as they enter,
detail panels slide up from the bottom edge, the "Refreshing…" pill pulses
while a refresh runs, a pod name flies from its row into the Logs header, and
confirmation dialogs scale up with a small bounce. Everything follows the OS
reduce-motion setting.

Known gaps: the email notification channel is not implemented (Slack, webhook and desktop are); Pods and Services remain edit-only via their manifest tabs (no create/delete); Deployment Apply YAML accepts only namespaced resources; Calico edits target `projectcalico.org/v3` only (internal `crd.projectcalico.org` resources are never written directly); when `projectcalico.org/v3` is unavailable or forbidden the UI shows the reason and keeps Calico read-only; Calico guardrails are intentionally conservative—validation and risk warnings happen before they reach the API server and the API server remains the final authority; internal IPAM blocks and the operator Installation remain read-only, and unset encapsulation fields display as `unset` rather than guessing a default; BGP session state depends on `CalicoNodeStatus` objects being populated by `calico-node` (the CRD or objects may be absent), and diagnostics use the current pod/event snapshots rather than querying BIRD or component logs directly; a live `projectcalico.org/v3` write roundtrip could not be validated on the clusters available during development because they expose only `crd.projectcalico.org/v1` (`projectcalico.org/v3` returns 404), so v3 mutations are verified with mock-API protocol tests while the read-only Calico snapshot is validated live; Cilium support is at Phase 2 (read-only overview and policy explorer), and optional Cilium resources depend on the CRDs and feature flags enabled on the cluster (for example BGP, egress gateway or multi-pool IPAM CRDs can be absent). Secret values are not shown in the inventory but are visible in the manifest editor.

## License

MIT
