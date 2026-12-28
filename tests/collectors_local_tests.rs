//! STDD QA_RED test suite for DB-06:
//! Built-in local system collectors (CPU, load, RAM, disk, uptime, net, sockets, procs, summary).
//!
//! Spec references: SPEC §3, §7.2, §7.3, §7.5, AC-4.
//!
//! Expected public API in `src/collectors/mod.rs` (`pub mod local;`) and
//! `src/collectors/local.rs` (accessible via `dashbot::collectors::local`):
//! - `pub fn collect_local_card(card: &CardDefinition, sys_root: &SysRoot, workspace_path: &Path) -> Result<String, FormatError>`
//! - `pub fn collect_local_card_with_cpu_sample(card: &CardDefinition, sys_root: &SysRoot, workspace_path: &Path, cpu_sample_delay: Duration) -> Result<String, FormatError>`
//!   - Supports all 9 registered collectors from SPEC §7.3:
//!     `cpu_usage`, `load_average`, `memory_usage`, `disk_usage`, `uptime`,
//!     `network_io`, `socket_states`, `top_processes`, `system_summary`.
//!   - Formats output strictly via `dashbot::collectors::formatters` according to `card.card_type` and `card.format`.
//!   - Returns `Err(FormatError)` (`exit_code() == 1`, single-line message) on unknown collector,
//!     non-local card source, or unreadable `/proc` source (never panics).

use std::fs;
use std::path::Path;
use std::time::Duration;

use dashbot::collectors::formatters::RUNTIME_EXIT_CODE;
use dashbot::collectors::local::{collect_local_card, collect_local_card_with_cpu_sample};
use dashbot::discovery::local::SysRoot;
use dashbot::manifest::schema::{CardDefinition, CardManifest};
use serde_json::{json, Value};
use tempfile::TempDir;

fn write_file(root: &Path, rel: &str, content: &str) {
    let full = root.join(rel);
    if let Some(parent) = full.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(full, content).unwrap();
}

fn build_fixture(sys_dir: &Path, ws_dir: &Path) {
    write_file(sys_dir, "proc/loadavg", "0.50 1.25 2.00 1/200 999\n");
    write_file(
        sys_dir,
        "proc/stat",
        "cpu  2000 0 1000 6500 500 0 0 0 0 0\n",
    );
    write_file(
        sys_dir,
        "proc/meminfo",
        "\
MemTotal:       16000000 kB
MemFree:         2000000 kB
MemAvailable:    8000000 kB
Buffers:         1000000 kB
Cached:          3000000 kB
SwapTotal:       4000000 kB
SwapFree:        3000000 kB
",
    );
    let mounts = format!(
        "proc /proc proc rw 0 0\n/dev/sda1 {} ext4 rw 0 0\n",
        ws_dir.display()
    );
    write_file(sys_dir, "proc/mounts", &mounts);
    write_file(sys_dir, "proc/uptime", "90061.0 180000.0\n");
    write_file(sys_dir, "proc/sys/kernel/hostname", "dashbot-host\n");
    write_file(sys_dir, "proc/version", "Linux version 6.8.0\n");
    write_file(sys_dir, "etc/os-release", "PRETTY_NAME=\"Ubuntu 24.04\"\n");
    write_file(
        sys_dir,
        "proc/net/dev",
        "\
Inter-|   Receive                                                |  Transmit
 face |bytes    packets errs drop fifo frame compressed multicast|bytes    packets errs drop fifo colls carrier compressed
    lo:   10000     100    0    0    0     0          0         0    10000     100    0    0    0     0       0          0
  eth0: 5242880    5000    1    0    0     0          0         0  2097152    2500    0    2    0     0       0          0
",
    );
    write_file(
        sys_dir,
        "proc/net/tcp",
        "\
  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode
   0: 0100007F:1F90 00000000:0000 0A 00000000:00000000 00:00000000 00000000 0 0 1 1 0 100 0 0 10 0
   1: 0A000005:C350 0A000001:2382 01 00000000:00000000 00:00000000 00:00000000 0 0 2 1 0 100 0 0 10 0
   2: 0A000005:C351 0A000001:2382 01 00000000:00000000 00:00000000 00:00000000 0 0 3 1 0 100 0 0 10 0
",
    );
    write_file(
        sys_dir,
        "proc/net/udp",
        "\
  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode ref pointer drops
   0: 00000000:0035 00000000:0000 07 00000000:00000000 00:00000000 00:00000000 0 0 4 2 0 0
",
    );
    write_file(sys_dir, "proc/10/status", "Name:\tpostgres\nVmRSS:\t 512000 kB\n");
    write_file(sys_dir, "proc/20/status", "Name:\tredis\nVmRSS:\t 128000 kB\n");
    write_file(sys_dir, "proc/30/status", "Name:\tdashbot\nVmRSS:\t   8192 kB\n");
}

fn make_card(card_json: Value) -> CardDefinition {
    let manifest_json = json!({
        "schema_version": 1,
        "cards": [card_json]
    });
    let m = CardManifest::parse_str(&manifest_json.to_string()).unwrap();
    m.cards.into_iter().next().unwrap()
}

fn assert_valid_chart_stdout(out: &str) {
    assert!(!out.contains("```"), "chart stdout must not contain markdown fences");
    assert!(!out.contains("NaN") && !out.contains("inf"));
    assert!(out.starts_with("type: "));
}

// ============================================================================
// 1. CPU, Load Average, and Memory Collectors (SPEC §7.3, AC-4)
// ============================================================================

#[test]
fn cpu_usage_supports_number_gauge_and_bar_chart() {
    let sys = TempDir::new().unwrap();
    let ws = TempDir::new().unwrap();
    build_fixture(sys.path(), ws.path());
    let root = SysRoot::new(sys.path());

    // Number: non-idle = 35.0%
    let num_card = make_card(json!({
        "id": "cpu-num", "enabled": true, "title": "CPU", "request": "CPU %",
        "type": "number", "layout": { "cols": 1, "rows": 1 },
        "source": { "kind": "local", "collector": "cpu_usage" },
        "format": { "unit": "%", "decimals": 1, "caption": "active" }
    }));
    let num_out =
        collect_local_card_with_cpu_sample(&num_card, &root, ws.path(), Duration::from_millis(0))
            .unwrap();
    assert_eq!(num_out.lines().count(), 2);
    assert!(num_out.starts_with("35.0%"));
    assert!(num_out.ends_with("active"));

    // Gauge
    let gauge_card = make_card(json!({
        "id": "cpu-gauge", "enabled": true, "title": "CPU", "request": "CPU gauge",
        "type": "chart", "layout": { "cols": 1, "rows": 1 },
        "source": { "kind": "local", "collector": "cpu_usage" },
        "format": { "chart_type": "gauge", "unit": "%", "gauge_max": 100.0, "decimals": 1 }
    }));
    let gauge_out =
        collect_local_card_with_cpu_sample(&gauge_card, &root, ws.path(), Duration::from_millis(0))
            .unwrap();
    assert_valid_chart_stdout(&gauge_out);
    assert!(gauge_out.starts_with("type: gauge\n"));
    assert!(gauge_out.contains("35.0,100.0"));

    // Bar breakdown (user/system/iowait/idle)
    let bar_card = make_card(json!({
        "id": "cpu-bar", "enabled": true, "title": "CPU Breakdown", "request": "CPU breakdown",
        "type": "chart", "layout": { "cols": 2, "rows": 1 },
        "source": { "kind": "local", "collector": "cpu_usage" },
        "format": { "chart_type": "bar", "unit": "%", "decimals": 1 }
    }));
    let bar_out =
        collect_local_card_with_cpu_sample(&bar_card, &root, ws.path(), Duration::from_millis(0))
            .unwrap();
    assert_valid_chart_stdout(&bar_out);
    assert!(bar_out.contains("user,20.0"));
    assert!(bar_out.contains("system,10.0"));
    assert!(bar_out.contains("idle,65.0"));
}

#[test]
fn load_average_supports_number_and_bar_chart() {
    let sys = TempDir::new().unwrap();
    let ws = TempDir::new().unwrap();
    build_fixture(sys.path(), ws.path());
    let root = SysRoot::new(sys.path());

    let num_card = make_card(json!({
        "id": "load-num", "enabled": true, "title": "Load", "request": "Load 1m",
        "type": "number", "layout": { "cols": 1, "rows": 1 },
        "source": { "kind": "local", "collector": "load_average" },
        "format": { "decimals": 2, "caption": "1m load" }
    }));
    let num_out =
        collect_local_card_with_cpu_sample(&num_card, &root, ws.path(), Duration::from_millis(0))
            .unwrap();
    assert_eq!(num_out, "0.50\n1m load");

    let bar_card = make_card(json!({
        "id": "load-bar", "enabled": true, "title": "Load Avg", "request": "Load 1m/5m/15m",
        "type": "chart", "layout": { "cols": 2, "rows": 1 },
        "source": { "kind": "local", "collector": "load_average" },
        "format": { "chart_type": "bar", "decimals": 2 }
    }));
    let bar_out =
        collect_local_card_with_cpu_sample(&bar_card, &root, ws.path(), Duration::from_millis(0))
            .unwrap();
    assert_valid_chart_stdout(&bar_out);
    assert!(bar_out.contains("1m,0.50"));
    assert!(bar_out.contains("5m,1.25"));
    assert!(bar_out.contains("15m,2.00"));
}

#[test]
fn memory_usage_supports_number_gauge_and_bar_chart() {
    let sys = TempDir::new().unwrap();
    let ws = TempDir::new().unwrap();
    build_fixture(sys.path(), ws.path());
    let root = SysRoot::new(sys.path());

    let num_card = make_card(json!({
        "id": "mem-num", "enabled": true, "title": "RAM", "request": "RAM %",
        "type": "number", "layout": { "cols": 1, "rows": 1 },
        "source": { "kind": "local", "collector": "memory_usage" },
        "format": { "unit": "%", "decimals": 1, "caption": "RAM used" }
    }));
    let num_out =
        collect_local_card_with_cpu_sample(&num_card, &root, ws.path(), Duration::from_millis(0))
            .unwrap();
    assert_eq!(num_out, "50.0%\nRAM used");

    let bar_card = make_card(json!({
        "id": "mem-bar", "enabled": true, "title": "RAM Breakdown", "request": "RAM breakdown",
        "type": "chart", "layout": { "cols": 2, "rows": 2 },
        "source": { "kind": "local", "collector": "memory_usage" },
        "format": { "chart_type": "bar", "unit": "GB", "decimals": 2 }
    }));
    let bar_out =
        collect_local_card_with_cpu_sample(&bar_card, &root, ws.path(), Duration::from_millis(0))
            .unwrap();
    assert_valid_chart_stdout(&bar_out);
    assert!(bar_out.contains("used,"));
    assert!(bar_out.contains("available,"));
}

// ============================================================================
// 2. Disk, Uptime, Network, Sockets, Top Processes, System Summary (SPEC §7.3)
// ============================================================================

#[test]
fn disk_uptime_network_sockets_procs_and_summary_emit_contract_compliant_stdout() {
    let sys = TempDir::new().unwrap();
    let ws = TempDir::new().unwrap();
    build_fixture(sys.path(), ws.path());
    let root = SysRoot::new(sys.path());

    // disk_usage (bar chart)
    let disk_card = make_card(json!({
        "id": "disk-bar", "enabled": true, "title": "Disk", "request": "Disk %",
        "type": "chart", "layout": { "cols": 2, "rows": 2 },
        "source": { "kind": "local", "collector": "disk_usage" },
        "format": { "chart_type": "bar", "unit": "%", "horizontal": true, "max_rows": 10 }
    }));
    let disk_out =
        collect_local_card_with_cpu_sample(&disk_card, &root, ws.path(), Duration::from_millis(0))
            .unwrap();
    assert_valid_chart_stdout(&disk_out);
    assert!(disk_out.contains(&ws.path().display().to_string()));

    // uptime (number)
    let uptime_card = make_card(json!({
        "id": "uptime-num", "enabled": true, "title": "Uptime", "request": "Host uptime",
        "type": "number", "layout": { "cols": 1, "rows": 1 },
        "source": { "kind": "local", "collector": "uptime" },
        "format": { "caption": "uptime" }
    }));
    let up_out =
        collect_local_card_with_cpu_sample(&uptime_card, &root, ws.path(), Duration::from_millis(0))
            .unwrap();
    assert_eq!(up_out.lines().count(), 2);
    assert!(up_out.contains("1d 1h"), "90061s should format cleanly (got: {up_out})");

    // network_io (bar chart + text)
    let net_card = make_card(json!({
        "id": "net-bar", "enabled": true, "title": "Network", "request": "Net IO",
        "type": "chart", "layout": { "cols": 2, "rows": 2 },
        "source": { "kind": "local", "collector": "network_io" },
        "format": { "chart_type": "bar", "unit": "MB", "decimals": 1 }
    }));
    let net_out =
        collect_local_card_with_cpu_sample(&net_card, &root, ws.path(), Duration::from_millis(0))
            .unwrap();
    assert_valid_chart_stdout(&net_out);
    assert!(net_out.contains("eth0,"));

    // socket_states (bar chart)
    let sock_card = make_card(json!({
        "id": "sock-bar", "enabled": true, "title": "Sockets", "request": "Socket states",
        "type": "chart", "layout": { "cols": 2, "rows": 1 },
        "source": { "kind": "local", "collector": "socket_states" },
        "format": { "chart_type": "bar", "decimals": 0 }
    }));
    let sock_out =
        collect_local_card_with_cpu_sample(&sock_card, &root, ws.path(), Duration::from_millis(0))
            .unwrap();
    assert_valid_chart_stdout(&sock_out);
    assert!(sock_out.contains("ESTABLISHED,2"));
    assert!(sock_out.contains("LISTEN,1"));

    // top_processes (bar chart, sorted descending by RSS)
    let proc_card = make_card(json!({
        "id": "proc-bar", "enabled": true, "title": "Top Procs", "request": "Top RSS",
        "type": "chart", "layout": { "cols": 2, "rows": 2 },
        "source": { "kind": "local", "collector": "top_processes" },
        "format": { "chart_type": "bar", "unit": "MB", "max_rows": 5, "decimals": 1 }
    }));
    let proc_out =
        collect_local_card_with_cpu_sample(&proc_card, &root, ws.path(), Duration::from_millis(0))
            .unwrap();
    assert_valid_chart_stdout(&proc_out);
    let data_lines: Vec<&str> = proc_out.lines().skip(3).collect();
    assert!(
        data_lines[0].starts_with("postgres,"),
        "highest RSS process must appear first: {proc_out}"
    );

    // system_summary (text)
    let sum_card = make_card(json!({
        "id": "sys-sum", "enabled": true, "title": "Summary", "request": "System summary",
        "type": "text", "layout": { "cols": 2, "rows": 1 },
        "source": { "kind": "local", "collector": "system_summary" },
        "format": { "max_lines": 8 }
    }));
    let sum_out =
        collect_local_card_with_cpu_sample(&sum_card, &root, ws.path(), Duration::from_millis(0))
            .unwrap();
    assert!(sum_out.lines().count() <= 8);
    assert!(sum_out.contains("dashbot-host"));
    assert!(sum_out.contains("50.0%"));
}

// ============================================================================
// 3. Error Handling & Real Linux Host Smoke Test (SPEC §7.5, AC-4)
// ============================================================================

#[test]
fn local_collector_returns_single_line_exit_1_error_on_missing_proc_or_invalid_source() {
    let empty_sys = TempDir::new().unwrap();
    let ws = TempDir::new().unwrap();
    let root = SysRoot::new(empty_sys.path());

    // Missing /proc/meminfo
    let mem_card = make_card(json!({
        "id": "mem-fail", "enabled": true, "title": "RAM", "request": "RAM",
        "type": "number", "layout": { "cols": 1, "rows": 1 },
        "source": { "kind": "local", "collector": "memory_usage" }
    }));
    let err =
        collect_local_card_with_cpu_sample(&mem_card, &root, ws.path(), Duration::from_millis(0))
            .expect_err("missing /proc/meminfo must return FormatError");
    assert_eq!(err.exit_code(), RUNTIME_EXIT_CODE);
    assert!(!err.to_string().contains('\n'));

    // Unknown local collector
    let unknown_card = make_card(json!({
        "id": "unknown-col", "enabled": true, "title": "Bad", "request": "Bad",
        "type": "text", "layout": { "cols": 1, "rows": 1 },
        "source": { "kind": "local", "collector": "does_not_exist" }
    }));
    let err_u = collect_local_card_with_cpu_sample(
        &unknown_card,
        &root,
        ws.path(),
        Duration::from_millis(0),
    )
    .expect_err("unknown collector must return FormatError");
    assert_eq!(err_u.exit_code(), RUNTIME_EXIT_CODE);

    // Non-local card passed to local collector
    let prom_card = make_card(json!({
        "id": "prom-card", "enabled": true, "title": "Prom", "request": "Prom",
        "type": "number", "layout": { "cols": 1, "rows": 1 },
        "source": { "kind": "prometheus", "mode": "targets" }
    }));
    let err_p = collect_local_card_with_cpu_sample(
        &prom_card,
        &root,
        ws.path(),
        Duration::from_millis(0),
    )
    .expect_err("prometheus card must fail in local collector");
    assert_eq!(err_p.exit_code(), RUNTIME_EXIT_CODE);
}

#[test]
fn collect_local_card_runs_cleanly_against_real_linux_host() {
    let ws = TempDir::new().unwrap();
    let card = make_card(json!({
        "id": "live-summary", "enabled": true, "title": "Summary", "request": "Live summary",
        "type": "text", "layout": { "cols": 2, "rows": 1 },
        "source": { "kind": "local", "collector": "system_summary" },
        "format": { "max_lines": 8 }
    }));

    let out = collect_local_card(&card, &SysRoot::system(), ws.path())
        .expect("live host system_summary must succeed");
    assert!(!out.trim().is_empty());
    assert!(out.lines().count() <= 8);
}

// ============================================================================
// 4. DB-17: Cgroup v2 Container RAM in `system_summary` (SPEC §10.2)
// ============================================================================

#[test]
fn system_summary_prefers_cgroup_v2_memory_over_proc_meminfo() {
    let sys = TempDir::new().unwrap();
    let ws = TempDir::new().unwrap();
    build_fixture(sys.path(), ws.path());

    // Cgroup v2: 3.00 GiB used of 4.00 GiB max (75.0%), vs /proc/meminfo 7.63/15.26 GB (50.0%)
    write_file(sys.path(), "sys/fs/cgroup/memory.current", "3221225472\n");
    write_file(sys.path(), "sys/fs/cgroup/memory.max", "4294967296\n");

    let root = SysRoot::new(sys.path());
    let card = make_card(json!({
        "id": "container-summary-cgv2",
        "enabled": true,
        "title": "OpenBot Container Summary",
        "request": "Container summary",
        "type": "text",
        "layout": { "cols": 2, "rows": 2 },
        "source": { "kind": "local", "collector": "system_summary" },
        "format": { "max_lines": 10 }
    }));

    let out =
        collect_local_card_with_cpu_sample(&card, &root, ws.path(), Duration::from_millis(0))
            .expect("system_summary with cgroup v2 must succeed");

    assert!(
        out.contains("RAM: 3.00/4.00 GB (75.0% in cgroup v2)"),
        "system_summary must prefer cgroup v2 memory.current/memory.max over /proc/meminfo, got:\n{out}"
    );
    assert!(
        !out.contains("15.26"),
        "system_summary must not emit host /proc/meminfo total when cgroup v2 limit is set, got:\n{out}"
    );
}

#[test]
fn system_summary_falls_back_to_proc_meminfo_when_cgroup_max_is_unlimited_or_invalid() {
    let card = make_card(json!({
        "id": "container-summary-fallback",
        "enabled": true,
        "title": "OpenBot Container Summary",
        "request": "Container summary",
        "type": "text",
        "layout": { "cols": 2, "rows": 2 },
        "source": { "kind": "local", "collector": "system_summary" },
        "format": { "max_lines": 10 }
    }));

    for (case_name, current_val, max_val) in [
        ("unlimited max", Some("1073741824\n"), Some("max\n")),
        ("zero max", Some("1073741824\n"), Some("0\n")),
        ("non-numeric max", Some("1073741824\n"), Some("invalid\n")),
        ("missing memory.current", None, Some("4294967296\n")),
        ("missing memory.max", Some("1073741824\n"), None),
    ] {
        let sys = TempDir::new().unwrap();
        let ws = TempDir::new().unwrap();
        build_fixture(sys.path(), ws.path());

        if let Some(cur) = current_val {
            write_file(sys.path(), "sys/fs/cgroup/memory.current", cur);
        }
        if let Some(max) = max_val {
            write_file(sys.path(), "sys/fs/cgroup/memory.max", max);
        }

        let root = SysRoot::new(sys.path());
        let out = collect_local_card_with_cpu_sample(
            &card,
            &root,
            ws.path(),
            Duration::from_millis(0),
        )
        .unwrap_or_else(|e| panic!("case `{case_name}` should fall back to /proc/meminfo: {e}"));

        assert!(
            out.contains("RAM: 7.63/15.26 GB (50.0% in /proc/meminfo)"),
            "case `{case_name}` must fall back to /proc/meminfo, got:\n{out}"
        );
        // NOTE: the word "inf" is a substring of "/proc/meminfo", so guard only on
        // actual non-finite number tokens.
        for tok in out.split_whitespace().map(|t| t.trim_end_matches(['%', '(', ')', ','])) {
            assert!(
                tok != "NaN" && tok != "-inf" && tok != "inf" && tok != "+inf",
                "case `{case_name}` must not emit a non-finite number, got:\n{out}"
            );
        }
    }
}

#[test]
fn system_summary_uses_cgroup_v2_memory_even_when_proc_meminfo_is_missing() {
    let sys = TempDir::new().unwrap();
    let ws = TempDir::new().unwrap();
    write_file(sys.path(), "sys/fs/cgroup/memory.current", "1073741824\n");
    write_file(sys.path(), "sys/fs/cgroup/memory.max", "4294967296\n");

    let root = SysRoot::new(sys.path());
    let card = make_card(json!({
        "id": "container-summary-cgv2-only",
        "enabled": true,
        "title": "OpenBot Container Summary",
        "request": "Container summary",
        "type": "text",
        "layout": { "cols": 2, "rows": 2 },
        "source": { "kind": "local", "collector": "system_summary" },
        "format": { "max_lines": 10 }
    }));

    let out =
        collect_local_card_with_cpu_sample(&card, &root, ws.path(), Duration::from_millis(0))
            .expect("system_summary with cgroup v2 and no /proc/meminfo must succeed");

    assert!(
        out.contains("RAM: 1.00/4.00 GB (25.0% in cgroup v2)"),
        "expected cgroup v2 RAM line even without /proc/meminfo, got:\n{out}"
    );
}
