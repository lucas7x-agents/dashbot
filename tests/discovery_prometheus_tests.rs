//! STDD QA_RED test suite for DB-05:
//! Local no-auth Prometheus discovery and catalog JSON/Markdown report writer.
//!
//! Spec references: SPEC §3, §5.2, §5.3, AC-2.
//!
//! Expected public API in `src/discovery/mod.rs` (`pub mod prometheus; pub mod report;`):
//!
//! `dashbot::discovery::prometheus`:
//! - `pub struct ScrapeTarget { pub job: String, pub instance: String, pub health: String, pub scrape_pool: String, pub scrape_interval: String, pub last_scrape: String, pub last_scrape_duration: f64, pub last_error: String }`
//! - `pub struct MetricInfo { pub name: String, pub metric_type: String, pub help: String, pub unit: String, pub jobs: Vec<String>, pub series_count: u64 }`
//! - `pub struct JobMetrics { pub job: String, pub metrics: Vec<MetricInfo> }`
//! - `pub struct PrometheusDiscovery { pub status: ProbeStatus, pub url: String, pub error: Option<String>, pub job_mapping: String, pub targets: Vec<ScrapeTarget>, pub jobs: Vec<JobMetrics>, pub metrics: Vec<MetricInfo> }`
//! - `pub fn discover_prometheus(prometheus_url: &str, timeout_seconds: u64) -> Result<PrometheusDiscovery, ConfigError>`
//!   - Validates `prometheus_url` via `crate::config::validate_prometheus_url` (returns `Err(ConfigError)` with exit code 2 for credentialed or non-`http://` URLs without making network calls).
//!   - Never sends an `Authorization` header.
//!   - When Prometheus is unreachable, returns `Ok(PrometheusDiscovery { status: ProbeStatus::Error, error: Some(...), .. })` instead of aborting.
//!   - When grouping query fails, falls back to grouping `/api/v1/label/__name__/values` by metric prefix (token before first `_`) and sets `job_mapping = "fallback_prefix"`.
//!
//! `dashbot::discovery::report`:
//! - `pub struct DiscoverySnapshot { pub discovered_at_utc: String, pub local: LocalDiscovery, pub prometheus: PrometheusDiscovery, pub errors: Vec<String> }`
//!   - `DiscoverySnapshot::new(local: LocalDiscovery, prometheus: PrometheusDiscovery) -> Self`
//! - `pub fn render_discovery_markdown(snapshot: &DiscoverySnapshot) -> String`
//! - `pub fn write_discovery_reports(catalog_dir: &Path, snapshot: &DiscoverySnapshot) -> Result<(PathBuf, PathBuf), std::io::Error>`
//!   - Writes `<catalog_dir>/discovered.json` and `<catalog_dir>/DISCOVERY.md` and returns `(json_path, md_path)`.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use dashbot::config::CONFIG_EXIT_CODE;
use dashbot::discovery::local::{discover_local_with_cpu_sample, ProbeStatus, SysRoot};
use dashbot::discovery::prometheus::discover_prometheus;
use dashbot::discovery::report::{write_discovery_reports, DiscoverySnapshot};
use serde_json::Value;
use tempfile::TempDir;

struct MockServerHandle {
    url: String,
    seen_auth_header: Arc<Mutex<bool>>,
    _join: thread::JoinHandle<()>,
}

/// Starts a deterministic local HTTP/1.1 mock Prometheus server handling `expected_requests`.
fn start_mock_prometheus(expected_requests: usize, fail_grouping_query: bool) -> MockServerHandle {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock prometheus");
    let addr = listener.local_addr().unwrap();
    let seen_auth = Arc::new(Mutex::new(false));
    let seen_auth_clone = Arc::clone(&seen_auth);

    let join = thread::spawn(move || {
        for _ in 0..expected_requests {
            let Ok((mut stream, _)) = listener.accept() else {
                break;
            };
            let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
            let mut buf = [0_u8; 4096];
            let n = stream.read(&mut buf).unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]);

            if req
                .lines()
                .any(|l| l.to_ascii_lowercase().starts_with("authorization:"))
            {
                *seen_auth_clone.lock().unwrap() = true;
            }

            let path = req
                .lines()
                .next()
                .and_then(|l| l.split_whitespace().nth(1))
                .unwrap_or("/");

            let (status, body) = if path.starts_with("/api/v1/targets") {
                (
                    "200 OK",
                    r#"{
                        "status": "success",
                        "data": {
                            "activeTargets": [
                                {
                                    "labels": { "job": "node_exporter", "instance": "node:9100" },
                                    "scrapePool": "node_exporter",
                                    "scrapeInterval": "15s",
                                    "health": "up",
                                    "lastScrape": "2026-12-23T09:00:00Z",
                                    "lastScrapeDuration": 0.012,
                                    "lastError": ""
                                },
                                {
                                    "labels": { "job": "redis_exporter", "instance": "redis:9121" },
                                    "scrapePool": "redis_exporter",
                                    "scrapeInterval": "30s",
                                    "health": "down",
                                    "lastScrape": "2026-12-23T09:00:00Z",
                                    "lastScrapeDuration": 0.005,
                                    "lastError": "connection refused"
                                }
                            ]
                        }
                    }"#,
                )
            } else if path.starts_with("/api/v1/label/__name__/values") {
                (
                    "200 OK",
                    r#"{
                        "status": "success",
                        "data": [
                            "node_cpu_seconds_total",
                            "node_memory_MemAvailable_bytes",
                            "redis_connected_clients",
                            "up"
                        ]
                    }"#,
                )
            } else if path.starts_with("/api/v1/metadata") {
                (
                    "200 OK",
                    r#"{
                        "status": "success",
                        "data": {
                            "node_cpu_seconds_total": [{ "type": "counter", "help": "Seconds the CPUs spent in each mode.", "unit": "seconds" }],
                            "node_memory_MemAvailable_bytes": [{ "type": "gauge", "help": "Available memory in bytes.", "unit": "bytes" }],
                            "redis_connected_clients": [{ "type": "gauge", "help": "Connected Redis clients.", "unit": "" }]
                        }
                    }"#,
                )
            } else if path.starts_with("/api/v1/query") {
                if fail_grouping_query {
                    (
                        "500 Internal Server Error",
                        r#"{"status":"error","errorType":"timeout","error":"query timed out"}"#,
                    )
                } else {
                    (
                        "200 OK",
                        r#"{
                            "status": "success",
                            "data": {
                                "resultType": "vector",
                                "result": [
                                    { "metric": { "job": "node_exporter", "__name__": "node_cpu_seconds_total" }, "value": [1700000000, "16"] },
                                    { "metric": { "job": "node_exporter", "__name__": "node_memory_MemAvailable_bytes" }, "value": [1700000000, "1"] },
                                    { "metric": { "job": "redis_exporter", "__name__": "redis_connected_clients" }, "value": [1700000000, "1"] },
                                    { "metric": { "job": "node_exporter", "__name__": "up" }, "value": [1700000000, "1"] }
                                ]
                            }
                        }"#,
                    )
                }
            } else {
                ("404 Not Found", r#"{"status":"error","error":"not found"}"#)
            };

            let resp = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(resp.as_bytes());
        }
    });

    MockServerHandle {
        url: format!("http://{addr}"),
        seen_auth_header: seen_auth,
        _join: join,
    }
}

// ============================================================================
// 1. URL Guardrail Rejection Before Any Network Call (SPEC §5.2, AC-2)
// ============================================================================

#[test]
fn discover_prometheus_rejects_credentialed_and_non_http_urls_with_exit_code_2() {
    for bad in [
        "https://prometheus:9090",
        "http://user:pass@prometheus:9090",
        "http://admin@127.0.0.1:9090",
        "ftp://prometheus:9090",
    ] {
        let err = discover_prometheus(bad, 2)
            .expect_err(&format!("invalid prometheus url `{bad}` must fail"));
        assert_eq!(err.exit_code(), CONFIG_EXIT_CODE);
    }
}

// ============================================================================
// 2. Full Mock Prometheus Discovery: Targets, Metrics, Metadata, Job Mapping
// ============================================================================

#[test]
fn discover_prometheus_catalogs_targets_metadata_and_job_mapping_without_auth() {
    let server = start_mock_prometheus(4, false);
    let prom = discover_prometheus(&server.url, 3).expect("valid local http URL must return Ok");

    assert!(!*server.seen_auth_header.lock().unwrap(), "must never send Authorization header");
    assert_eq!(prom.status, ProbeStatus::Ok);
    assert!(prom.error.is_none());
    assert_eq!(prom.job_mapping, "query");

    // Targets
    assert_eq!(prom.targets.len(), 2);
    let node_t = prom.targets.iter().find(|t| t.job == "node_exporter").unwrap();
    assert_eq!(node_t.instance, "node:9100");
    assert_eq!(node_t.health, "up");
    assert_eq!(node_t.scrape_interval, "15s");

    let redis_t = prom.targets.iter().find(|t| t.job == "redis_exporter").unwrap();
    assert_eq!(redis_t.health, "down");
    assert_eq!(redis_t.last_error, "connection refused");

    // Sorted metric list with attached metadata and series counts
    assert_eq!(prom.metrics.len(), 4);
    let cpu_m = prom
        .metrics
        .iter()
        .find(|m| m.name == "node_cpu_seconds_total")
        .unwrap();
    assert_eq!(cpu_m.metric_type, "counter");
    assert!(cpu_m.help.contains("Seconds the CPUs spent"));
    assert_eq!(cpu_m.unit, "seconds");
    assert_eq!(cpu_m.series_count, 16);
    assert!(cpu_m.jobs.contains(&"node_exporter".to_string()));

    // Missing metadata defaults cleanly to "unknown"
    let up_m = prom.metrics.iter().find(|m| m.name == "up").unwrap();
    assert_eq!(up_m.metric_type, "unknown");

    // Grouped by job
    let node_job = prom.jobs.iter().find(|j| j.job == "node_exporter").unwrap();
    assert!(node_job.metrics.iter().any(|m| m.name == "node_cpu_seconds_total"));
    assert!(node_job.metrics.iter().any(|m| m.name == "node_memory_MemAvailable_bytes"));

    let redis_job = prom.jobs.iter().find(|j| j.job == "redis_exporter").unwrap();
    assert!(redis_job.metrics.iter().any(|m| m.name == "redis_connected_clients"));
}

// ============================================================================
// 3. Fallback Prefix Grouping When Grouping Query Fails (SPEC §5.2, AC-2)
// ============================================================================

#[test]
fn discover_prometheus_falls_back_to_prefix_grouping_when_query_fails() {
    let server = start_mock_prometheus(4, true);
    let prom = discover_prometheus(&server.url, 3).expect("fallback must still succeed");

    assert_eq!(prom.status, ProbeStatus::Ok);
    assert_eq!(prom.job_mapping, "fallback_prefix");
    assert!(prom.jobs.iter().any(|j| j.job == "node"));
    assert!(prom.jobs.iter().any(|j| j.job == "redis"));
}

// ============================================================================
// 4. Unreachable Prometheus Records Clean Error Without Aborting (AC-2)
// ============================================================================

#[test]
fn discover_prometheus_records_error_when_unreachable_without_aborting_local() {
    // Bind and immediately drop a port so connection is refused cleanly
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let closed_addr = listener.local_addr().unwrap();
    drop(listener);

    let url = format!("http://{closed_addr}");
    let prom = discover_prometheus(&url, 2).expect("unreachable server must return Ok with error status");

    assert_eq!(prom.status, ProbeStatus::Error);
    assert!(prom.error.as_deref().is_some_and(|e| !e.trim().is_empty()));
    assert!(prom.targets.is_empty());
    assert!(prom.metrics.is_empty());
}

// ============================================================================
// 5. Catalog JSON & Markdown Report Writer (SPEC §5.3, AC-2)
// ============================================================================

#[test]
fn write_discovery_reports_generates_valid_discovered_json_and_discovery_md() {
    let server = start_mock_prometheus(4, false);
    let prom = discover_prometheus(&server.url, 3).unwrap();

    let ws_tmp = TempDir::new().unwrap();
    let local = discover_local_with_cpu_sample(
        &SysRoot::system(),
        ws_tmp.path(),
        Duration::from_millis(0),
    );
    let snapshot = DiscoverySnapshot::new(local, prom);

    let catalog_tmp = TempDir::new().unwrap();
    let (json_path, md_path) =
        write_discovery_reports(catalog_tmp.path(), &snapshot).expect("report write must succeed");

    assert_eq!(json_path, catalog_tmp.path().join("discovered.json"));
    assert_eq!(md_path, catalog_tmp.path().join("DISCOVERY.md"));
    assert!(json_path.is_file());
    assert!(md_path.is_file());

    // Verify discovered.json structure per SPEC §5.3
    let raw_json = std::fs::read_to_string(&json_path).unwrap();
    let parsed: Value = serde_json::from_str(&raw_json).expect("discovered.json must be valid JSON");
    assert!(parsed["discovered_at_utc"].as_str().is_some_and(|s| !s.is_empty()));
    assert!(parsed["local"].is_object());
    assert!(parsed["prometheus"]["targets"].is_array());
    assert!(parsed["prometheus"]["jobs"].is_array());
    assert!(parsed["prometheus"]["metrics"].is_array());
    assert!(parsed["errors"].is_array());

    // Verify DISCOVERY.md contains summary, local table, targets table, and grouped job sections
    let md = std::fs::read_to_string(&md_path).unwrap();
    assert!(md.contains("node_exporter"));
    assert!(md.contains("redis_exporter"));
    assert!(md.contains("node:9100"));
    assert!(md.contains("connection refused"));
    assert!(md.contains("node_cpu_seconds_total"));
    assert!(md.contains("counter"));
    assert!(md.contains("Local"));
}
