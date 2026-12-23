use std::error::Error;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use clap::{Parser, Subcommand};

use crate::collectors::agents::collect_agent_status_card;
use crate::collectors::formatters::RUNTIME_EXIT_CODE;
use crate::collectors::local::collect_local_card;
use crate::collectors::prometheus::collect_prometheus_card;
use crate::config::{AppConfig, CliOverrides, EnvOverrides, CONFIG_EXIT_CODE};
use crate::discovery::local::{discover_local, SysRoot};
use crate::discovery::prometheus::discover_prometheus;
use crate::discovery::report::{write_discovery_reports, DiscoverySnapshot};
use crate::manifest::planner::{build_plan, hydrate_plan, parse_current_dashboard_json};
use crate::manifest::schema::{CardDefinition, CardManifest, CardSource};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliError {
    exit_code: i32,
    message: String,
}

impl CliError {
    pub fn config(message: impl Into<String>) -> Self {
        Self::new(CONFIG_EXIT_CODE, message)
    }

    pub fn runtime(message: impl Into<String>) -> Self {
        Self::new(RUNTIME_EXIT_CODE, message)
    }

    fn new(exit_code: i32, message: impl Into<String>) -> Self {
        let single_line = message
            .into()
            .replace(['\r', '\n'], " ")
            .trim()
            .to_string();
        let message = if single_line.is_empty() {
            "command failed".to_string()
        } else {
            single_line
        };
        Self { exit_code, message }
    }

    pub fn exit_code(&self) -> i32 {
        self.exit_code
    }
}

impl fmt::Display for CliError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl Error for CliError {}

#[derive(Parser, Debug)]
#[command(
    name = "dashbot",
    about = "Portable monitoring kit for OpenBot's built-in Dashboard tab"
)]
pub struct Cli {
    /// Repository root directory containing config/, manifest/, and catalog/
    #[arg(long, global = true)]
    pub root: Option<PathBuf>,

    /// Path to runtime JSON configuration override file
    #[arg(long, global = true)]
    pub config: Option<PathBuf>,

    /// Local Docker-network Prometheus base URL (plain http://, no auth)
    #[arg(long = "prometheus-url", global = true)]
    pub prometheus_url: Option<String>,

    /// Path to the OpenBot Kanban CLI binary for agent_status collection
    #[arg(long = "kanban-cli", global = true)]
    pub kanban_cli: Option<PathBuf>,

    #[command(subcommand)]
    pub command: Commands,
}

#[derive(Subcommand, Debug)]
pub enum Commands {
    /// Discover local OS/workspace metrics and Prometheus targets/metrics
    Discover,

    /// Validate manifest/cards.json schema and OpenBot guardrails
    Validate {
        /// Execute every enabled card collector as a live probe
        #[arg(long)]
        probe: bool,
    },

    /// Collect live stdout payload for a single dashboard card
    Collect {
        /// Card ID from manifest/cards.json
        #[arg(long)]
        card: String,
    },

    /// Emit normalized openbot.dashboard apply/diff plan JSON
    Plan {
        /// Optional path to current dashboard list JSON for idempotent diffing
        #[arg(long)]
        current: Option<PathBuf>,

        /// Hydrate Add/Update actions with live collected chart/number/text payloads
        #[arg(long = "with-content")]
        with_content: bool,
    },
}

fn default_root() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn run(cli: Cli) -> Result<(), CliError> {
    let overrides = CliOverrides {
        prometheus_url: cli.prometheus_url,
        config_path: cli.config,
        root_dir: cli.root,
        kanban_cli_path: cli.kanban_cli,
    };
    let env_overrides = EnvOverrides::from_process_env();
    let cfg = AppConfig::load(&overrides, &env_overrides, &default_root())
        .map_err(|err| CliError::config(err.to_string()))?;

    match cli.command {
        Commands::Discover => run_discover(&cfg),
        Commands::Validate { probe } => run_validate(&cfg, probe),
        Commands::Collect { card } => run_collect(&cfg, &card),
        Commands::Plan {
            current,
            with_content,
        } => run_plan(&cfg, current.as_deref(), with_content),
    }
}

fn run_discover(cfg: &AppConfig) -> Result<(), CliError> {
    let local = discover_local(&SysRoot::system(), &cfg.root_dir);
    let prom = discover_prometheus(&cfg.prometheus_url, cfg.http_timeout_seconds)
        .map_err(|err| CliError::config(err.to_string()))?;
    let snapshot = DiscoverySnapshot::new(local, prom);
    let (json_path, md_path) = write_discovery_reports(&cfg.catalog_dir(), &snapshot)
        .map_err(|err| CliError::runtime(format!("failed to write discovery reports: {err}")))?;

    println!(
        "Wrote {} and {}",
        json_path.display(),
        md_path.display()
    );
    Ok(())
}

fn collect_card_output(cfg: &AppConfig, card: &CardDefinition) -> Result<String, CliError> {
    match &card.source {
        CardSource::Local { collector, .. } if collector == "agent_status" => {
            collect_agent_status_card(card, &cfg.kanban_cli_path, &cfg.agents_dir)
                .map_err(|err| CliError::runtime(err.to_string()))
        }
        CardSource::Local { .. } => collect_local_card(card, &SysRoot::system(), &cfg.root_dir)
            .map_err(|err| CliError::runtime(err.to_string())),
        CardSource::Prometheus { .. } => {
            collect_prometheus_card(card, &cfg.prometheus_url, cfg.http_timeout_seconds)
                .map_err(|err| CliError::runtime(err.to_string()))
        }
    }
}

fn run_validate(cfg: &AppConfig, probe: bool) -> Result<(), CliError> {
    let manifest_path = cfg.manifest_dir().join("cards.json");
    let manifest =
        CardManifest::load_file(&manifest_path).map_err(|err| CliError::config(err.to_string()))?;

    let enabled_count = manifest.cards.iter().filter(|c| c.enabled).count();
    if probe {
        for card in manifest.cards.iter().filter(|c| c.enabled) {
            collect_card_output(cfg, card)
                .map_err(|err| CliError::runtime(format!("probe `{}` failed: {err}", card.id)))?;
        }
        println!(
            "Manifest valid ({enabled_count} enabled cards probed ok): {}",
            manifest_path.display()
        );
    } else {
        println!(
            "Manifest valid ({enabled_count} enabled / {} total cards): {}",
            manifest.cards.len(),
            manifest_path.display()
        );
    }
    Ok(())
}

fn run_collect(cfg: &AppConfig, card_id: &str) -> Result<(), CliError> {
    let manifest_path = cfg.manifest_dir().join("cards.json");
    let manifest =
        CardManifest::load_file(&manifest_path).map_err(|err| CliError::config(err.to_string()))?;

    let card = manifest
        .cards
        .iter()
        .find(|c| c.id == card_id)
        .ok_or_else(|| CliError::runtime(format!("unknown card id `{card_id}`")))?;

    let output = collect_card_output(cfg, card)?;
    println!("{output}");
    Ok(())
}

fn run_plan(
    cfg: &AppConfig,
    current_path: Option<&Path>,
    with_content: bool,
) -> Result<(), CliError> {
    let manifest_path = cfg.manifest_dir().join("cards.json");
    let manifest =
        CardManifest::load_file(&manifest_path).map_err(|err| CliError::config(err.to_string()))?;

    let current_cards = if let Some(path) = current_path {
        let raw = fs::read_to_string(path).map_err(|err| {
            CliError::config(format!(
                "failed to read current dashboard file {}: {err}",
                path.display()
            ))
        })?;
        Some(parse_current_dashboard_json(&raw).map_err(CliError::config)?)
    } else {
        None
    };

    let binary_path = std::env::current_exe().unwrap_or_else(|_| cfg.root_dir.join("dashbot"));
    let plan = build_plan(
        &manifest,
        &cfg.root_dir,
        &binary_path,
        current_cards.as_deref(),
    );

    let json = if with_content {
        let hydrated = hydrate_plan(plan, |card_id| {
            let card = manifest
                .cards
                .iter()
                .find(|c| c.id == card_id)
                .ok_or_else(|| CliError::runtime(format!("unknown card id `{card_id}`")))?;
            collect_card_output(cfg, card)
        })?;
        serde_json::to_string_pretty(&hydrated)
            .map_err(|err| CliError::runtime(format!("failed to serialize plan JSON: {err}")))?
    } else {
        serde_json::to_string_pretty(&plan)
            .map_err(|err| CliError::runtime(format!("failed to serialize plan JSON: {err}")))?
    };

    println!("{json}");
    Ok(())
}
