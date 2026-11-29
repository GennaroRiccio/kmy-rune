# kmy-rune

[![Keep the Why](https://keepthewhy.com/assets/badge.svg)](https://keepthewhy.com)

A Kubernetes cluster management GUI built in Rust, with a native GPU-rendered UI via the [Rune](https://github.com/anomalyco/rune) framework.

## Features

- **Nodes** — list, cordon, uncordon
- **Pods** — list, delete, phase tracking (CrashLoopBackOff, ImagePullBackOff, Terminating, …)
- **Deployments** — list, scale, restart, apply YAML via server-side apply
- **Services & Namespaces** — list with port and selector info
- **Volumes** — PersistentVolumes and PersistentVolumeClaims
- **Logs** — tail or stream container logs with heuristic level detection
- **Metrics** — CPU/memory history via metrics-server (optional)
- **Alerting** — rule-based alerts with Slack, webhook, desktop, and email notifications

## Requirements

- Rust (edition 2024)
- A reachable Kubernetes cluster, or `~/.kube/config` for local dev
- On Linux: Wayland or X11, with WGPU-compatible GPU drivers (for the Rune UI)
- metrics-server in the cluster is **optional** — only needed for CPU/memory graphs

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

## Configuration

Create a `kmy-rune.toml` in the working directory, or pass `--config <path>`.  
All keys can be overridden with `KMY_RUNE_` environment variables.

```toml
[kubernetes]
default_namespace = "production"
context = "my-context"
request_timeout_secs = 30

[ui]
window_width = 1400
window_height = 900
theme = "dark"            # "dark" | "light"
refresh_interval_secs = 30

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

## Development

```sh
cargo check       # fast typecheck
cargo test        # unit tests (no cluster needed)
cargo clippy      # lint
cargo fmt         # format
```

Unit tests in `metrics.rs` (`parse_cpu`, `parse_memory`, ring-buffer capacity) always run without a cluster.  
Integration tests require `KUBECONFIG` pointing to a live cluster.

## Status

The Kubernetes backend is implemented and compiles clean. The Rune UI layer is scaffolded but not yet wired — views in `src/ui/views/` are stubs pending Rune dependency activation.

## License

MIT
