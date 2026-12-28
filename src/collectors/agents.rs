use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::process::Command;

use chrono::{DateTime, Duration, Utc};
use serde::Deserialize;

use crate::collectors::formatters::{
    format_chart, format_number_text, format_text, ChartOptions, ChartRow, FormatError,
    HARD_MAX_CHART_ROWS, HARD_MAX_CHART_SERIES,
};
use crate::manifest::schema::{CardDefinition, CardFormat, CardSource, CardType, ChartType};

const PIPELINE_STATES: &[&str] = &[
    "QA_RED",
    "DEV_IMPL",
    "QA_GREEN",
    "INTEGRATION_CHECK",
    "BLOCKED",
    "ESCALATED",
];

#[derive(Debug, Deserialize)]
struct BoardSnapshot {
    #[serde(default)]
    capacity: Vec<AgentCapacity>,
    #[serde(default)]
    tasks: Vec<BoardTask>,
}

#[derive(Debug, Deserialize)]
struct AgentCapacity {
    agent_name: String,
    role: String,
    is_enabled: bool,
    active_tasks: usize,
    max_concurrent: usize,
}

#[derive(Debug, Deserialize)]
struct BoardTask {
    id: String,
    state: String,
    #[serde(default)]
    claimed_by_name: Option<String>,
    #[serde(default)]
    completed_at: Option<String>,
    #[serde(default)]
    updated_at: Option<String>,
}

fn ensure_agent_status_params(
    card: &CardDefinition,
) -> Result<Option<&serde_json::Map<String, serde_json::Value>>, FormatError> {
    match &card.source {
        CardSource::Local { collector, params } if collector == "agent_status" => {
            Ok(params.as_ref())
        }
        CardSource::Local { collector, .. } => Err(FormatError::new(format!(
            "card `{}` uses local collector `{collector}`, expected `agent_status`",
            card.id
        ))),
        CardSource::Prometheus { .. } => Err(FormatError::new(format!(
            "card `{}` has non-local source, expected `agent_status`",
            card.id
        ))),
    }
}

pub fn collect_agent_status_card(
    card: &CardDefinition,
    kanban_cli_path: &Path,
    agents_dir: &Path,
) -> Result<String, FormatError> {
    ensure_agent_status_params(card)?;

    if kanban_cli_path.exists() {
        let output = Command::new(kanban_cli_path)
            .args(["board", "--json"])
            .output()
            .map_err(|err| {
                FormatError::new(format!(
                    "failed to execute kanban CLI {}: {err}",
                    kanban_cli_path.display()
                ))
            })?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
            return Err(FormatError::new(format!(
                "kanban CLI exited with status {:?}: {stderr}",
                output.status.code()
            )));
        }
        let stdout = String::from_utf8_lossy(&output.stdout);
        return collect_agent_status_from_json(card, &stdout);
    }

    collect_workspace_fallback(card, agents_dir)
}

fn collect_workspace_fallback(
    card: &CardDefinition,
    agents_dir: &Path,
) -> Result<String, FormatError> {
    let entries = fs::read_dir(agents_dir).map_err(|err| {
        FormatError::new(format!(
            "kanban CLI unavailable and cannot read agents_dir {}: {err}",
            agents_dir.display()
        ))
    })?;

    let mut workspaces: Vec<String> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                workspaces.push(name.to_string());
            }
        }
    }
    workspaces.sort();

    let fmt = card.format.clone().unwrap_or_default();
    match card.card_type {
        CardType::Number => {
            let caption = fmt
                .caption
                .as_deref()
                .unwrap_or("workspaces (kanban n/a)");
            format_number_text(&workspaces.len().to_string(), Some(caption))
        }
        CardType::Text => {
            let max_lines = fmt.max_lines.unwrap_or(12);
            let mut lines = Vec::new();
            if workspaces.is_empty() {
                lines.push("No agent workspaces found (kanban n/a)".to_string());
            } else {
                lines.push(format!(
                    "Workspaces: {} (kanban n/a)",
                    workspaces.len()
                ));
                for ws in workspaces {
                    lines.push(ws);
                }
            }
            format_text(&lines, Some(max_lines))
        }
        CardType::Chart => Err(FormatError::new(
            "kanban CLI unavailable for agent_status chart view",
        )),
    }
}

pub fn collect_agent_status_from_json(
    card: &CardDefinition,
    board_json: &str,
) -> Result<String, FormatError> {
    let params = ensure_agent_status_params(card)?;
    let board: BoardSnapshot = serde_json::from_str(board_json)
        .map_err(|err| FormatError::new(format!("invalid kanban board JSON: {err}")))?;

    let fmt = card.format.clone().unwrap_or_default();
    match card.card_type {
        CardType::Number => format_agent_number(&board, params, &fmt),
        CardType::Text => format_agent_roster(&board, &fmt),
        CardType::Chart => format_agent_chart(&board, params, &fmt),
    }
}

fn format_agent_number(
    board: &BoardSnapshot,
    params: Option<&serde_json::Map<String, serde_json::Value>>,
    fmt: &CardFormat,
) -> Result<String, FormatError> {
    let view = params
        .and_then(|p| p.get("view"))
        .and_then(|v| v.as_str())
        .unwrap_or("agents");

    match view {
        "agents" => {
            let total = board.capacity.len();
            let enabled = board.capacity.iter().filter(|a| a.is_enabled).count();
            let busy = board
                .capacity
                .iter()
                .filter(|a| a.is_enabled && a.active_tasks > 0)
                .count();

            let value = format!("{enabled}/{total}");
            let default_caption = format!("agents enabled ({busy} busy)");
            let caption = fmt.caption.as_deref().unwrap_or(&default_caption);
            format_number_text(&value, Some(caption))
        }
        "done_7d" => {
            let has_timestamps = board.tasks.iter().any(|t| {
                t.completed_at.as_deref().is_some_and(|s| !s.is_empty())
                    || t.updated_at.as_deref().is_some_and(|s| !s.is_empty())
            });

            let (count, default_caption) = if has_timestamps {
                let now = Utc::now();
                let cutoff_7d = now - Duration::days(7);
                let cutoff_14d = now - Duration::days(14);
                let mut recent_7d = 0usize;
                let mut prev_7d = 0usize;

                for task in board.tasks.iter().filter(|t| t.state == "DONE") {
                    let ts = task
                        .completed_at
                        .as_deref()
                        .filter(|s| !s.is_empty())
                        .or_else(|| task.updated_at.as_deref().filter(|s| !s.is_empty()));
                    if let Some(dt) = ts
                        .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
                        .map(|d| d.with_timezone(&Utc))
                    {
                        if dt >= cutoff_7d {
                            recent_7d += 1;
                        } else if dt >= cutoff_14d {
                            prev_7d += 1;
                        }
                    }
                }

                let caption = if prev_7d == 0 {
                    "prev 7d: 0".to_string()
                } else {
                    let pct = (((recent_7d as f64 - prev_7d as f64) / prev_7d as f64) * 100.0)
                        .round() as i64;
                    if pct > 0 {
                        format!("+{pct}% vs prev 7d")
                    } else {
                        format!("{pct}% vs prev 7d")
                    }
                };
                (recent_7d, caption)
            } else {
                let total_done = board.tasks.iter().filter(|t| t.state == "DONE").count();
                (total_done, "tasks done (all-time)".to_string())
            };

            let caption = fmt.caption.as_deref().unwrap_or(&default_caption);
            format_number_text(&count.to_string(), Some(caption))
        }
        "done_all_time" => {
            let total_done = board.tasks.iter().filter(|t| t.state == "DONE").count();
            let caption = fmt.caption.as_deref().unwrap_or("tasks done (all-time)");
            format_number_text(&total_done.to_string(), Some(caption))
        }
        other => Err(FormatError::new(format!(
            "unsupported agent_status number view `{other}` (expected `agents`, `done_7d`, or `done_all_time`)"
        ))),
    }
}

fn format_agent_roster(board: &BoardSnapshot, fmt: &CardFormat) -> Result<String, FormatError> {
    let max_lines = fmt.max_lines.unwrap_or(12);
    let mut claimed_by_agent: BTreeMap<&str, Vec<(&str, &str)>> = BTreeMap::new();
    for task in &board.tasks {
        if let Some(owner) = task.claimed_by_name.as_deref() {
            if !owner.is_empty() && owner != "-" {
                claimed_by_agent
                    .entry(owner)
                    .or_default()
                    .push((task.id.as_str(), task.state.as_str()));
            }
        }
    }

    let mut lines = Vec::new();
    for agent in &board.capacity {
        let state = if !agent.is_enabled {
            "disabled"
        } else if agent.active_tasks > 0 {
            "busy"
        } else {
            "ready"
        };

        let mut line = format!(
            "{} ({}): {} {}/{}",
            agent.agent_name, agent.role, state, agent.active_tasks, agent.max_concurrent
        );

        if let Some(tasks) = claimed_by_agent.get(agent.agent_name.as_str()) {
            let task_list: Vec<String> = tasks
                .iter()
                .map(|(id, st)| format!("{id} {st}"))
                .collect();
            line.push_str(&format!(" [{}]", task_list.join(", ")));
        }

        lines.push(line);
    }

    let blocked = board.tasks.iter().filter(|t| t.state == "BLOCKED").count();
    let escalated = board.tasks.iter().filter(|t| t.state == "ESCALATED").count();
    if blocked > 0 || escalated > 0 {
        lines.push(format!("Alerts: {blocked} blocked, {escalated} escalated"));
    }

    if lines.is_empty() {
        lines.push("No agents registered".to_string());
    }

    format_text(&lines, Some(max_lines))
}

fn format_agent_chart(
    board: &BoardSnapshot,
    params: Option<&serde_json::Map<String, serde_json::Value>>,
    fmt: &CardFormat,
) -> Result<String, FormatError> {
    let view = params
        .and_then(|p| p.get("view"))
        .and_then(|v| v.as_str())
        .unwrap_or("pipeline");

    let chart_type = fmt.chart_type.unwrap_or(ChartType::Bar);
    let opts = ChartOptions {
        chart_type,
        unit: fmt.unit.clone(),
        stacked: fmt.stacked.unwrap_or(false),
        horizontal: fmt.horizontal.unwrap_or(false),
        max_rows: fmt.max_rows.unwrap_or(HARD_MAX_CHART_ROWS),
        max_series: fmt.max_series.unwrap_or(HARD_MAX_CHART_SERIES),
        decimals: fmt.decimals.unwrap_or(0),
    };

    match view {
        "pipeline" => {
            let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
            for st in PIPELINE_STATES {
                counts.insert(st, 0);
            }
            for task in &board.tasks {
                *counts.entry(task.state.as_str()).or_insert(0) += 1;
            }
            let mut rows = Vec::new();
            for st in PIPELINE_STATES {
                rows.push(ChartRow {
                    label: (*st).to_string(),
                    values: vec![counts.get(st).copied().unwrap_or(0) as f64],
                });
            }
            format_chart(&opts, "state", &["tasks".to_string()], &rows)
        }
        "capacity" => {
            let rows: Vec<ChartRow> = board
                .capacity
                .iter()
                .map(|a| ChartRow {
                    label: a.agent_name.clone(),
                    values: vec![a.active_tasks as f64],
                })
                .collect();
            format_chart(&opts, "agent", &["active".to_string()], &rows)
        }
        other => Err(FormatError::new(format!(
            "unsupported agent_status chart view `{other}` (expected `pipeline` or `capacity`)"
        ))),
    }
}
