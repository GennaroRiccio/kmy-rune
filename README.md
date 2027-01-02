# kmy-rune

A native Kubernetes desktop client for Linux, macOS and Windows. Inspect workloads,
stream logs, open a shell in a container and review manifest changes from one window.
Built in Rust with [kube-rs](https://kube.rs/) and [Rune](https://github.com/anomalyco/rune).

[Quick start](#quick-start) · [User guide](docs/guide.md) · [RBAC permissions](docs/guide.md#required-cluster-permissions) · [Development](#development)

## Quick start

Install [stable Rust](https://rustup.rs/) with Cargo and a C compiler. You'll need
a kubeconfig for a reachable cluster. On Linux, use Wayland or X11 with
WGPU-compatible graphics drivers. On Ubuntu, install the build dependencies:

```sh
sudo apt install build-essential pkg-config libfontconfig1-dev libxkbcommon-dev libwayland-dev
```

Clone the repository and launch the app:

```sh
git clone https://github.com/GennaroRiccio/kmy-rune.git
cd kmy-rune
cargo run --locked --release
```

By default, kmy-rune reads `KUBECONFIG` or `~/.kube/config`. Use the context
picker in the toolbar to switch clusters without changing the current context
in `kubectl`. Press **Ctrl+K** (**⌘K** on macOS) to open the command palette.

> [!IMPORTANT]
> The app uses your Kubernetes credentials. Check the active cluster and namespace
> before applying changes. A read-only role is a good starting point for browsing.

## What you can do

| Area | Features |
| --- | --- |
| Cluster health | Check workload readiness, pod phases, warning events and node conditions. View CPU and memory history with [Metrics Server](https://github.com/kubernetes-sigs/metrics-server). |
| Workloads | Inspect Pods, Deployments, StatefulSets, DaemonSets, Jobs and CronJobs. Scale or restart a Deployment, cordon a node or manage namespaces. |
| Troubleshooting | Stream and search logs, inspect a previous container instance, [open a shell or forward a TCP port](docs/guide.md#pod-terminal-and-port-forwarding) to `127.0.0.1`. |
| Networking | Trace Ingress routes to Services and EndpointSlices. Inspect which pods a NetworkPolicy selects. Browse Gateways and HTTPRoutes when available. |
| Configuration and storage | Review ConfigMaps, Secrets, PersistentVolumes and PersistentVolumeClaims. [Edit supported manifests](docs/guide.md#creating-editing-and-deleting-resources) with server-side dry-run and a diff before confirmation. |
| Alerts | Review active alerts and configure Slack, webhook or desktop notifications. |

### Calico and Cilium

The networking sidebar shows integrations when their Kubernetes custom resource
definitions (CRDs) are detected. If access is partial, the app lists the resources
it couldn't read.

- **[Calico](docs/guide.md#calico-capability-and-security-matrix)** — Inspect policies, IP pools, IPAM utilization, BGP peers and operator health. Editing supported resources requires the `projectcalico.org/v3` API. Internal Calico resources remain read-only.
- **[Cilium](docs/guide.md#cilium-capability-matrix)** — Inspect nodes, endpoints, identities, IP pools, agent configuration, optional Hubble Relay/UI status and recent events. Diagnostics cover component pod health, endpoint state and identities, node IPAM status, configuration anomalies and policy guardrails. Search namespaced and clusterwide policies and review L3/L4/L7 rules, deny precedence and directional default-deny settings. Edit supported Cilium CRDs through the shared manifest editor with server-side dry-run, `resourceVersion` pinning, diff/risk review, pool-overlap and CIDR-reference guardrails, and delete dry-run previews; internal Cilium resources remain read-only.

**Cilium limits:** `v2alpha1` kinds are optional and may change between Cilium releases; `generic-veth` chaining limits some dataplane features; Hubble Relay/UI are optional Helm-gated components reported only when their pods are visible; diagnostics read watched Kubernetes resources and never execute inside agent pods (`pods/exec` is not required).

## Configuration

The app runs without a configuration file. To set defaults, create `kmy-rune.toml`
in the working directory:

```toml
[kubernetes]
default_namespace = "default"

[ui]
theme = "system"
refresh_interval_secs = 30
```

To select a different kubeconfig or settings file, pass arguments after `--`:

```sh
cargo run --locked --release -- --kubeconfig ./kubeconfig --config ./kmy-rune.toml
cargo run --locked --release -- --help
```

See the [configuration reference](docs/guide.md#configuration) for context selection,
metrics, alert rules and saved UI preferences.

## Before changing resources

- **Secrets:** the inventory hides values, but the manifest editor displays base64-encoded data. Treat drafts and screenshots as sensitive.
- **[Multi-document apply](docs/guide.md#applying-a-deployment):** choose a namespace first. **All** targets `default`. Documents are applied in order; a later failure leaves earlier changes in place.
- **[Live updates](docs/guide.md#live-updates):** the last snapshot stays visible while a failed watch reconnects. Use **Refresh** to request a fresh list.

## Development

Run the same local checks before opening a pull request:

```sh
cargo fmt --check
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
```

The default test suite uses mock Kubernetes responses and headless UI tests.
[CI](.github/workflows/rust.yml) builds and tests on Linux, Windows and macOS.

<details>
<summary>Optional tests against a live cluster</summary>

Set `KUBECONFIG` to a trusted test cluster and run the test for the installed CNI:

```sh
cargo test --locked live_calico_snapshot_reports_cluster_state -- --ignored --nocapture
cargo test --locked live_cilium_snapshot_reports_cluster_state -- --ignored --nocapture
cargo test --locked live_cilium_manifest_dry_run_roundtrip -- --ignored --nocapture
```

The snapshot tests are read-only. The Cilium roundtrip creates a uniquely named temporary namespace and `CiliumNetworkPolicy`, previews a create/edit/delete through server-side dry-run, applies them and deletes the namespace afterwards; it needs permission to create and delete namespaces and `ciliumnetworkpolicies`.

</details>

## License

MIT
