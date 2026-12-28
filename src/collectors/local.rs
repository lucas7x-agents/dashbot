use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use crate::collectors::formatters::{
    format_chart, format_gauge, format_number_text, format_number_value, format_text,
    ChartOptions, ChartRow, FormatError, HARD_MAX_CHART_ROWS, HARD_MAX_CHART_SERIES,
};
use crate::discovery::local::{discover_local_with_cpu_sample, SysRoot};
use crate::manifest::schema::{CardDefinition, CardFormat, CardSource, CardType, ChartType};

const DEFAULT_CPU_SAMPLE_DELAY: Duration = Duration::from_millis(200);
const BYTES_PER_MB: f64 = 1024.0 * 1024.0;
const BYTES_PER_GB: f64 = 1024.0 * 1024.0 * 1024.0;

pub fn collect_local_card(
    card: &CardDefinition,
    sys_root: &SysRoot,
    workspace_path: &Path,
) -> Result<String, FormatError> {
    collect_local_card_with_cpu_sample(card, sys_root, workspace_path, DEFAULT_CPU_SAMPLE_DELAY)
}

pub fn collect_local_card_with_cpu_sample(
    card: &CardDefinition,
    sys_root: &SysRoot,
    workspace_path: &Path,
    cpu_sample_delay: Duration,
) -> Result<String, FormatError> {
    let collector = match &card.source {
        CardSource::Local { collector, .. } => collector.as_str(),
        CardSource::Prometheus { .. } => {
            return Err(FormatError::new(format!(
                "card `{}` has non-local source",
                card.id
            )));
        }
    };

    let fmt = card.format.as_ref();
    let local = discover_local_with_cpu_sample(sys_root, workspace_path, cpu_sample_delay);

    match collector {
        "cpu_usage" => {
            let cpu = local.cpu.data.as_ref().ok_or_else(|| {
                FormatError::new(
                    local
                        .cpu
                        .message
                        .as_deref()
                        .unwrap_or("cpu metrics unavailable"),
                )
            })?;
            let active_pct = (100.0 - cpu.idle_pct).clamp(0.0, 100.0);
            match card.card_type {
                CardType::Number => format_number_value(
                    active_pct,
                    fmt.and_then(|f| f.unit.as_deref()).or(Some("%")),
                    fmt.and_then(|f| f.decimals).unwrap_or(1),
                    fmt.and_then(|f| f.caption.as_deref()),
                ),
                CardType::Chart => {
                    let opts = chart_options(fmt, ChartType::Bar, Some("%"), 1);
                    if opts.chart_type == ChartType::Gauge {
                        format_gauge(
                            active_pct,
                            fmt.and_then(|f| f.gauge_max).or(Some(100.0)),
                            opts.unit.as_deref(),
                            opts.decimals,
                        )
                    } else {
                        let rows = vec![
                            ChartRow {
                                label: "user".to_string(),
                                values: vec![cpu.user_pct],
                            },
                            ChartRow {
                                label: "system".to_string(),
                                values: vec![cpu.system_pct],
                            },
                            ChartRow {
                                label: "iowait".to_string(),
                                values: vec![cpu.iowait_pct],
                            },
                            ChartRow {
                                label: "idle".to_string(),
                                values: vec![cpu.idle_pct],
                            },
                        ];
                        format_chart(&opts, "mode", &["pct".to_string()], &rows)
                    }
                }
                CardType::Text => {
                    let lines = vec![
                        format!("active: {active_pct:.1}% ({} cores)", cpu.logical_cores),
                        format!("user: {:.1}% | system: {:.1}%", cpu.user_pct, cpu.system_pct),
                        format!("iowait: {:.1}% | idle: {:.1}%", cpu.iowait_pct, cpu.idle_pct),
                    ];
                    format_text(&lines, fmt.and_then(|f| f.max_lines))
                }
            }
        }
        "load_average" => {
            let cpu = local.cpu.data.as_ref().ok_or_else(|| {
                FormatError::new(
                    local
                        .cpu
                        .message
                        .as_deref()
                        .unwrap_or("load average unavailable"),
                )
            })?;
            match card.card_type {
                CardType::Number => format_number_value(
                    cpu.load_1m,
                    fmt.and_then(|f| f.unit.as_deref()),
                    fmt.and_then(|f| f.decimals).unwrap_or(2),
                    fmt.and_then(|f| f.caption.as_deref()),
                ),
                CardType::Chart => {
                    let opts = chart_options(fmt, ChartType::Bar, None, 2);
                    if opts.chart_type == ChartType::Gauge {
                        format_gauge(
                            cpu.load_1m,
                            fmt.and_then(|f| f.gauge_max)
                                .or(Some(cpu.logical_cores as f64)),
                            opts.unit.as_deref(),
                            opts.decimals,
                        )
                    } else {
                        let rows = vec![
                            ChartRow {
                                label: "1m".to_string(),
                                values: vec![cpu.load_1m],
                            },
                            ChartRow {
                                label: "5m".to_string(),
                                values: vec![cpu.load_5m],
                            },
                            ChartRow {
                                label: "15m".to_string(),
                                values: vec![cpu.load_15m],
                            },
                        ];
                        format_chart(&opts, "window", &["load".to_string()], &rows)
                    }
                }
                CardType::Text => {
                    let lines = vec![format!(
                        "load: {:.2} (1m), {:.2} (5m), {:.2} (15m)",
                        cpu.load_1m, cpu.load_5m, cpu.load_15m
                    )];
                    format_text(&lines, fmt.and_then(|f| f.max_lines))
                }
            }
        }
        "memory_usage" => {
            let mem = local.memory.data.as_ref().ok_or_else(|| {
                FormatError::new(
                    local
                        .memory
                        .message
                        .as_deref()
                        .unwrap_or("memory metrics unavailable"),
                )
            })?;
            match card.card_type {
                CardType::Number => format_number_value(
                    mem.used_pct,
                    fmt.and_then(|f| f.unit.as_deref()).or(Some("%")),
                    fmt.and_then(|f| f.decimals).unwrap_or(1),
                    fmt.and_then(|f| f.caption.as_deref()),
                ),
                CardType::Chart => {
                    let opts = chart_options(fmt, ChartType::Bar, Some("GB"), 2);
                    if opts.chart_type == ChartType::Gauge {
                        format_gauge(
                            mem.used_pct,
                            fmt.and_then(|f| f.gauge_max).or(Some(100.0)),
                            fmt.and_then(|f| f.unit.as_deref()).or(Some("%")),
                            opts.decimals,
                        )
                    } else {
                        let rows = vec![
                            ChartRow {
                                label: "used".to_string(),
                                values: vec![mem.used_bytes as f64 / BYTES_PER_GB],
                            },
                            ChartRow {
                                label: "available".to_string(),
                                values: vec![mem.available_bytes as f64 / BYTES_PER_GB],
                            },
                            ChartRow {
                                label: "buffers".to_string(),
                                values: vec![mem.buffers_bytes as f64 / BYTES_PER_GB],
                            },
                            ChartRow {
                                label: "cached".to_string(),
                                values: vec![mem.cached_bytes as f64 / BYTES_PER_GB],
                            },
                        ];
                        format_chart(&opts, "segment", &["GB".to_string()], &rows)
                    }
                }
                CardType::Text => {
                    let lines = vec![
                        format!(
                            "RAM: {:.2}/{:.2} GB ({:.1}%)",
                            mem.used_bytes as f64 / BYTES_PER_GB,
                            mem.total_bytes as f64 / BYTES_PER_GB,
                            mem.used_pct
                        ),
                        format!(
                            "Swap: {:.2}/{:.2} GB ({:.1}%)",
                            mem.swap_used_bytes as f64 / BYTES_PER_GB,
                            mem.swap_total_bytes as f64 / BYTES_PER_GB,
                            mem.swap_used_pct
                        ),
                    ];
                    format_text(&lines, fmt.and_then(|f| f.max_lines))
                }
            }
        }
        "disk_usage" => {
            let disk = local.disk.data.as_ref().ok_or_else(|| {
                FormatError::new(
                    local
                        .disk
                        .message
                        .as_deref()
                        .unwrap_or("disk metrics unavailable"),
                )
            })?;
            if disk.mounts.is_empty() {
                return Err(FormatError::new("no mounted filesystems found"));
            }
            match card.card_type {
                CardType::Chart => {
                    let opts = chart_options(fmt, ChartType::Bar, Some("%"), 1);
                    let rows: Vec<ChartRow> = disk
                        .mounts
                        .iter()
                        .map(|m| ChartRow {
                            label: m.mountpoint.clone(),
                            values: vec![m.used_pct],
                        })
                        .collect();
                    format_chart(&opts, "mount", &["Used".to_string()], &rows)
                }
                CardType::Number => {
                    let max_used = disk
                        .mounts
                        .iter()
                        .map(|m| m.used_pct)
                        .fold(0.0_f64, f64::max);
                    format_number_value(
                        max_used,
                        fmt.and_then(|f| f.unit.as_deref()).or(Some("%")),
                        fmt.and_then(|f| f.decimals).unwrap_or(1),
                        fmt.and_then(|f| f.caption.as_deref()),
                    )
                }
                CardType::Text => {
                    let lines: Vec<String> = disk
                        .mounts
                        .iter()
                        .map(|m| {
                            format!(
                                "{}: {:.1}% ({:.1}/{:.1} GB)",
                                m.mountpoint, m.used_pct, m.used_gb, m.total_gb
                            )
                        })
                        .collect();
                    format_text(&lines, fmt.and_then(|f| f.max_lines))
                }
            }
        }
        "uptime" => {
            let host = local.host.data.as_ref().ok_or_else(|| {
                FormatError::new(
                    local
                        .host
                        .message
                        .as_deref()
                        .unwrap_or("host uptime unavailable"),
                )
            })?;
            let formatted = format_uptime(host.uptime_seconds);
            match card.card_type {
                CardType::Number => {
                    format_number_text(&formatted, fmt.and_then(|f| f.caption.as_deref()))
                }
                CardType::Text => {
                    let lines = vec![
                        format!("uptime: {formatted}"),
                        format!("host: {}", host.hostname),
                    ];
                    format_text(&lines, fmt.and_then(|f| f.max_lines))
                }
                CardType::Chart => format_gauge(
                    host.uptime_seconds / 86_400.0,
                    fmt.and_then(|f| f.gauge_max),
                    fmt.and_then(|f| f.unit.as_deref()).or(Some("days")),
                    fmt.and_then(|f| f.decimals).unwrap_or(1),
                ),
            }
        }
        "network_io" => {
            let net = local.network.data.as_ref().ok_or_else(|| {
                FormatError::new(
                    local
                        .network
                        .message
                        .as_deref()
                        .unwrap_or("network metrics unavailable"),
                )
            })?;
            if net.interfaces.is_empty() {
                return Err(FormatError::new("no network interfaces found"));
            }
            match card.card_type {
                CardType::Chart => {
                    let opts = chart_options(fmt, ChartType::Bar, Some("MB"), 1);
                    let rows: Vec<ChartRow> = net
                        .interfaces
                        .iter()
                        .map(|i| ChartRow {
                            label: i.interface.clone(),
                            values: vec![
                                i.rx_bytes as f64 / BYTES_PER_MB,
                                i.tx_bytes as f64 / BYTES_PER_MB,
                            ],
                        })
                        .collect();
                    format_chart(
                        &opts,
                        "interface",
                        &["RX_MB".to_string(), "TX_MB".to_string()],
                        &rows,
                    )
                }
                CardType::Number => {
                    let total_mb: f64 = net
                        .interfaces
                        .iter()
                        .map(|i| (i.rx_bytes.saturating_add(i.tx_bytes)) as f64 / BYTES_PER_MB)
                        .sum();
                    format_number_value(
                        total_mb,
                        fmt.and_then(|f| f.unit.as_deref()).or(Some("MB")),
                        fmt.and_then(|f| f.decimals).unwrap_or(1),
                        fmt.and_then(|f| f.caption.as_deref()),
                    )
                }
                CardType::Text => {
                    let lines: Vec<String> = net
                        .interfaces
                        .iter()
                        .map(|i| {
                            format!(
                                "{}: rx {:.1} MB / tx {:.1} MB (errs {}/{})",
                                i.interface,
                                i.rx_bytes as f64 / BYTES_PER_MB,
                                i.tx_bytes as f64 / BYTES_PER_MB,
                                i.rx_errors,
                                i.tx_errors
                            )
                        })
                        .collect();
                    format_text(&lines, fmt.and_then(|f| f.max_lines))
                }
            }
        }
        "socket_states" => {
            let net = local.network.data.as_ref().ok_or_else(|| {
                FormatError::new(
                    local
                        .network
                        .message
                        .as_deref()
                        .unwrap_or("socket state metrics unavailable"),
                )
            })?;
            let mut merged: BTreeMap<String, usize> = BTreeMap::new();
            for (k, v) in &net.sockets.tcp {
                *merged.entry(k.clone()).or_insert(0) += *v;
            }
            for (k, v) in &net.sockets.udp {
                *merged.entry(k.clone()).or_insert(0) += *v;
            }
            if merged.is_empty() {
                return Err(FormatError::new("no socket state data available"));
            }
            match card.card_type {
                CardType::Chart => {
                    let opts = chart_options(fmt, ChartType::Bar, None, 0);
                    let mut pairs: Vec<(String, usize)> = merged.into_iter().collect();
                    pairs.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
                    let rows: Vec<ChartRow> = pairs
                        .into_iter()
                        .map(|(state, count)| ChartRow {
                            label: state,
                            values: vec![count as f64],
                        })
                        .collect();
                    format_chart(&opts, "state", &["count".to_string()], &rows)
                }
                CardType::Number => {
                    let total: usize = merged.values().sum();
                    format_number_value(
                        total as f64,
                        fmt.and_then(|f| f.unit.as_deref()),
                        fmt.and_then(|f| f.decimals).unwrap_or(0),
                        fmt.and_then(|f| f.caption.as_deref()),
                    )
                }
                CardType::Text => {
                    let lines: Vec<String> =
                        merged.into_iter().map(|(k, v)| format!("{k}: {v}")).collect();
                    format_text(&lines, fmt.and_then(|f| f.max_lines))
                }
            }
        }
        "top_processes" => {
            let procs = local.processes.data.as_ref().ok_or_else(|| {
                FormatError::new(
                    local
                        .processes
                        .message
                        .as_deref()
                        .unwrap_or("process metrics unavailable"),
                )
            })?;
            if procs.top_processes.is_empty() {
                return Err(FormatError::new("no process metrics available"));
            }
            match card.card_type {
                CardType::Chart => {
                    let opts = chart_options(fmt, ChartType::Bar, Some("MB"), 1);
                    let rows: Vec<ChartRow> = procs
                        .top_processes
                        .iter()
                        .map(|p| ChartRow {
                            label: p.name.clone(),
                            values: vec![p.rss_bytes as f64 / BYTES_PER_MB],
                        })
                        .collect();
                    format_chart(&opts, "process", &["RSS_MB".to_string()], &rows)
                }
                CardType::Number => format_number_value(
                    procs.total_processes as f64,
                    fmt.and_then(|f| f.unit.as_deref()),
                    fmt.and_then(|f| f.decimals).unwrap_or(0),
                    fmt.and_then(|f| f.caption.as_deref()),
                ),
                CardType::Text => {
                    let lines: Vec<String> = procs
                        .top_processes
                        .iter()
                        .map(|p| {
                            format!(
                                "{} (pid {}): {:.1} MB",
                                p.name,
                                p.pid,
                                p.rss_bytes as f64 / BYTES_PER_MB
                            )
                        })
                        .collect();
                    format_text(&lines, fmt.and_then(|f| f.max_lines))
                }
            }
        }
        "system_summary" => {
            let mut lines = Vec::new();
            if let Some(host) = &local.host.data {
                lines.push(format!(
                    "Host: {} ({})",
                    host.hostname, host.os_pretty_name
                ));
                lines.push(format!("Uptime: {}", format_uptime(host.uptime_seconds)));
            }
            if let Some(cpu) = &local.cpu.data {
                let active = (100.0 - cpu.idle_pct).clamp(0.0, 100.0);
                lines.push(format!(
                    "CPU: {:.1}% active ({} cores) | load {:.2}/{:.2}/{:.2}",
                    active, cpu.logical_cores, cpu.load_1m, cpu.load_5m, cpu.load_15m
                ));
            }
            // DB-17: prefer the cgroup v2 limit (memory.current/memory.max) over /proc/meminfo,
            // and label the line with the source so a host can tell a container limit from host RAM.
            let (used_bytes, max_bytes, used_pct, source) = match read_cgroup_v2_memory(sys_root) {
                Some((used, max, pct)) => (used, max, pct, cgroup_v2_source_note()),
                None => match &local.memory.data {
                    Some(mem) => (
                        mem.used_bytes,
                        mem.total_bytes,
                        mem.used_pct,
                        meminfo_source_note(),
                    ),
                    None => (0, 0, 0.0, meminfo_source_note()),
                },
            };
            lines.push(format!(
                "RAM: {:.2}/{:.2} GB ({:.1}% in {})",
                used_bytes as f64 / BYTES_PER_GB,
                max_bytes as f64 / BYTES_PER_GB,
                used_pct,
                source
            ));
            if let Some(ws) = &local.workspace.data {
                lines.push(format!(
                    "Workspace: {:.2}/{:.2} GB ({:.1}%)",
                    ws.used_gb, ws.total_gb, ws.used_pct
                ));
            }
            if lines.is_empty() {
                return Err(FormatError::new("system summary data unavailable"));
            }
            match card.card_type {
                CardType::Text => format_text(&lines, fmt.and_then(|f| f.max_lines)),
                CardType::Number => {
                    format_number_text(&lines[0], fmt.and_then(|f| f.caption.as_deref()))
                }
                CardType::Chart => Err(FormatError::new(
                    "system_summary collector does not support chart card type",
                )),
            }
        }
        "agent_status" => crate::collectors::agents::collect_agent_status_card(
            card,
            Path::new(crate::config::DEFAULT_KANBAN_CLI_PATH),
            Path::new(crate::config::DEFAULT_AGENTS_DIR),
        ),
        other => Err(FormatError::new(format!("unknown local collector `{other}`"))),
    }
}

fn chart_options(
    fmt: Option<&CardFormat>,
    default_type: ChartType,
    default_unit: Option<&str>,
    default_decimals: u8,
) -> ChartOptions {
    ChartOptions {
        chart_type: fmt.and_then(|f| f.chart_type).unwrap_or(default_type),
        unit: fmt
            .and_then(|f| f.unit.clone())
            .or_else(|| default_unit.map(ToString::to_string)),
        stacked: fmt.and_then(|f| f.stacked).unwrap_or(false),
        horizontal: fmt.and_then(|f| f.horizontal).unwrap_or(false),
        max_rows: fmt
            .and_then(|f| f.max_rows)
            .unwrap_or(HARD_MAX_CHART_ROWS)
            .min(HARD_MAX_CHART_ROWS),
        max_series: fmt
            .and_then(|f| f.max_series)
            .unwrap_or(HARD_MAX_CHART_SERIES)
            .min(HARD_MAX_CHART_SERIES),
        decimals: fmt.and_then(|f| f.decimals).unwrap_or(default_decimals),
    }
}

fn read_cgroup_v2_memory(sys_root: &SysRoot) -> Option<(u64, u64, f64)> {
    let current_raw = std::fs::read_to_string(sys_root.join("sys/fs/cgroup/memory.current")).ok()?;
    let max_raw = std::fs::read_to_string(sys_root.join("sys/fs/cgroup/memory.max")).ok()?;

    let current_bytes: u64 = current_raw.trim().parse().ok()?;
    let max_trimmed = max_raw.trim();
    if max_trimmed == "max" {
        return None;
    }
    let max_bytes: u64 = max_trimmed.parse().ok()?;
    if max_bytes == 0 {
        return None;
    }

    let used_pct = ((current_bytes as f64 / max_bytes as f64) * 100.0).clamp(0.0, 100.0);
    Some((current_bytes, max_bytes, used_pct))
}

/// DB-17: label the RAM line with where the number came from so a host can tell a
/// container limit from host memory at a glance. Fixed strings keep output stable.
fn cgroup_v2_source_note() -> &'static str {
    "cgroup v2"
}

fn meminfo_source_note() -> &'static str {
    "/proc/meminfo"
}

fn format_uptime(seconds: f64) -> String {
    let total = seconds.max(0.0).round() as u64;
    let days = total / 86_400;
    let hours = (total % 86_400) / 3_600;
    let mins = (total % 3_600) / 60;
    if days > 0 {
        format!("{days}d {hours}h {mins}m")
    } else if hours > 0 {
        format!("{hours}h {mins}m")
    } else {
        format!("{mins}m")
    }
}
