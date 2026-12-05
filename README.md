# kmy-rune

A Kubernetes cluster management GUI built in Rust, with a native GPU-rendered UI via the [Rune](https://github.com/anomalyco/rune) framework. The interface follows the OpenCode design system (`rune-kit` + `rune-theme-opencode`).

## Features

- **Overview** — cluster counters and recent alerts
- **Nodes** — list, cordon, uncordon
- **Namespaces** — list, create, delete, browse the pods of a namespace
- **Pods** — list, delete, phase tracking (CrashLoopBackOff, ImagePullBackOff, Terminating, …), plus a detail panel with a describe view (node, IPs, QoS, conditions, containers, volumes, labels) and the live manifest as YAML
- **Deployments** — list, scale, restart, apply YAML via server-side apply
- **Services** — list with type, cluster IP and ports, plus the number of Ingresses routing to it and its endpoint health
- **Ingresses** — hosts, class, paths and backends, TLS, load-balancer address, with a rule-by-rule detail panel and dangling-backend detection
- **Endpoints** — ready / not-ready addresses per Service (via EndpointSlices), the fastest answer to "the Service exists but nothing answers"
- **Network Policies** — selectors, ingress/egress rules and ports in plain language, with the pods each policy actually covers
- **Gateways / HTTP Routes** — Gateway API resources, shown only when the CRDs are installed (v1 or v1beta1)
- **Volumes** — PersistentVolumes and PersistentVolumeClaims
- **Metrics** — node CPU/memory sparklines and the busiest pods, via metrics-server (optional)
- **Logs** — live tail with level colours, container picker (including init containers), previous-instance logs after a restart
- **Read a file inside a container** — through `pods/exec` (`cat`, capped at 256 KiB)
- **Events** — filter warnings only, inspect the full message
- **Alerts** — active alerts from the rule engine
- **App Logs** — the application's own `tracing` output, in a tab
- **Search and namespace filter** — the filter persists across launches, as does the theme

Virtualised pod and event tables stay responsive with thousands of rows.

## Requirements

- Rust (edition 2024)
- A reachable Kubernetes cluster, or `~/.kube/config` for local dev
- On Linux: Wayland or X11, with WGPU-compatible GPU drivers (for the Rune UI)
- metrics-server in the cluster is **optional** — only needed for CPU/memory data

### Required cluster permissions

| Verbs | Resources |
| --- | --- |
| `get`, `list` | `pods`, `nodes`, `namespaces`, `deployments`, `services`, `persistentvolumes`, `persistentvolumeclaims`, `events` |
| `get`, `list` | `ingresses`, `networkpolicies` (`networking.k8s.io`), `endpointslices` (`discovery.k8s.io`), `ingressclasses` (optional) |
| `get`, `list` | `gateways`, `httproutes` (`gateway.networking.k8s.io`, optional — the tabs stay hidden without them) |
| `create`, `delete` | pods (delete), namespaces (create/delete) |
| `patch`, `update` | `pods` (delete), `nodes` (cordon/uncordon), `deployments` (scale, restart, apply) |
| `get` | `pods/log` (Logs tab), `pods/exec` (read file — needs a shell in the image) |
| `get`, `list` | `metrics.k8s.io` nodes and pods (optional) |

A read-only role works for everything except actions: the UI shows the API error and keeps running.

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

The 46 unit tests cover CPU/memory parsing, the metrics ring buffer, filtering
and namespace selection, dialogs, toasts, theme/namespace persistence, and the
app log buffer — none of them need a cluster. Integration checks (list, scale,
logs, exec) require `KUBECONFIG` pointing to a live cluster.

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

Known gaps: no watch/informer (the worker refreshes on an interval), metrics are
sampled so graphs are sparklines rather than zoomable charts, and the email
notification channel is not implemented (Slack, webhook and desktop are).

## License

MIT
