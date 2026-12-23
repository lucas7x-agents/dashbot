use std::fmt::Write as _;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use chrono::Utc;
use serde::{Deserialize, Serialize};

use crate::discovery::local::{LocalDiscovery, ProbeStatus};
use crate::discovery::prometheus::PrometheusDiscovery;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DiscoverySnapshot {
    pub discovered_at_utc: String,
    pub local: LocalDiscovery,
    pub prometheus: PrometheusDiscovery,
    pub errors: Vec<String>,
}

impl DiscoverySnapshot {
    pub fn new(local: LocalDiscovery, prometheus: PrometheusDiscovery) -> Self {
        let mut errors = Vec::new();
        if local.cpu.status == ProbeStatus::Error {
            if let Some(msg) = &local.cpu.message {
                errors.push(format!("local.cpu: {msg}"));
            }
        }
        if local.memory.status == ProbeStatus::Error {
            if let Some(msg) = &local.memory.message {
                errors.push(format!("local.memory: {msg}"));
            }
        }
        if local.disk.status == ProbeStatus::Error {
            if let Some(msg) = &local.disk.message {
                errors.push(format!("local.disk: {msg}"));
            }
        }
        if local.host.status == ProbeStatus::Error {
            if let Some(msg) = &local.host.message {
                errors.push(format!("local.host: {msg}"));
            }
        }
        if local.network.status == ProbeStatus::Error {
            if let Some(msg) = &local.network.message {
                errors.push(format!("local.network: {msg}"));
            }
        }
        if local.processes.status == ProbeStatus::Error {
            if let Some(msg) = &local.processes.message {
                errors.push(format!("local.processes: {msg}"));
            }
        }
        if local.workspace.status == ProbeStatus::Error {
            if let Some(msg) = &local.workspace.message {
                errors.push(format!("local.workspace: {msg}"));
            }
        }
        if prometheus.status == ProbeStatus::Error {
            if let Some(msg) = &prometheus.error {
                errors.push(format!("prometheus: {msg}"));
            }
        }

        Self {
            discovered_at_utc: Utc::now().to_rfc3339(),
            local,
            prometheus,
            errors,
        }
    }
}

pub fn render_discovery_markdown(snapshot: &DiscoverySnapshot) -> String {
    let mut md = String::new();
    let _ = writeln!(md, "# DashBot Discovery Catalog");
    let _ = writeln!(md);
    let _ = writeln!(md, "- **Discovered (UTC):** `{}`", snapshot.discovered_at_utc);

    let local_ok_count = [
        snapshot.local.cpu.is_ok(),
        snapshot.local.memory.is_ok(),
        snapshot.local.disk.is_ok(),
        snapshot.local.host.is_ok(),
        snapshot.local.network.is_ok(),
        snapshot.local.processes.is_ok(),
        snapshot.local.workspace.is_ok(),
    ]
    .into_iter()
    .filter(|ok| *ok)
    .count();

    let targets_up = snapshot
        .prometheus
        .targets
        .iter()
        .filter(|t| t.health == "up")
        .count();
    let targets_total = snapshot.prometheus.targets.len();

    let _ = writeln!(
        md,
        "- **Local sources available:** `{local_ok_count}/7`"
    );
    let _ = writeln!(
        md,
        "- **Prometheus:** `{}` (`{targets_up}/{targets_total}` targets up, `{}` metrics across `{}` jobs, mapping: `{}`)",
        snapshot.prometheus.url,
        snapshot.prometheus.metrics.len(),
        snapshot.prometheus.jobs.len(),
        snapshot.prometheus.job_mapping
    );

    if let Some(err) = &snapshot.prometheus.error {
        let _ = writeln!(md, "- **Prometheus error:** `{err}`");
    }

    let _ = writeln!(md);
    let _ = writeln!(md, "## Local System Metrics");
    let _ = writeln!(md);
    let _ = writeln!(md, "| Category | Status | Sample |");
    let _ = writeln!(md, "| :--- | :--- | :--- |");

    if let Some(cpu) = &snapshot.local.cpu.data {
        let _ = writeln!(
            md,
            "| CPU | ok | {} cores, load {:.2}/{:.2}/{:.2}, idle {:.1}% |",
            cpu.logical_cores, cpu.load_1m, cpu.load_5m, cpu.load_15m, cpu.idle_pct
        );
    } else {
        let _ = writeln!(
            md,
            "| CPU | error | {} |",
            snapshot.local.cpu.message.as_deref().unwrap_or("unavailable")
        );
    }

    if let Some(mem) = &snapshot.local.memory.data {
        let total_gb = mem.total_bytes as f64 / (1024.0 * 1024.0 * 1024.0);
        let used_gb = mem.used_bytes as f64 / (1024.0 * 1024.0 * 1024.0);
        let _ = writeln!(
            md,
            "| Memory | ok | {used_gb:.2}/{total_gb:.2} GB ({:.1}%) |",
            mem.used_pct
        );
    } else {
        let _ = writeln!(
            md,
            "| Memory | error | {} |",
            snapshot.local.memory.message.as_deref().unwrap_or("unavailable")
        );
    }

    if let Some(disk) = &snapshot.local.disk.data {
        let _ = writeln!(
            md,
            "| Disk | ok | {} mounts, {} block devices |",
            disk.mounts.len(),
            disk.diskstats.len()
        );
    } else {
        let _ = writeln!(
            md,
            "| Disk | error | {} |",
            snapshot.local.disk.message.as_deref().unwrap_or("unavailable")
        );
    }

    if let Some(host) = &snapshot.local.host.data {
        let _ = writeln!(
            md,
            "| Host | ok | {}, {}, uptime {:.0}s |",
            host.hostname, host.os_pretty_name, host.uptime_seconds
        );
    } else {
        let _ = writeln!(
            md,
            "| Host | error | {} |",
            snapshot.local.host.message.as_deref().unwrap_or("unavailable")
        );
    }

    if let Some(net) = &snapshot.local.network.data {
        let _ = writeln!(
            md,
            "| Network | ok | {} interfaces |",
            net.interfaces.len()
        );
    } else {
        let _ = writeln!(
            md,
            "| Network | error | {} |",
            snapshot.local.network.message.as_deref().unwrap_or("unavailable")
        );
    }

    if let Some(procs) = &snapshot.local.processes.data {
        let _ = writeln!(
            md,
            "| Processes | ok | {} total |",
            procs.total_processes
        );
    } else {
        let _ = writeln!(
            md,
            "| Processes | error | {} |",
            snapshot.local.processes.message.as_deref().unwrap_or("unavailable")
        );
    }

    if let Some(ws) = &snapshot.local.workspace.data {
        let _ = writeln!(
            md,
            "| Workspace | ok | {:.2}/{:.2} GB ({:.1}%) |",
            ws.used_gb, ws.total_gb, ws.used_pct
        );
    } else {
        let _ = writeln!(
            md,
            "| Workspace | error | {} |",
            snapshot.local.workspace.message.as_deref().unwrap_or("unavailable")
        );
    }

    let _ = writeln!(md);
    let _ = writeln!(md, "## Prometheus Scrape Targets");
    let _ = writeln!(md);
    if snapshot.prometheus.targets.is_empty() {
        let _ = writeln!(md, "_No active targets discovered._");
    } else {
        let _ = writeln!(
            md,
            "| Job | Instance | Health | Scrape Interval | Last Error |"
        );
        let _ = writeln!(md, "| :--- | :--- | :--- | :--- | :--- |");
        for t in &snapshot.prometheus.targets {
            let _ = writeln!(
                md,
                "| {} | {} | {} | {} | {} |",
                t.job, t.instance, t.health, t.scrape_interval, t.last_error
            );
        }
    }

    let _ = writeln!(md);
    let _ = writeln!(md, "## Prometheus Metrics by Job");
    if snapshot.prometheus.jobs.is_empty() {
        let _ = writeln!(md);
        let _ = writeln!(md, "_No metrics discovered._");
    } else {
        for job in &snapshot.prometheus.jobs {
            let _ = writeln!(md);
            let _ = writeln!(md, "### {}", job.job);
            let _ = writeln!(md);
            let _ = writeln!(md, "| Metric | Type | Series | Help |");
            let _ = writeln!(md, "| :--- | :--- | :--- | :--- |");
            for m in &job.metrics {
                let _ = writeln!(
                    md,
                    "| `{}` | {} | {} | {} |",
                    m.name,
                    m.metric_type,
                    m.series_count,
                    m.help.replace('|', "\\|")
                );
            }
        }
    }

    md
}

pub fn write_discovery_reports(
    catalog_dir: &Path,
    snapshot: &DiscoverySnapshot,
) -> Result<(PathBuf, PathBuf), io::Error> {
    fs::create_dir_all(catalog_dir)?;

    let json_path = catalog_dir.join("discovered.json");
    let json_body = serde_json::to_string_pretty(snapshot)
        .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
    fs::write(&json_path, json_body)?;

    let md_path = catalog_dir.join("DISCOVERY.md");
    let md_body = render_discovery_markdown(snapshot);
    fs::write(&md_path, md_body)?;

    Ok((json_path, md_path))
}
