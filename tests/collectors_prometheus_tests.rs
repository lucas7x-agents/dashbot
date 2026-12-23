//! STDD QA_RED test suite for DB-07:
//! Built-in Prometheus collectors for `targets`, `instant`, and `range` PromQL modes.
//!
//! Spec references: SPEC §3, §7.2, §7.4, §7.5, AC-4.
//!
//! Expected public API in `src/collectors/mod.rs` (`pub mod prometheus;`) and
//! `src/collectors/prometheus.rs` (accessible via `dashbot::collectors::prometheus`):
//! - `pub fn compute_range_step(window_seconds: u64, points: usize) -> u64`
//!   - Computes `max(15, window_seconds / (points.clamp(2, 20) - 1))`.
//! - `pub fn collect_prometheus_card(card: &CardDefinition, prometheus_url: &str, timeout_seconds: u64) -> Result<String, FormatError>`
//!   - Validates `prometheus_url` via `validate_prometheus_url` (no-auth plain `http://` only); never sends `Authorization`.
//!   - Supports `PrometheusMode::Targets` (`number` as `<up>/<total>`, `text`, `bar`/`pie` chart),
//!     `PrometheusMode::Instant` (`number`, `gauge`, sorted-descending `bar`/`pie`/`text` with `label_key` and `top_k`),
//!     and `PrometheusMode::Range` (`line`/`area` chart over `[now - window_seconds, now]` with `step = compute_range_step(...)`, `<= 8` series, `<= 20` rows).
//!   - Returns `Err(FormatError)` (single-line, `exit_code() == 1`, never panics) on unreachable server,
//!     PromQL error, empty series, non-finite values, invalid URL, or non-Prometheus card source.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use dashbot::collectors::formatters::RUNTIME_EXIT_CODE;
use dashbot::collectors::prometheus::{collect_prometheus_card, compute_range_step};
use dashbot::manifest::schema::{CardDefinition, CardManifest};
use serde_json::{json, Value};

fn make_card(card_json: Value) -> CardDefinition {
    let manifest_json = json!({
        "schema_version": 1,
        "cards": [card_json]
    });
    let m = CardManifest::parse_str(&manifest_json.to_string()).unwrap();
    m.cards.into_iter().next().unwrap()
}

struct MockProm {
    url: String,
    seen_auth: Arc<Mutex<bool>>,
    last_path: Arc<Mutex<String>>,
    _join: thread::JoinHandle<()>,
}

fn start_mock_server(responses: Vec<(&'static str, &'static str)>) -> MockProm {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let seen_auth = Arc::new(Mutex::new(false));
    let seen_auth_c = Arc::clone(&seen_auth);
    let last_path = Arc::new(Mutex::new(String::new()));
    let last_path_c = Arc::clone(&last_path);

    let join = thread::spawn(move || {
        for (status, body) in responses {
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
                *seen_auth_c.lock().unwrap() = true;
            }
            if let Some(p) = req.lines().next().and_then(|l| l.split_whitespace().nth(1)) {
                *last_path_c.lock().unwrap() = p.to_string();
            }
            let resp = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(resp.as_bytes());
        }
    });

    MockProm {
        url: format!("http://{addr}"),
        seen_auth,
        last_path,
        _join: join,
    }
}

// ============================================================================
// 1. Range Step Computation (SPEC §6.1, §7.4)
// ============================================================================

#[test]
fn compute_range_step_enforces_15s_floor_and_concise_summary_points() {
    assert_eq!(compute_range_step(60, 12), 15);
    assert_eq!(compute_range_step(3600, 13), 300);
    assert_eq!(compute_range_step(3600, 12), 327);
    // Clamps points < 2 cleanly without divide-by-zero
    assert!(compute_range_step(600, 1) >= 15);
}

// ============================================================================
// 2. Targets Mode (number, text, bar chart) (SPEC §7.4, AC-4)
// ============================================================================

#[test]
fn targets_mode_formats_number_text_and_bar_without_auth() {
    let targets_body = r#"{
        "status": "success",
        "data": {
            "activeTargets": [
                { "labels": { "job": "node", "instance": "n1:9100" }, "health": "up", "lastScrapeDuration": 0.01 },
                { "labels": { "job": "prometheus", "instance": "p1:9090" }, "health": "up", "lastScrapeDuration": 0.02 },
                { "labels": { "job": "redis", "instance": "r1:9121" }, "health": "down", "lastScrapeDuration": 0.00 }
            ]
        }
    }"#;
    let mock = start_mock_server(vec![
        ("200 OK", targets_body),
        ("200 OK", targets_body),
        ("200 OK", targets_body),
    ]);

    // Number: 2/3 + caption
    let num_card = make_card(json!({
        "id": "prom-t-num", "enabled": true, "title": "Targets", "request": "Targets up",
        "type": "number", "layout": { "cols": 1, "rows": 1 },
        "source": { "kind": "prometheus", "mode": "targets" },
        "format": { "caption": "targets healthy" }
    }));
    let num_out = collect_prometheus_card(&num_card, &mock.url, 3).unwrap();
    assert_eq!(num_out, "2/3\ntargets healthy");

    // Text: per-job health list
    let text_card = make_card(json!({
        "id": "prom-t-text", "enabled": true, "title": "Target Health", "request": "Per-job health",
        "type": "text", "layout": { "cols": 2, "rows": 1 },
        "source": { "kind": "prometheus", "mode": "targets" },
        "format": { "max_lines": 10 }
    }));
    let text_out = collect_prometheus_card(&text_card, &mock.url, 3).unwrap();
    assert!(text_out.contains("node"));
    assert!(text_out.contains("redis"));
    assert!(text_out.lines().count() <= 10);

    // Bar chart: up vs down
    let bar_card = make_card(json!({
        "id": "prom-t-bar", "enabled": true, "title": "Targets", "request": "Targets chart",
        "type": "chart", "layout": { "cols": 2, "rows": 1 },
        "source": { "kind": "prometheus", "mode": "targets" },
        "format": { "chart_type": "bar", "decimals": 0 }
    }));
    let bar_out = collect_prometheus_card(&bar_card, &mock.url, 3).unwrap();
    assert!(!bar_out.contains("```"));
    assert!(bar_out.starts_with("type: bar\n"));
    assert!(bar_out.contains("up,2"));
    assert!(bar_out.contains("down,1"));
    assert!(!*mock.seen_auth.lock().unwrap());
}

// ============================================================================
// 3. Instant Mode (number, gauge, sorted descending bar with top_k) (SPEC §7.4)
// ============================================================================

#[test]
fn instant_mode_formats_single_number_gauge_and_top_k_sorted_bar() {
    let single_vec = r#"{
        "status": "success",
        "data": {
            "resultType": "vector",
            "result": [
                { "metric": { "job": "node" }, "value": [1700000000, "42.76"] }
            ]
        }
    }"#;
    let multi_vec = r#"{
        "status": "success",
        "data": {
            "resultType": "vector",
            "result": [
                { "metric": { "job": "redis" }, "value": [1700000000, "15.0"] },
                { "metric": { "job": "postgres" }, "value": [1700000000, "82.5"] },
                { "metric": { "job": "traefik" }, "value": [1700000000, "44.0"] }
            ]
        }
    }"#;

    let mock = start_mock_server(vec![
        ("200 OK", single_vec),
        ("200 OK", single_vec),
        ("200 OK", multi_vec),
    ]);

    // Number
    let num_card = make_card(json!({
        "id": "prom-i-num", "enabled": true, "title": "CPU", "request": "CPU %",
        "type": "number", "layout": { "cols": 1, "rows": 1 },
        "source": { "kind": "prometheus", "mode": "instant", "query": "avg(cpu)" },
        "format": { "unit": "%", "decimals": 1, "caption": "cluster avg" }
    }));
    assert_eq!(
        collect_prometheus_card(&num_card, &mock.url, 3).unwrap(),
        "42.8%\ncluster avg"
    );

    // Gauge
    let gauge_card = make_card(json!({
        "id": "prom-i-gauge", "enabled": true, "title": "CPU", "request": "CPU gauge",
        "type": "chart", "layout": { "cols": 1, "rows": 1 },
        "source": { "kind": "prometheus", "mode": "instant", "query": "avg(cpu)" },
        "format": { "chart_type": "gauge", "unit": "%", "gauge_max": 100.0, "decimals": 1 }
    }));
    let gauge_out = collect_prometheus_card(&gauge_card, &mock.url, 3).unwrap();
    assert_eq!(gauge_out, "type: gauge\nunit: %\nvalue,max\n42.8,100.0");

    // Multi-series bar sorted descending, capped by top_k = 2
    let bar_card = make_card(json!({
        "id": "prom-i-bar", "enabled": true, "title": "Top Jobs", "request": "Top 2 jobs",
        "type": "chart", "layout": { "cols": 2, "rows": 2 },
        "source": {
            "kind": "prometheus",
            "mode": "instant",
            "query": "sum by (job) (mem)",
            "label_key": "job",
            "top_k": 2
        },
        "format": { "chart_type": "bar", "unit": "%", "decimals": 1 }
    }));
    let bar_out = collect_prometheus_card(&bar_card, &mock.url, 3).unwrap();
    assert!(!bar_out.contains("```"));
    let lines: Vec<&str> = bar_out.lines().collect();
    // type: bar, unit: %, header, row1 (postgres), row2 (traefik)
    assert_eq!(lines.len(), 5, "top_k=2 must cap to 2 data rows: {bar_out}");
    assert_eq!(lines[3], "postgres,82.5");
    assert_eq!(lines[4], "traefik,44.0");
}

// ============================================================================
// 4. Range Mode (line / area chart with query_range step) (SPEC §7.4, AC-4)
// ============================================================================

#[test]
fn range_mode_formats_concise_line_chart_and_sends_step_params() {
    let range_body = r#"{
        "status": "success",
        "data": {
            "resultType": "matrix",
            "result": [
                {
                    "metric": { "job": "node" },
                    "values": [
                        [1700000000, "10.5"],
                        [1700000300, "20.0"],
                        [1700000600, "15.25"]
                    ]
                },
                {
                    "metric": { "job": "redis" },
                    "values": [
                        [1700000000, "5.0"],
                        [1700000300, "7.5"],
                        [1700000600, "6.0"]
                    ]
                }
            ]
        }
    }"#;
    let mock = start_mock_server(vec![("200 OK", range_body)]);

    let range_card = make_card(json!({
        "id": "prom-r-line", "enabled": true, "title": "CPU Trend", "request": "1h trend",
        "type": "chart", "layout": { "cols": 2, "rows": 2 },
        "source": {
            "kind": "prometheus",
            "mode": "range",
            "query": "rate(cpu[5m])",
            "window_seconds": 3600,
            "points": 12,
            "label_key": "job"
        },
        "format": { "chart_type": "line", "unit": "%", "max_rows": 12, "max_series": 8, "decimals": 1 }
    }));

    let out = collect_prometheus_card(&range_card, &mock.url, 3).unwrap();
    assert!(!out.contains("```"));
    assert!(out.starts_with("type: line\nunit: %\n"));
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines[2], "time,node,redis");
    // 3 timestamps -> 3 data rows
    assert_eq!(lines.len(), 6);
    assert!(lines[3].ends_with(",10.5,5.0"));
    assert!(lines[4].ends_with(",20.0,7.5"));
    assert!(lines[5].ends_with(",15.3,6.0"));

    // Confirm query_range endpoint received start, end, and step query parameters
    let path = mock.last_path.lock().unwrap().clone();
    assert!(path.starts_with("/api/v1/query_range?"), "got path: {path}");
    assert!(path.contains("start=") && path.contains("end=") && path.contains("step="));
}

// ============================================================================
// 5. Error Handling (PromQL error, empty, NaN, unreachable, bad URL) (SPEC §7.5)
// ============================================================================

#[test]
fn prometheus_collector_returns_single_line_exit_1_error_on_failures() {
    let promql_err = r#"{"status":"error","errorType":"bad_data","error":"parse error at char 1"}"#;
    let empty_vec = r#"{"status":"success","data":{"resultType":"vector","result":[]}}"#;
    let nan_vec = r#"{"status":"success","data":{"resultType":"vector","result":[{"metric":{"job":"x"},"value":[1700000000,"NaN"]}]}}"#;

    let mock = start_mock_server(vec![
        ("400 Bad Request", promql_err),
        ("200 OK", empty_vec),
        ("200 OK", nan_vec),
    ]);

    let card = make_card(json!({
        "id": "prom-err", "enabled": true, "title": "Err", "request": "Err",
        "type": "number", "layout": { "cols": 1, "rows": 1 },
        "source": { "kind": "prometheus", "mode": "instant", "query": "up" }
    }));

    for label in ["promql error", "empty vector", "NaN value"] {
        let err = collect_prometheus_card(&card, &mock.url, 3)
            .expect_err(&format!("{label} must return Err(FormatError)"));
        assert_eq!(err.exit_code(), RUNTIME_EXIT_CODE);
        assert!(!err.to_string().contains('\n'));
    }

    // Credentialed / non-HTTP URL rejected without network call
    let err_url = collect_prometheus_card(&card, "http://user:pass@127.0.0.1:9090", 2)
        .expect_err("credentialed URL must be rejected");
    assert!(!err_url.to_string().contains('\n'));

    // Unreachable server
    let closed = TcpListener::bind("127.0.0.1:0").unwrap();
    let closed_addr = closed.local_addr().unwrap();
    drop(closed);
    let err_conn = collect_prometheus_card(&card, &format!("http://{closed_addr}"), 2)
        .expect_err("unreachable prometheus must return Err");
    assert_eq!(err_conn.exit_code(), RUNTIME_EXIT_CODE);

    // Non-Prometheus card rejected
    let local_card = make_card(json!({
        "id": "local-c", "enabled": true, "title": "Local", "request": "Local",
        "type": "number", "layout": { "cols": 1, "rows": 1 },
        "source": { "kind": "local", "collector": "uptime" }
    }));
    let err_src = collect_prometheus_card(&local_card, "http://127.0.0.1:9090", 2)
        .expect_err("local card must fail in prometheus collector");
    assert_eq!(err_src.exit_code(), RUNTIME_EXIT_CODE);
}
