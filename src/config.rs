use std::env;
use std::error::Error;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use url::Url;

pub const CONFIG_EXIT_CODE: i32 = 2;
pub const DEFAULT_PROMETHEUS_URL: &str = "http://prometheus:9090";
pub const DEFAULT_REFRESH_SECONDS: u32 = 60;
pub const DEFAULT_HTTP_TIMEOUT_SECONDS: u64 = 5;
pub const DEFAULT_MAX_CHART_ROWS: usize = 15;
pub const DEFAULT_KANBAN_CLI_PATH: &str = "/data/OpenBot/Shared/tools/kanban/kanban";
pub const DEFAULT_AGENTS_DIR: &str = "/data/OpenBot/Agents";

pub const MIN_REFRESH_SECONDS: u32 = 10;
pub const MAX_REFRESH_SECONDS: u32 = 86_400;
pub const MIN_MAX_CHART_ROWS: usize = 1;
pub const MAX_MAX_CHART_ROWS: usize = 20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigError {
    message: String,
}

impl ConfigError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }

    pub fn exit_code(&self) -> i32 {
        CONFIG_EXIT_CODE
    }
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl Error for ConfigError {}

#[derive(Debug, Clone, Default)]
pub struct CliOverrides {
    pub prometheus_url: Option<String>,
    pub config_path: Option<PathBuf>,
    pub root_dir: Option<PathBuf>,
    pub kanban_cli_path: Option<PathBuf>,
}

#[derive(Debug, Clone, Default)]
pub struct EnvOverrides {
    pub prometheus_url: Option<String>,
    pub config_path: Option<PathBuf>,
    pub root_dir: Option<PathBuf>,
    pub kanban_cli_path: Option<PathBuf>,
    pub agents_dir: Option<PathBuf>,
}

impl EnvOverrides {
    pub fn from_process_env() -> Self {
        Self {
            prometheus_url: non_empty_env("PROMETHEUS_URL"),
            config_path: non_empty_env("DASHBOT_CONFIG").map(PathBuf::from),
            root_dir: non_empty_env("DASHBOT_ROOT").map(PathBuf::from),
            kanban_cli_path: non_empty_env("DASHBOT_KANBAN_CLI").map(PathBuf::from),
            agents_dir: non_empty_env("DASHBOT_AGENTS_DIR").map(PathBuf::from),
        }
    }
}

fn non_empty_env(key: &str) -> Option<String> {
    env::var(key).ok().filter(|val| !val.trim().is_empty())
}

#[derive(Debug, Clone, Default, Deserialize)]
struct FileConfig {
    prometheus_url: Option<String>,
    default_refresh_seconds: Option<u32>,
    http_timeout_seconds: Option<u64>,
    max_chart_rows: Option<usize>,
    kanban_cli_path: Option<PathBuf>,
    agents_dir: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppConfig {
    pub root_dir: PathBuf,
    pub prometheus_url: String,
    pub default_refresh_seconds: u32,
    pub http_timeout_seconds: u64,
    pub max_chart_rows: usize,
    pub kanban_cli_path: PathBuf,
    pub agents_dir: PathBuf,
}

impl AppConfig {
    pub fn load(
        cli: &CliOverrides,
        env: &EnvOverrides,
        fallback_root: &Path,
    ) -> Result<Self, ConfigError> {
        let root_dir = cli
            .root_dir
            .clone()
            .or_else(|| env.root_dir.clone())
            .unwrap_or_else(|| fallback_root.to_path_buf());

        let (config_path, explicit) = if let Some(path) = &cli.config_path {
            (path.clone(), true)
        } else if let Some(path) = &env.config_path {
            (path.clone(), true)
        } else {
            (root_dir.join("config").join("dashbot.json"), false)
        };

        let file_cfg = load_file_config(&config_path, explicit)?;

        let prometheus_url = cli
            .prometheus_url
            .clone()
            .or_else(|| env.prometheus_url.clone())
            .or(file_cfg.prometheus_url)
            .unwrap_or_else(|| DEFAULT_PROMETHEUS_URL.to_string());

        validate_prometheus_url(&prometheus_url)?;

        let default_refresh_seconds = file_cfg
            .default_refresh_seconds
            .unwrap_or(DEFAULT_REFRESH_SECONDS);
        if !(MIN_REFRESH_SECONDS..=MAX_REFRESH_SECONDS).contains(&default_refresh_seconds) {
            return Err(ConfigError::new(format!(
                "default_refresh_seconds must be between {MIN_REFRESH_SECONDS} and {MAX_REFRESH_SECONDS}, got {default_refresh_seconds}"
            )));
        }

        let http_timeout_seconds = file_cfg
            .http_timeout_seconds
            .unwrap_or(DEFAULT_HTTP_TIMEOUT_SECONDS);
        if http_timeout_seconds == 0 {
            return Err(ConfigError::new(
                "http_timeout_seconds must be greater than 0",
            ));
        }

        let max_chart_rows = file_cfg.max_chart_rows.unwrap_or(DEFAULT_MAX_CHART_ROWS);
        if !(MIN_MAX_CHART_ROWS..=MAX_MAX_CHART_ROWS).contains(&max_chart_rows) {
            return Err(ConfigError::new(format!(
                "max_chart_rows must be between {MIN_MAX_CHART_ROWS} and {MAX_MAX_CHART_ROWS}, got {max_chart_rows}"
            )));
        }

        let kanban_cli_path = cli
            .kanban_cli_path
            .clone()
            .or_else(|| env.kanban_cli_path.clone())
            .or(file_cfg.kanban_cli_path)
            .unwrap_or_else(|| PathBuf::from(DEFAULT_KANBAN_CLI_PATH));
        if kanban_cli_path.to_string_lossy().trim().is_empty() {
            return Err(ConfigError::new("kanban_cli_path must not be empty"));
        }

        let agents_dir = env
            .agents_dir
            .clone()
            .or(file_cfg.agents_dir)
            .unwrap_or_else(|| PathBuf::from(DEFAULT_AGENTS_DIR));
        if agents_dir.to_string_lossy().trim().is_empty() {
            return Err(ConfigError::new("agents_dir must not be empty"));
        }

        Ok(Self {
            root_dir,
            prometheus_url,
            default_refresh_seconds,
            http_timeout_seconds,
            max_chart_rows,
            kanban_cli_path,
            agents_dir,
        })
    }

    pub fn config_dir(&self) -> PathBuf {
        self.root_dir.join("config")
    }

    pub fn manifest_dir(&self) -> PathBuf {
        self.root_dir.join("manifest")
    }

    pub fn catalog_dir(&self) -> PathBuf {
        self.root_dir.join("catalog")
    }
}

fn load_file_config(path: &Path, explicit: bool) -> Result<FileConfig, ConfigError> {
    if !path.exists() {
        if explicit {
            return Err(ConfigError::new(format!(
                "config file not found: {}",
                path.display()
            )));
        }
        return Ok(FileConfig::default());
    }

    let raw = fs::read_to_string(path).map_err(|err| {
        ConfigError::new(format!("failed to read config file {}: {err}", path.display()))
    })?;

    serde_json::from_str::<FileConfig>(&raw).map_err(|err| {
        ConfigError::new(format!("failed to parse config file {}: {err}", path.display()))
    })
}

pub fn validate_prometheus_url(raw: &str) -> Result<Url, ConfigError> {
    if raw.trim().is_empty() {
        return Err(ConfigError::new("prometheus_url must not be empty"));
    }

    let parsed = Url::parse(raw)
        .map_err(|err| ConfigError::new(format!("invalid prometheus_url `{raw}`: {err}")))?;

    if parsed.scheme() != "http" {
        return Err(ConfigError::new(format!(
            "prometheus_url must use plain http:// scheme only (got `{}`)",
            parsed.scheme()
        )));
    }

    if parsed.host_str().is_none_or(|h| h.is_empty()) {
        return Err(ConfigError::new(format!(
            "prometheus_url must include a host: `{raw}`"
        )));
    }

    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(ConfigError::new(
            "prometheus_url must not include embedded credentials (no-auth v1 constraint)",
        ));
    }

    Ok(parsed)
}
