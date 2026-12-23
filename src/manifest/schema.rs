use std::collections::HashSet;
use std::error::Error;
use std::fmt;
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::config::{CONFIG_EXIT_CODE, DEFAULT_MAX_CHART_ROWS, DEFAULT_REFRESH_SECONDS};

pub const SUPPORTED_SCHEMA_VERSION: u32 = 1;
pub const MAX_ENABLED_CARDS: usize = 60;
pub const MIN_REFRESH_SECONDS: u32 = 10;
pub const MAX_REFRESH_SECONDS: u32 = 86_400;
pub const MIN_CHART_ROWS: usize = 1;
pub const MAX_CHART_ROWS: usize = 20;
pub const MIN_CHART_SERIES: usize = 1;
pub const MAX_CHART_SERIES: usize = 8;
pub const MAX_DECIMALS: u8 = 4;
pub const MIN_TEXT_LINES: usize = 1;
pub const MAX_TEXT_LINES: usize = 20;
pub const MIN_WINDOW_SECONDS: u64 = 60;
pub const MAX_WINDOW_SECONDS: u64 = 86_400;
pub const MIN_RANGE_POINTS: usize = 2;
pub const MIN_TOP_K: usize = 1;
pub const MAX_TOP_K: usize = 20;
pub const MAX_TITLE_LEN: usize = 80;
pub const MAX_REQUEST_LEN: usize = 200;

pub const REGISTERED_LOCAL_COLLECTORS: &[&str] = &[
    "cpu_usage",
    "load_average",
    "memory_usage",
    "disk_usage",
    "uptime",
    "network_io",
    "socket_states",
    "top_processes",
    "system_summary",
    "agent_status",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidationError {
    messages: Vec<String>,
}

impl ValidationError {
    pub fn single(message: impl Into<String>) -> Self {
        Self {
            messages: vec![message.into()],
        }
    }

    pub fn from_messages(messages: Vec<String>) -> Self {
        Self { messages }
    }

    pub fn exit_code(&self) -> i32 {
        CONFIG_EXIT_CODE
    }

    pub fn messages(&self) -> &[String] {
        &self.messages
    }
}

impl fmt::Display for ValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.messages.join("; "))
    }
}

impl Error for ValidationError {}

fn default_refresh_seconds() -> u32 {
    DEFAULT_REFRESH_SECONDS
}

fn default_max_chart_rows() -> usize {
    DEFAULT_MAX_CHART_ROWS
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManifestDefaults {
    #[serde(default = "default_refresh_seconds")]
    pub refresh_seconds: u32,
    #[serde(default = "default_max_chart_rows")]
    pub max_chart_rows: usize,
}

impl Default for ManifestDefaults {
    fn default() -> Self {
        Self {
            refresh_seconds: DEFAULT_REFRESH_SECONDS,
            max_chart_rows: DEFAULT_MAX_CHART_ROWS,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CardType {
    Chart,
    Number,
    Text,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CardLayout {
    pub cols: u8,
    pub rows: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CardRefresh {
    #[serde(default = "default_true")]
    pub enabled: bool,
    pub every_seconds: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PrometheusMode {
    Instant,
    Range,
    Targets,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum CardSource {
    Local {
        collector: String,
        #[serde(default)]
        params: Option<Map<String, Value>>,
    },
    Prometheus {
        mode: PrometheusMode,
        #[serde(default)]
        query: Option<String>,
        #[serde(default)]
        window_seconds: Option<u64>,
        #[serde(default)]
        points: Option<usize>,
        #[serde(default)]
        label_key: Option<String>,
        #[serde(default)]
        top_k: Option<usize>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ChartType {
    Line,
    Area,
    Bar,
    Pie,
    Radar,
    Funnel,
    Scatter,
    Heatmap,
    Sankey,
    Gauge,
    Candlestick,
    Gantt,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CardFormat {
    #[serde(default)]
    pub chart_type: Option<ChartType>,
    #[serde(default)]
    pub unit: Option<String>,
    #[serde(default)]
    pub stacked: Option<bool>,
    #[serde(default)]
    pub horizontal: Option<bool>,
    #[serde(default)]
    pub max_rows: Option<usize>,
    #[serde(default)]
    pub max_series: Option<usize>,
    #[serde(default)]
    pub decimals: Option<u8>,
    #[serde(default)]
    pub gauge_max: Option<f64>,
    #[serde(default)]
    pub caption: Option<String>,
    #[serde(default)]
    pub max_lines: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CardDefinition {
    pub id: String,
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    pub title: String,
    pub request: String,
    #[serde(rename = "type")]
    pub card_type: CardType,
    pub layout: CardLayout,
    #[serde(default)]
    pub refresh: Option<CardRefresh>,
    pub source: CardSource,
    #[serde(default)]
    pub format: Option<CardFormat>,
}

impl CardDefinition {
    pub fn effective_refresh_seconds(&self, defaults: &ManifestDefaults) -> u32 {
        self.refresh
            .as_ref()
            .and_then(|r| r.every_seconds)
            .unwrap_or(defaults.refresh_seconds)
    }

    pub fn is_refresh_enabled(&self) -> bool {
        self.refresh.as_ref().map(|r| r.enabled).unwrap_or(true)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CardManifest {
    pub schema_version: u32,
    #[serde(default)]
    pub defaults: ManifestDefaults,
    pub cards: Vec<CardDefinition>,
}

impl CardManifest {
    pub fn parse_str(raw: &str) -> Result<Self, ValidationError> {
        serde_json::from_str::<Self>(raw)
            .map_err(|err| ValidationError::single(format!("failed to parse manifest JSON: {err}")))
    }

    pub fn load_file(path: &Path) -> Result<Self, ValidationError> {
        let raw = fs::read_to_string(path).map_err(|err| {
            ValidationError::single(format!("failed to read manifest {}: {err}", path.display()))
        })?;
        let manifest = Self::parse_str(&raw)?;
        manifest.validate()?;
        Ok(manifest)
    }

    pub fn validate(&self) -> Result<(), ValidationError> {
        let mut errors = Vec::new();

        if self.schema_version != SUPPORTED_SCHEMA_VERSION {
            errors.push(format!(
                "unsupported schema_version {} (expected {})",
                self.schema_version, SUPPORTED_SCHEMA_VERSION
            ));
        }

        if !(MIN_REFRESH_SECONDS..=MAX_REFRESH_SECONDS).contains(&self.defaults.refresh_seconds) {
            errors.push(format!(
                "defaults.refresh_seconds must be between {MIN_REFRESH_SECONDS} and {MAX_REFRESH_SECONDS}, got {}",
                self.defaults.refresh_seconds
            ));
        }

        if !(MIN_CHART_ROWS..=MAX_CHART_ROWS).contains(&self.defaults.max_chart_rows) {
            errors.push(format!(
                "defaults.max_chart_rows must be between {MIN_CHART_ROWS} and {MAX_CHART_ROWS}, got {}",
                self.defaults.max_chart_rows
            ));
        }

        let enabled_count = self.cards.iter().filter(|c| c.enabled).count();
        if enabled_count > MAX_ENABLED_CARDS {
            errors.push(format!(
                "too many enabled cards: {enabled_count} (OpenBot limit is {MAX_ENABLED_CARDS})"
            ));
        }

        let mut seen_ids = HashSet::new();
        for card in &self.cards {
            let prefix = format!("card `{}`", card.id);

            if !is_valid_card_id(&card.id) {
                errors.push(format!(
                    "{prefix}: id must match ^[a-z0-9][a-z0-9_-]{{1,63}}$"
                ));
            }
            if !seen_ids.insert(card.id.as_str()) {
                errors.push(format!("{prefix}: duplicate card id"));
            }

            if let Some(cat) = &card.category {
                if !is_valid_category(cat) {
                    errors.push(format!(
                        "{prefix}: category must match ^[a-z0-9][a-z0-9_-]{{0,31}}$ (got `{cat}`)"
                    ));
                }
            }

            let title_trimmed = card.title.trim();
            if title_trimmed.is_empty() || card.title.chars().count() > MAX_TITLE_LEN {
                errors.push(format!(
                    "{prefix}: title must be non-empty and at most {MAX_TITLE_LEN} characters"
                ));
            }

            let request_trimmed = card.request.trim();
            if request_trimmed.is_empty() || card.request.chars().count() > MAX_REQUEST_LEN {
                errors.push(format!(
                    "{prefix}: request must be non-empty and at most {MAX_REQUEST_LEN} characters"
                ));
            }

            if !(1..=4).contains(&card.layout.cols) || !(1..=4).contains(&card.layout.rows) {
                errors.push(format!(
                    "{prefix}: layout cols/rows must be within 1..=4 (got {}x{})",
                    card.layout.cols, card.layout.rows
                ));
            }

            if let Some(refresh) = &card.refresh {
                if let Some(secs) = refresh.every_seconds {
                    if !(MIN_REFRESH_SECONDS..=MAX_REFRESH_SECONDS).contains(&secs) {
                        errors.push(format!(
                            "{prefix}: refresh.every_seconds must be between {MIN_REFRESH_SECONDS} and {MAX_REFRESH_SECONDS}, got {secs}"
                        ));
                    }
                }
            }

            validate_source(&prefix, &card.source, &self.defaults, &mut errors);
            validate_format(&prefix, card.card_type, card.format.as_ref(), &mut errors);
        }

        if errors.is_empty() {
            Ok(())
        } else {
            Err(ValidationError::from_messages(errors))
        }
    }
}

fn is_valid_card_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    if !(2..=64).contains(&bytes.len()) {
        return false;
    }
    let first = bytes[0];
    if !(first.is_ascii_lowercase() || first.is_ascii_digit()) {
        return false;
    }
    bytes[1..]
        .iter()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'_' || *b == b'-')
}

fn validate_source(
    prefix: &str,
    source: &CardSource,
    defaults: &ManifestDefaults,
    errors: &mut Vec<String>,
) {
    match source {
        CardSource::Local { collector, .. } => {
            if !REGISTERED_LOCAL_COLLECTORS.contains(&collector.as_str()) {
                errors.push(format!(
                    "{prefix}: unknown local collector `{collector}`"
                ));
            }
        }
        CardSource::Prometheus {
            mode,
            query,
            window_seconds,
            points,
            top_k,
            ..
        } => {
            match mode {
                PrometheusMode::Targets => {}
                PrometheusMode::Instant => {
                    if query.as_deref().is_none_or(|q| q.trim().is_empty()) {
                        errors.push(format!(
                            "{prefix}: prometheus instant source requires non-empty query"
                        ));
                    }
                }
                PrometheusMode::Range => {
                    if query.as_deref().is_none_or(|q| q.trim().is_empty()) {
                        errors.push(format!(
                            "{prefix}: prometheus range source requires non-empty query"
                        ));
                    }
                    match window_seconds {
                        Some(w) if (MIN_WINDOW_SECONDS..=MAX_WINDOW_SECONDS).contains(w) => {}
                        Some(w) => errors.push(format!(
                            "{prefix}: prometheus range window_seconds must be between {MIN_WINDOW_SECONDS} and {MAX_WINDOW_SECONDS}, got {w}"
                        )),
                        None => errors.push(format!(
                            "{prefix}: prometheus range source requires window_seconds"
                        )),
                    }
                    if let Some(p) = points {
                        if *p < MIN_RANGE_POINTS || *p > defaults.max_chart_rows {
                            errors.push(format!(
                                "{prefix}: prometheus range points must be between {MIN_RANGE_POINTS} and {}, got {p}",
                                defaults.max_chart_rows
                            ));
                        }
                    }
                }
            }

            if let Some(k) = top_k {
                if !(MIN_TOP_K..=MAX_TOP_K).contains(k) {
                    errors.push(format!(
                        "{prefix}: prometheus top_k must be between {MIN_TOP_K} and {MAX_TOP_K}, got {k}"
                    ));
                }
            }
        }
    }
}

fn validate_format(
    prefix: &str,
    card_type: CardType,
    format: Option<&CardFormat>,
    errors: &mut Vec<String>,
) {
    match card_type {
        CardType::Chart => {
            let Some(fmt) = format else {
                errors.push(format!("{prefix}: chart card requires format.chart_type"));
                return;
            };
            if fmt.chart_type.is_none() {
                errors.push(format!("{prefix}: chart card requires format.chart_type"));
            }
            if let Some(rows) = fmt.max_rows {
                if !(MIN_CHART_ROWS..=MAX_CHART_ROWS).contains(&rows) {
                    errors.push(format!(
                        "{prefix}: format.max_rows must be between {MIN_CHART_ROWS} and {MAX_CHART_ROWS}, got {rows}"
                    ));
                }
            }
            if let Some(series) = fmt.max_series {
                if !(MIN_CHART_SERIES..=MAX_CHART_SERIES).contains(&series) {
                    errors.push(format!(
                        "{prefix}: format.max_series must be between {MIN_CHART_SERIES} and {MAX_CHART_SERIES}, got {series}"
                    ));
                }
            }
            if let Some(decimals) = fmt.decimals {
                if decimals > MAX_DECIMALS {
                    errors.push(format!(
                        "{prefix}: format.decimals must be between 0 and {MAX_DECIMALS}, got {decimals}"
                    ));
                }
            }
        }
        CardType::Number => {
            if let Some(decimals) = format.and_then(|f| f.decimals) {
                if decimals > MAX_DECIMALS {
                    errors.push(format!(
                        "{prefix}: format.decimals must be between 0 and {MAX_DECIMALS}, got {decimals}"
                    ));
                }
            }
        }
        CardType::Text => {
            if let Some(lines) = format.and_then(|f| f.max_lines) {
                if !(MIN_TEXT_LINES..=MAX_TEXT_LINES).contains(&lines) {
                    errors.push(format!(
                        "{prefix}: format.max_lines must be between {MIN_TEXT_LINES} and {MAX_TEXT_LINES}, got {lines}"
                    ));
                }
            }
        }
    }
}

fn is_valid_category(cat: &str) -> bool {
    let bytes = cat.as_bytes();
    if bytes.is_empty() || bytes.len() > 32 {
        return false;
    }
    let first = bytes[0];
    if !(first.is_ascii_lowercase() || first.is_ascii_digit()) {
        return false;
    }
    bytes[1..]
        .iter()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'_' || *b == b'-')
}
