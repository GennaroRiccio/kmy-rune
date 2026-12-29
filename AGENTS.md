# kmy-rune — Agent Instructions

## Keep the Why

This project records the reasoning behind its code with the Keep the Why
skill (https://keepthewhy.com) — the `.keep-the-why` file at the project
root is its config. Before doing anything else in a session, whatever the
first request is about, load the skill: in OpenCode, invoke the
`keep-the-why` skill (Skill tool); in any other agent, read
`.agents/skills/keep-the-why/SKILL.md` and follow it, including the
`references/*.md` files it points to for the situation at hand.

## Project Overview
Kubernetes cluster management GUI: Rust backend (`kube-rs`) + Rune native UI framework.
Single binary+lib crate, Rust **edition 2024**. Entry: `src/main.rs` → `kmy_rune::run(AppConfig)`.

## Versioning
- New features: minor bump (for example, `1.0.0 → 1.1.0`).
- Bug fixes only: patch bump (`1.1.0 → 1.1.1`).
- Incompatible changes: major bump (`2.0.0`).

## Commands
| Task | Command |
|------|---------|
| Check (typecheck) | `cargo check` |
| Build | `cargo build` |
| Run | `cargo run -- --help` |
| Test | `cargo test` |
| Format | `cargo fmt` |
| Lint | `cargo clippy` |
| Release build | `cargo build --release` |

## Module Structure
```
src/
├── main.rs              # CLI parsing (clap), tracing init, loads AppConfig, calls run()
├── lib.rs               # pub mod declarations, async run() entry
├── config.rs            # AppConfig, KubernetesConfig, UiConfig, AlertingConfig, etc.
├── error.rs             # Error enum (thiserror), Result alias, UserFacingError trait
├── metrics.rs           # MetricsCollector: polls metrics-server, ring-buffer history
├── alerting.rs          # AlertManager: rule evaluation, cooldowns, Slack/webhook dispatch
├── logging/             # Logging setup module (separate dir)
├── kube_client/
│   ├── mod.rs           # KubeClient wrapper around kube::Client
│   ├── nodes.rs         # list_nodes, cordon/uncordon → NodeSummary
│   ├── pods.rs          # list_pods, delete_pod, get_pod → PodSummary
│   ├── deployments.rs   # list/scale/restart/apply_deployment → DeploymentSummary
│   ├── services.rs      # list_services → ServiceSummary
│   ├── namespaces.rs    # list_namespaces
│   ├── volumes.rs       # list_persistent_volumes, list_pvcs → PvSummary / PvcSummary
│   └── logs.rs          # get_pod_logs (tail), stream_pod_logs (mpsc channel)
└── ui/
    ├── mod.rs           # App struct, run() — Rune wiring entry point (not yet wired)
    ├── state.rs         # AppState, NavTab, UiEvent, dialog states
    ├── theme/           # Rune token wrappers
    ├── components/      # Reusable Rune El builders
    └── views/           # One module per screen (overview, nodes, pods, …)
```

Note: some modules have both a `.rs` file and a same-named directory (e.g. `alerting.rs` and `alerting/`). Check both when navigating.

## Key Architecture Notes

- **Rune UI not yet wired**: the dep is **commented out** in `Cargo.toml`. Before enabling:
  1. Get the current `dev` rev from https://github.com/anomalyco/rune
  2. Add both the `rune` dep and all required `[patch.crates-io]` entries at the **same rev** in root `Cargo.toml`
  3. Run `rune check` or `scripts/check_rune_pins.py` to verify pin consistency
  4. See `crates/rune/README.md#depending-on-rune` in the rune repo for the full patch list
- **Config**: loaded via `figment` from `kmy-rune.toml` + `KMY_RUNE_` env prefix. `--kubeconfig` flag or `KUBECONFIG` env overrides in-file path. `KubeClient::new` receives `config.kubernetes.kubeconfig_path`. All top-level sections (`[kubernetes]`, `[ui]`, etc.) are optional — `#[serde(default)]` on each field means the app starts without any config file.
- **Metrics-server**: `MetricsCollector` falls back gracefully if `metrics.k8s.io/v1beta1` is unavailable — warns, never panics.
- **Alerting cooldowns**: in-memory only (lost on restart).
- **Log streaming**: `KubeClient::stream_pod_logs` returns `mpsc::Receiver<LogLine>`. Drop the receiver to stop the stream. `api.log_stream()` returns `impl AsyncBufRead` (not a `Stream<Item=Bytes>`); iterate with `AsyncBufReadExt::lines()` + `StreamExt::next()` from `futures`.
- **UiEvent enum** (`state.rs`): background tasks dispatch these; the Rune event loop will process them between frames.

## Setup / Prerequisites
- Reachable Kubernetes cluster or `~/.kube/config` for local dev.
- `metrics.k8s.io` API (metrics-server) is optional — CPU/memory graphs only.
- Rune requires Wayland/X11 + WGPU system libs on Linux. Run `rune doctor` once CLI is installed.

## Testing Quirks
- Pure unit tests (always run): `parse_cpu`, `parse_memory`, `MetricsHistory` capacity in `metrics.rs`.
- Integration tests (actual cluster calls) only make sense when `KUBECONFIG` is set and a cluster is reachable.
- Config tests use `tempfile` for TOML fixture files.
- UI testing: use Rune headless mode (`--snap` flag + element tree dump) once views are implemented.

## Config File Example (`kmy-rune.toml`)
```toml
[kubernetes]
default_namespace = "production"
context = "my-context"
request_timeout_secs = 30

[ui]
window_width = 1400
window_height = 900
theme = "dark"
refresh_interval_secs = 30

[alerting]
enabled = true
check_interval_secs = 60

[[alerting.notifications]]
name = "slack-ops"
type = "slack"
config = { webhook_url = "https://hooks.slack.com/..." }

[[alerting.rules]]
name = "pod-crashloop"
resource_type = "Pod"
condition = "CrashLoopBackOff"
severity = "critical"
channels = ["slack-ops"]
```
