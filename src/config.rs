//! Configuration management for kmy-rune.

use std::path::{Path, PathBuf};

use figment::{
    Figment,
    providers::{Env, Format, Toml},
};
use serde::{Deserialize, Serialize};
use tracing::info;

use crate::error::Result as KmyResult;

/// Main application configuration.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AppConfig {
    /// Kubernetes configuration
    #[serde(default)]
    pub kubernetes: KubernetesConfig,

    /// UI configuration
    #[serde(default)]
    pub ui: UiConfig,

    /// Metrics configuration
    #[serde(default)]
    pub metrics: MetricsConfig,

    /// Alerting configuration
    #[serde(default)]
    pub alerting: AlertingConfig,

    /// Logging configuration
    #[serde(default)]
    pub logging: LoggingConfig,
}

/// Kubernetes connection configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KubernetesConfig {
    /// Path to kubeconfig file (optional, uses default locations if not set)
    pub kubeconfig_path: Option<PathBuf>,

    /// Context to use from kubeconfig
    pub context: Option<String>,

    /// Namespace to operate in (default: "default")
    pub default_namespace: String,

    /// Request timeout in seconds
    #[serde(default = "default_request_timeout")]
    pub request_timeout_secs: u64,

    /// Enable impersonation for RBAC testing
    pub impersonate_user: Option<String>,
}

/// UI configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiConfig {
    /// Window title
    #[serde(default = "default_window_title")]
    pub window_title: String,

    /// Initial window width
    #[serde(default = "default_window_width")]
    pub window_width: f32,

    /// Initial window height
    #[serde(default = "default_window_height")]
    pub window_height: f32,

    /// Theme mode
    #[serde(default)]
    pub theme: ThemeMode,

    /// Refresh interval for resource lists (seconds)
    #[serde(default = "default_refresh_interval")]
    pub refresh_interval_secs: u64,

    /// Enable animations
    #[serde(default = "default_true")]
    pub animations_enabled: bool,

    /// Show resource age
    #[serde(default = "default_true")]
    pub show_resource_age: bool,
}

/// Theme mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ThemeMode {
    #[default]
    System,
    Light,
    Dark,
}

/// Metrics configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MetricsConfig {
    /// Enable Prometheus metrics endpoint
    #[serde(default)]
    pub enabled: bool,

    /// Port for metrics endpoint
    #[serde(default = "default_metrics_port")]
    pub port: u16,

    /// Scrape interval in seconds
    #[serde(default = "default_scrape_interval")]
    pub scrape_interval_secs: u64,

    /// Retention period for in-memory metrics
    #[serde(default = "default_retention")]
    pub retention_secs: u64,
}

/// Alerting configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AlertingConfig {
    /// Enable alerting
    #[serde(default)]
    pub enabled: bool,

    /// Check interval in seconds
    #[serde(default = "default_alert_check_interval")]
    pub check_interval_secs: u64,

    /// Notification channels
    pub notifications: Vec<NotificationChannel>,

    /// Alert rules
    pub rules: Vec<AlertRule>,
}

/// Notification channel configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NotificationChannel {
    /// Channel name
    pub name: String,

    /// Channel type
    #[serde(rename = "type")]
    pub channel_type: NotificationType,

    /// Configuration specific to the channel type
    pub config: serde_json::Value,
}

/// Notification channel types.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum NotificationType {
    Desktop,
    Webhook,
    Email,
    Slack,
}

/// Alert rule configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AlertRule {
    /// Rule name
    pub name: String,

    /// Resource type to monitor
    pub resource_type: String,

    /// Namespace selector (empty = all)
    pub namespace: Option<String>,

    /// Label selector
    pub selector: Option<String>,

    /// Condition expression (e.g., "cpu > 80", "restarts > 5")
    pub condition: String,

    /// Severity level
    #[serde(default = "default_severity")]
    pub severity: AlertSeverity,

    /// Cooldown period in seconds
    #[serde(default = "default_cooldown")]
    pub cooldown_secs: u64,

    /// Notification channels to use
    pub channels: Vec<String>,
}

/// Alert severity levels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AlertSeverity {
    Info,
    Warning,
    Critical,
}

/// Logging configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LoggingConfig {
    /// Log level
    #[serde(default = "default_log_level")]
    pub level: String,

    /// Log format
    #[serde(default = "default_log_format")]
    pub format: LogFormat,

    /// Log file path (optional)
    pub file: Option<PathBuf>,

    /// Enable file rotation
    #[serde(default = "default_true")]
    pub rotation: bool,
}

/// Log format.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LogFormat {
    Text,
    Json,
}

fn default_request_timeout() -> u64 {
    30
}

/// Format a window/application title so it always includes the current package version.
pub fn format_title_with_version(title: &str) -> String {
    let trimmed = title.trim();
    if trimmed.is_empty() {
        return default_window_title();
    }
    let version = env!("CARGO_PKG_VERSION");
    if trimmed.contains(version) {
        trimmed.to_string()
    } else {
        format!("{trimmed} v{version}")
    }
}

/// Default application window title including the current package version.
pub fn default_window_title() -> String {
    format!("My Kubernetes Manager v{}", env!("CARGO_PKG_VERSION"))
}

fn default_window_width() -> f32 {
    1400.0
}

fn default_window_height() -> f32 {
    900.0
}

fn default_refresh_interval() -> u64 {
    30
}

fn default_true() -> bool {
    true
}

fn default_metrics_port() -> u16 {
    9090
}

fn default_scrape_interval() -> u64 {
    15
}

fn default_retention() -> u64 {
    3600
}

fn default_alert_check_interval() -> u64 {
    60
}

fn default_severity() -> AlertSeverity {
    AlertSeverity::Warning
}

fn default_cooldown() -> u64 {
    300
}

fn default_log_level() -> String {
    "info".to_string()
}

fn default_log_format() -> LogFormat {
    LogFormat::Text
}

impl AppConfig {
    /// Load configuration from file and environment.
    pub fn load(
        config_path: Option<PathBuf>,
        kubeconfig_override: Option<PathBuf>,
    ) -> KmyResult<Self> {
        let mut figment = Figment::new()
            .merge(Toml::file("kmy-rune.toml"))
            .merge(Env::prefixed("KMY_RUNE_").global());

        if let Some(path) = config_path {
            figment = figment.merge(Toml::file(path));
        }

        let mut config: AppConfig = figment.extract()?;

        // Apply kubeconfig override
        if let Some(path) = kubeconfig_override {
            config.kubernetes.kubeconfig_path = Some(path);
        }

        // Set defaults for optional fields
        if config.kubernetes.default_namespace.is_empty() {
            config.kubernetes.default_namespace = "default".to_string();
        }

        info!("Configuration loaded successfully");
        Ok(config)
    }

    /// Get the effective kubeconfig path.
    pub fn kubeconfig_path(&self) -> Option<&Path> {
        self.kubernetes.kubeconfig_path.as_deref()
    }
}

/// Path of the small UI state file that remembers runtime preferences.
///
/// Kept separate from `kmy-rune.toml` so the app never rewrites the user's
/// hand-written configuration.
pub fn ui_state_path() -> Option<PathBuf> {
    Some(config_dir()?.join("kmy-rune").join("ui-state.toml"))
}

/// Per-platform directory for user configuration.
#[cfg(target_os = "windows")]
fn config_dir() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(PathBuf::from)
}

#[cfg(target_os = "macos")]
fn config_dir() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(
        PathBuf::from(home)
            .join("Library")
            .join("Application Support"),
    )
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn config_dir() -> Option<PathBuf> {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
}

/// The persisted slice of UI state: only what is worth remembering.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct UiStateFile {
    theme: Option<ThemeMode>,
    /// Namespace filter chosen in the UI.
    namespace: Option<String>,
}

/// Read the theme chosen at runtime, if one was ever saved.
pub fn load_theme_preference() -> Option<ThemeMode> {
    ui_state_path().and_then(|path| load_theme_preference_from(&path))
}

/// Read a saved theme from an explicit path.
pub fn load_theme_preference_from(path: &Path) -> Option<ThemeMode> {
    if !path.is_file() {
        return None;
    }
    Figment::new()
        .merge(Toml::file(path))
        .extract::<UiStateFile>()
        .ok()?
        .theme
}

/// Save the theme chosen at runtime to the default UI state file.
/// Read the namespace filter chosen at runtime, if one was ever saved.
pub fn load_namespace_preference() -> Option<String> {
    let path = ui_state_path()?;
    load_namespace_preference_from(&path)
}

/// Read a saved namespace filter from an explicit path.
pub fn load_namespace_preference_from(path: &Path) -> Option<String> {
    if !path.is_file() {
        return None;
    }
    Figment::new()
        .merge(Toml::file(path))
        .extract::<UiStateFile>()
        .ok()?
        .namespace
}

/// Save the theme and the namespace filter together.
///
/// Both live in the same file, so every write carries the other value:
/// writing one alone would silently drop the other on the next launch.
pub fn save_ui_state_to(
    path: &Path,
    theme: ThemeMode,
    namespace: Option<&str>,
) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let value = match theme {
        ThemeMode::Light => "light",
        ThemeMode::Dark => "dark",
        ThemeMode::System => "system",
    };
    let mut text = format!("theme = \"{value}\"\n");
    if let Some(namespace) = namespace {
        // Namespace names are DNS labels, so they need no escaping.
        text.push_str(&format!("namespace = \"{namespace}\"\n"));
    }
    std::fs::write(path, text)
}

pub fn save_theme_preference(mode: ThemeMode) -> std::io::Result<()> {
    let path = ui_state_path().ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "no config directory available",
        )
    })?;
    save_theme_preference_to(&path, mode)
}

/// Save a theme choice to an explicit path, creating parent directories.
pub fn save_theme_preference_to(path: &Path, mode: ThemeMode) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    // Keep whatever namespace filter is already stored: the file holds both.
    let namespace = load_namespace_preference_from(path);
    save_ui_state_to(path, mode, namespace.as_deref())
}

impl Default for KubernetesConfig {
    fn default() -> Self {
        Self {
            kubeconfig_path: None,
            context: None,
            default_namespace: "default".to_string(),
            request_timeout_secs: default_request_timeout(),
            impersonate_user: None,
        }
    }
}

impl Default for UiConfig {
    fn default() -> Self {
        Self {
            window_title: default_window_title(),
            window_width: default_window_width(),
            window_height: default_window_height(),
            theme: ThemeMode::default(),
            refresh_interval_secs: default_refresh_interval(),
            animations_enabled: default_true(),
            show_resource_age: default_true(),
        }
    }
}

impl Default for MetricsConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            port: default_metrics_port(),
            scrape_interval_secs: default_scrape_interval(),
            retention_secs: default_retention(),
        }
    }
}

impl Default for AlertingConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            check_interval_secs: default_alert_check_interval(),
            notifications: Vec::new(),
            rules: Vec::new(),
        }
    }
}

impl Default for LoggingConfig {
    fn default() -> Self {
        Self {
            level: default_log_level(),
            format: default_log_format(),
            file: None,
            rotation: default_true(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tempfile::NamedTempFile;

    #[test]
    fn test_default_config() {
        let config = AppConfig::default();
        assert_eq!(config.kubernetes.default_namespace, "default");
        assert_eq!(config.ui.window_width, 1400.0);
    }

    #[test]
    fn ui_state_round_trips_theme_and_namespace() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ui-state.toml");

        save_ui_state_to(&path, ThemeMode::Dark, Some("staging")).unwrap();
        assert_eq!(load_theme_preference_from(&path), Some(ThemeMode::Dark));
        assert_eq!(
            load_namespace_preference_from(&path),
            Some("staging".to_string())
        );

        // Saving the theme alone must keep the stored namespace.
        save_theme_preference_to(&path, ThemeMode::Light).unwrap();
        assert_eq!(load_theme_preference_from(&path), Some(ThemeMode::Light));
        assert_eq!(
            load_namespace_preference_from(&path),
            Some("staging".to_string())
        );
    }

    #[test]
    fn theme_preference_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("kmy-rune").join("ui-state.toml");
        assert_eq!(load_theme_preference_from(&path), None);
        save_theme_preference_to(&path, ThemeMode::Light).unwrap();
        assert_eq!(load_theme_preference_from(&path), Some(ThemeMode::Light));
        save_theme_preference_to(&path, ThemeMode::Dark).unwrap();
        assert_eq!(load_theme_preference_from(&path), Some(ThemeMode::Dark));
    }

    #[test]
    fn test_config_from_file() {
        let toml = r#"
            [kubernetes]
            default_namespace = "production"
            request_timeout_secs = 60

            [ui]
            window_width = 1600
            theme = "dark"
        "#;

        let mut file = NamedTempFile::new().unwrap();
        file.write_all(toml.as_bytes()).unwrap();
        file.flush().unwrap();

        let config = AppConfig::load(Some(file.path().to_path_buf()), None).unwrap();
        assert_eq!(config.kubernetes.default_namespace, "production");
        assert_eq!(config.kubernetes.request_timeout_secs, 60);
        assert_eq!(config.ui.window_width, 1600.0);
        assert_eq!(config.ui.theme, ThemeMode::Dark);
    }

    #[test]
    fn test_window_title_includes_version() {
        let version = env!("CARGO_PKG_VERSION");
        assert_eq!(
            AppConfig::default().ui.window_title,
            format!("My Kubernetes Manager v{version}")
        );
        assert_eq!(
            format_title_with_version("kmy-rune"),
            format!("kmy-rune v{version}")
        );
        assert_eq!(
            format_title_with_version(&format!("kmy-rune v{version}")),
            format!("kmy-rune v{version}")
        );
        assert_eq!(
            format_title_with_version("   "),
            format!("My Kubernetes Manager v{version}")
        );
    }
}
