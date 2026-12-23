use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};
use std::thread;
use std::time::Duration;

use serde_json::{json, Value};
use tempfile::TempDir;

fn dashbot_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_dashbot"))
}

fn run_dashbot(args: &[&str], envs: &[(&str, &str)]) -> Output {
    let mut cmd = Command::new(dashbot_bin());
    cmd.args(args)
        .env_remove("PROMETHEUS_URL")
        .env_remove("DASHBOT_CONFIG")
        .env_remove("DASHBOT_ROOT");
    for (k, v) in envs {
        cmd.env(k, v);
    }
    cmd.output().expect("failed to execute dashbot binary")
}

fn assert_single_line_stderr(output: &Output) {
    let stderr = String::from_utf8_lossy(&output.stderr);
    let trimmed = stderr.trim();
    assert!(
        !trimmed.is_empty(),
        "expected non-empty stderr on error, got empty stderr"
    );
    assert!(
        !trimmed.contains("panicked at") && !trimmed.contains("RUST_BACKTRACE"),
        "CLI must never panic; stderr was: {trimmed}"
    );
    assert_eq!(
        trimmed.lines().count(),
        1,
        "expected single-line diagnostic on stderr, got:\n{trimmed}"
    );
}

fn closed_local_url() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral port");
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    format!("http://127.0.0.1:{port}")
}

struct MockPromServer {
    base_url: String,
    saw_auth_header: Arc<AtomicBool>,
    requests: Arc<Mutex<Vec<String>>>,
    stop: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}

impl MockPromServer {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock prometheus");
        listener
            .set_nonblocking(true)
            .expect("set_nonblocking on mock prometheus");
        let port = listener.local_addr().unwrap().port();
        let base_url = format!("http://127.0.0.1:{port}");
        let saw_auth_header = Arc::new(AtomicBool::new(false));
        let requests = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));

        let auth_clone = Arc::clone(&saw_auth_header);
        let reqs_clone = Arc::clone(&requests);
        let stop_clone = Arc::clone(&stop);

        let handle = thread::spawn(move || {
            while !stop_clone.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        handle_mock_prom_conn(stream, &auth_clone, &reqs_clone);
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });

        Self {
            base_url,
            saw_auth_header,
            requests,
            stop,
            handle: Some(handle),
        }
    }
}

impl Drop for MockPromServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn handle_mock_prom_conn(
    mut stream: TcpStream,
    saw_auth: &AtomicBool,
    requests: &Mutex<Vec<String>>,
) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let mut buf = [0u8; 4096];
    let n = match stream.read(&mut buf) {
        Ok(n) if n > 0 => n,
        _ => return,
    };
    let req_text = String::from_utf8_lossy(&buf[..n]);
    for line in req_text.lines() {
        if line.to_ascii_lowercase().starts_with("authorization:") {
            saw_auth.store(true, Ordering::Relaxed);
        }
    }
    let path = req_text
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .unwrap_or("/")
        .to_string();
    requests.lock().unwrap().push(path.clone());

    let body = if path.starts_with("/api/v1/targets") {
        json!({
            "status": "success",
            "data": {
                "activeTargets": [
                    {
                        "labels": { "job": "prometheus", "instance": "localhost:9090" },
                        "scrapePool": "prometheus",
                        "scrapeInterval": "15s",
                        "health": "up",
                        "lastScrape": "2026-12-23T06:00:00Z",
                        "lastScrapeDuration": 0.012,
                        "lastError": ""
                    }
                ]
            }
        })
        .to_string()
    } else if path.starts_with("/api/v1/label/__name__/values") {
        json!({
            "status": "success",
            "data": ["up", "process_cpu_seconds_total"]
        })
        .to_string()
    } else if path.starts_with("/api/v1/metadata") {
        json!({
            "status": "success",
            "data": {
                "up": [{ "type": "gauge", "help": "Target up status", "unit": "" }],
                "process_cpu_seconds_total": [{ "type": "counter", "help": "CPU seconds", "unit": "seconds" }]
            }
        })
        .to_string()
    } else if path.starts_with("/api/v1/query?") && path.contains("count") {
        json!({
            "status": "success",
            "data": {
                "resultType": "vector",
                "result": [
                    { "metric": { "job": "prometheus", "__name__": "up" }, "value": [1700000000.0, "1"] },
                    { "metric": { "job": "prometheus", "__name__": "process_cpu_seconds_total" }, "value": [1700000000.0, "1"] }
                ]
            }
        })
        .to_string()
    } else if path.starts_with("/api/v1/query?") {
        json!({
            "status": "success",
            "data": {
                "resultType": "vector",
                "result": [
                    { "metric": { "job": "prometheus" }, "value": [1700000000.0, "42.5"] }
                ]
            }
        })
        .to_string()
    } else {
        json!({ "status": "error", "error": "unexpected mock path" }).to_string()
    };

    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body.len(),
        body
    );
    let _ = stream.write_all(response.as_bytes());
    let _ = stream.flush();
}

fn write_manifest(root: &Path, value: &Value) {
    let manifest_dir = root.join("manifest");
    fs::create_dir_all(&manifest_dir).unwrap();
    fs::write(
        manifest_dir.join("cards.json"),
        serde_json::to_string_pretty(value).unwrap(),
    )
    .unwrap();
}

fn sample_manifest() -> Value {
    json!({
        "schema_version": 1,
        "defaults": {
            "refresh_seconds": 60,
            "max_chart_rows": 15
        },
        "cards": [
            {
                "id": "local-summary",
                "enabled": true,
                "title": "System Summary",
                "request": "Show host uptime, load, and memory overview",
                "type": "text",
                "layout": { "cols": 2, "rows": 1 },
                "source": {
                    "kind": "local",
                    "collector": "system_summary"
                },
                "format": {
                    "max_lines": 8
                }
            },
            {
                "id": "local-disk",
                "enabled": true,
                "title": "Disk Usage",
                "request": "Show disk usage across mounts",
                "type": "chart",
                "layout": { "cols": 2, "rows": 2 },
                "refresh": { "enabled": true, "every_seconds": 120 },
                "source": {
                    "kind": "local",
                    "collector": "disk_usage"
                },
                "format": {
                    "chart_type": "bar",
                    "unit": "%",
                    "horizontal": true,
                    "max_rows": 10,
                    "decimals": 1
                }
            },
            {
                "id": "prom-targets",
                "enabled": true,
                "title": "Prometheus Targets",
                "request": "How many Prometheus targets are up?",
                "type": "number",
                "layout": { "cols": 1, "rows": 1 },
                "refresh": { "enabled": true, "every_seconds": 60 },
                "source": {
                    "kind": "prometheus",
                    "mode": "targets"
                },
                "format": {
                    "caption": "targets healthy"
                }
            },
            {
                "id": "prom-instant",
                "enabled": false,
                "title": "Instant Value",
                "request": "Show instant PromQL metric",
                "type": "number",
                "layout": { "cols": 1, "rows": 1 },
                "source": {
                    "kind": "prometheus",
                    "mode": "instant",
                    "query": "sum(up)"
                },
                "format": {
                    "decimals": 1
                }
            }
        ]
    })
}

#[test]
fn cli_discover_writes_catalog_with_mock_prometheus_and_handles_unreachable() {
    let mock = MockPromServer::start();
    let tmp = TempDir::new().unwrap();
    let root_str = tmp.path().to_str().unwrap();

    let out = run_dashbot(
        &["--root", root_str, "--prometheus-url", &mock.base_url, "discover"],
        &[],
    );
    assert_eq!(
        out.status.code(),
        Some(0),
        "discover failed: stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        !mock.saw_auth_header.load(Ordering::Relaxed),
        "discover must never send Authorization headers"
    );
    assert!(
        !mock.requests.lock().unwrap().is_empty(),
        "discover must query mock Prometheus endpoints"
    );

    let json_path = tmp.path().join("catalog/discovered.json");
    let md_path = tmp.path().join("catalog/DISCOVERY.md");
    assert!(json_path.exists(), "catalog/discovered.json must be created");
    assert!(md_path.exists(), "catalog/DISCOVERY.md must be created");

    let snapshot: Value = serde_json::from_str(&fs::read_to_string(&json_path).unwrap()).unwrap();
    assert_eq!(snapshot["prometheus"]["status"], "ok");
    assert_eq!(snapshot["prometheus"]["targets"].as_array().unwrap().len(), 1);
    assert!(
        !snapshot["prometheus"]["metrics"]
            .as_array()
            .unwrap()
            .is_empty()
    );

    let md = fs::read_to_string(&md_path).unwrap();
    assert!(md.contains("Prometheus Scrape Targets"));
    assert!(md.contains("Local System Metrics"));

    // Unreachable Prometheus must still succeed and write both catalog files
    let tmp_unreach = TempDir::new().unwrap();
    let unreach_root = tmp_unreach.path().to_str().unwrap();
    let closed_url = closed_local_url();
    let out_unreach = run_dashbot(
        &[
            "--root",
            unreach_root,
            "--prometheus-url",
            &closed_url,
            "discover",
        ],
        &[],
    );
    assert_eq!(
        out_unreach.status.code(),
        Some(0),
        "discover must not abort on unreachable Prometheus; stderr={}",
        String::from_utf8_lossy(&out_unreach.stderr)
    );
    let snap_unreach: Value = serde_json::from_str(
        &fs::read_to_string(tmp_unreach.path().join("catalog/discovered.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(snap_unreach["prometheus"]["status"], "error");
    assert!(tmp_unreach.path().join("catalog/DISCOVERY.md").exists());
}

#[test]
fn cli_config_url_guardrail_and_missing_config_exit_code_2() {
    let tmp = TempDir::new().unwrap();
    let root_str = tmp.path().to_str().unwrap();

    // Non-http scheme rejected with exit code 2
    let out_https = run_dashbot(
        &[
            "--root",
            root_str,
            "--prometheus-url",
            "https://prometheus:9090",
            "discover",
        ],
        &[],
    );
    assert_eq!(out_https.status.code(), Some(2));
    assert_single_line_stderr(&out_https);

    // Embedded credentials rejected with exit code 2
    let out_cred = run_dashbot(
        &[
            "--root",
            root_str,
            "--prometheus-url",
            "http://admin:secret@prometheus:9090",
            "discover",
        ],
        &[],
    );
    assert_eq!(out_cred.status.code(), Some(2));
    assert_single_line_stderr(&out_cred);

    // Explicit missing config file rejected with exit code 2
    let missing_cfg = tmp.path().join("does-not-exist.json");
    let out_missing = run_dashbot(
        &[
            "--root",
            root_str,
            "--config",
            missing_cfg.to_str().unwrap(),
            "validate",
        ],
        &[],
    );
    assert_eq!(out_missing.status.code(), Some(2));
    assert_single_line_stderr(&out_missing);
}

#[test]
fn cli_validate_passes_valid_manifest_and_rejects_invalid_with_exit_2() {
    let tmp = TempDir::new().unwrap();
    let root_str = tmp.path().to_str().unwrap();
    write_manifest(tmp.path(), &sample_manifest());

    let out_ok = run_dashbot(&["--root", root_str, "validate"], &[]);
    assert_eq!(
        out_ok.status.code(),
        Some(0),
        "valid manifest should pass validate; stderr={}",
        String::from_utf8_lossy(&out_ok.stderr)
    );

    // Invalid manifest (cols > 4 and unknown collector)
    let mut bad = sample_manifest();
    bad["cards"][0]["layout"]["cols"] = json!(5);
    bad["cards"][0]["source"]["collector"] = json!("nonexistent_collector");
    write_manifest(tmp.path(), &bad);

    let out_bad = run_dashbot(&["--root", root_str, "validate"], &[]);
    assert_eq!(out_bad.status.code(), Some(2));
    assert_single_line_stderr(&out_bad);

    // Missing manifest file
    let empty_tmp = TempDir::new().unwrap();
    let out_missing = run_dashbot(
        &["--root", empty_tmp.path().to_str().unwrap(), "validate"],
        &[],
    );
    assert_eq!(out_missing.status.code(), Some(2));
    assert_single_line_stderr(&out_missing);
}

#[test]
fn cli_validate_probe_runs_enabled_collectors_and_skips_disabled() {
    let mock = MockPromServer::start();
    let tmp = TempDir::new().unwrap();
    let root_str = tmp.path().to_str().unwrap();

    // Enabled cards: local-summary, local-disk, prom-targets.
    // Disabled card: prom-instant (skipped by --probe).
    write_manifest(tmp.path(), &sample_manifest());

    let out_ok = run_dashbot(
        &[
            "--root",
            root_str,
            "--prometheus-url",
            &mock.base_url,
            "validate",
            "--probe",
        ],
        &[],
    );
    assert_eq!(
        out_ok.status.code(),
        Some(0),
        "validate --probe should pass with live mock Prometheus; stderr={}",
        String::from_utf8_lossy(&out_ok.stderr)
    );

    // When Prometheus is unreachable, validate --probe must fail with exit code 1 (runtime/data error)
    let closed_url = closed_local_url();
    let out_fail = run_dashbot(
        &[
            "--root",
            root_str,
            "--prometheus-url",
            &closed_url,
            "validate",
            "--probe",
        ],
        &[],
    );
    assert_eq!(out_fail.status.code(), Some(1));
    assert_single_line_stderr(&out_fail);
}

#[test]
fn cli_collect_local_and_prometheus_cards_satisfy_stdout_contracts() {
    let mock = MockPromServer::start();
    let tmp = TempDir::new().unwrap();
    let root_str = tmp.path().to_str().unwrap();
    write_manifest(tmp.path(), &sample_manifest());

    // Local text card
    let out_text = run_dashbot(
        &["--root", root_str, "collect", "--card", "local-summary"],
        &[],
    );
    assert_eq!(
        out_text.status.code(),
        Some(0),
        "collect local-summary failed: {}",
        String::from_utf8_lossy(&out_text.stderr)
    );
    let text_stdout = String::from_utf8_lossy(&out_text.stdout);
    assert!(!text_stdout.trim().is_empty());
    assert!(text_stdout.lines().count() <= 8);

    // Local bar chart card (no markdown fences)
    let out_chart = run_dashbot(
        &["--root", root_str, "collect", "--card", "local-disk"],
        &[],
    );
    assert_eq!(
        out_chart.status.code(),
        Some(0),
        "collect local-disk failed: {}",
        String::from_utf8_lossy(&out_chart.stderr)
    );
    let chart_stdout = String::from_utf8_lossy(&out_chart.stdout);
    assert!(!chart_stdout.contains("```"), "chart output must not contain markdown fences");
    assert!(chart_stdout.starts_with("type: bar\n"));
    assert!(chart_stdout.contains("horizontal: true\n"));

    // Prometheus targets number card
    let out_prom = run_dashbot(
        &[
            "--root",
            root_str,
            "--prometheus-url",
            &mock.base_url,
            "collect",
            "--card",
            "prom-targets",
        ],
        &[],
    );
    assert_eq!(
        out_prom.status.code(),
        Some(0),
        "collect prom-targets failed: {}",
        String::from_utf8_lossy(&out_prom.stderr)
    );
    let prom_stdout = String::from_utf8_lossy(&out_prom.stdout);
    let prom_lines: Vec<&str> = prom_stdout.lines().collect();
    assert_eq!(prom_lines, vec!["1/1", "targets healthy"]);

    // Prometheus instant number card (collect works by card id even if disabled in manifest)
    let out_instant = run_dashbot(
        &[
            "--root",
            root_str,
            "--prometheus-url",
            &mock.base_url,
            "collect",
            "--card",
            "prom-instant",
        ],
        &[],
    );
    assert_eq!(
        out_instant.status.code(),
        Some(0),
        "collect prom-instant failed: {}",
        String::from_utf8_lossy(&out_instant.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&out_instant.stdout).trim(), "42.5");
}

#[test]
fn cli_collect_error_handling_exit_codes_and_single_line_stderr() {
    let tmp = TempDir::new().unwrap();
    let root_str = tmp.path().to_str().unwrap();
    write_manifest(tmp.path(), &sample_manifest());

    // Unknown card -> exit 1, empty stdout, single-line stderr
    let out_unknown = run_dashbot(
        &["--root", root_str, "collect", "--card", "unknown-card-id"],
        &[],
    );
    assert_eq!(out_unknown.status.code(), Some(1));
    assert!(out_unknown.stdout.is_empty());
    assert_single_line_stderr(&out_unknown);

    // Unreachable Prometheus -> exit 1, empty stdout, single-line stderr
    let closed_url = closed_local_url();
    let out_unreach = run_dashbot(
        &[
            "--root",
            root_str,
            "--prometheus-url",
            &closed_url,
            "collect",
            "--card",
            "prom-targets",
        ],
        &[],
    );
    assert_eq!(out_unreach.status.code(), Some(1));
    assert!(out_unreach.stdout.is_empty());
    assert_single_line_stderr(&out_unreach);

    // Corrupt manifest JSON -> exit 2, empty stdout, single-line stderr
    fs::write(tmp.path().join("manifest/cards.json"), "{ invalid json").unwrap();
    let out_corrupt = run_dashbot(
        &["--root", root_str, "collect", "--card", "local-summary"],
        &[],
    );
    assert_eq!(out_corrupt.status.code(), Some(2));
    assert!(out_corrupt.stdout.is_empty());
    assert_single_line_stderr(&out_corrupt);
}

#[test]
fn cli_plan_emits_normalized_json_and_idempotent_diff_with_current() {
    let tmp = TempDir::new().unwrap();
    let root_str = tmp.path().to_str().unwrap();
    write_manifest(tmp.path(), &sample_manifest());

    // Plan without --current: 3 enabled cards -> 3 add actions (disabled prom-instant excluded)
    let out_plan = run_dashbot(&["--root", root_str, "plan"], &[]);
    assert_eq!(
        out_plan.status.code(),
        Some(0),
        "plan failed: {}",
        String::from_utf8_lossy(&out_plan.stderr)
    );
    let plan: Value = serde_json::from_slice(&out_plan.stdout).expect("plan output must be JSON");
    let actions = plan["actions"].as_array().unwrap();
    assert_eq!(actions.len(), 3, "only the 3 enabled cards should be planned");

    // Card 0 (local-summary) omitted refresh -> defaults to 60s
    assert_eq!(actions[0]["action"], "add");
    assert_eq!(actions[0]["card_id"], "local-summary");
    assert_eq!(actions[0]["refresh"]["everySeconds"], 60);
    let cmd0 = actions[0]["refresh"]["command"].as_str().unwrap();
    assert!(cmd0.contains("--root") && cmd0.contains("collect --card local-summary"));

    // Card 1 (local-disk) explicitly sets 120s
    assert_eq!(actions[1]["card_id"], "local-disk");
    assert_eq!(actions[1]["refresh"]["everySeconds"], 120);

    // Build a matching current dashboard list (plus one non-DashBot user card)
    let current_cards = json!({
        "cards": [
            {
                "id": "user-note-1",
                "title": "My Custom Note",
                "request": "Personal notes",
                "type": "text",
                "cols": 1,
                "rows": 1,
                "position": 99
            },
            {
                "id": "dash-1",
                "title": actions[0]["title"],
                "request": actions[0]["request"],
                "type": actions[0]["type"],
                "cols": actions[0]["cols"],
                "rows": actions[0]["rows"],
                "refresh": actions[0]["refresh"],
                "position": 0
            },
            {
                "id": "dash-2",
                "title": actions[1]["title"],
                "request": actions[1]["request"],
                "type": actions[1]["type"],
                "cols": actions[1]["cols"],
                "rows": actions[1]["rows"],
                "refresh": actions[1]["refresh"],
                "position": 1
            },
            {
                "id": "dash-3",
                "title": actions[2]["title"],
                "request": actions[2]["request"],
                "type": actions[2]["type"],
                "cols": actions[2]["cols"],
                "rows": actions[2]["rows"],
                "refresh": actions[2]["refresh"],
                "position": 2
            }
        ]
    });
    let current_path = tmp.path().join("current_dashboard.json");
    fs::write(
        &current_path,
        serde_json::to_string_pretty(&current_cards).unwrap(),
    )
    .unwrap();

    let out_diff = run_dashbot(
        &[
            "--root",
            root_str,
            "plan",
            "--current",
            current_path.to_str().unwrap(),
        ],
        &[],
    );
    assert_eq!(
        out_diff.status.code(),
        Some(0),
        "plan --current failed: {}",
        String::from_utf8_lossy(&out_diff.stderr)
    );
    let diff_plan: Value = serde_json::from_slice(&out_diff.stdout).unwrap();
    assert_eq!(
        diff_plan["actions"].as_array().unwrap().len(),
        0,
        "matching dashboard should yield zero diff actions and preserve user card"
    );

    // Missing --current file -> exit code 2
    let bad_current = tmp.path().join("missing_current.json");
    let out_bad_curr = run_dashbot(
        &[
            "--root",
            root_str,
            "plan",
            "--current",
            bad_current.to_str().unwrap(),
        ],
        &[],
    );
    assert_eq!(out_bad_curr.status.code(), Some(2));
    assert_single_line_stderr(&out_bad_curr);
}

#[test]
fn cli_env_overrides_and_config_precedence_work_without_flags() {
    let mock = MockPromServer::start();
    let tmp = TempDir::new().unwrap();
    write_manifest(tmp.path(), &sample_manifest());

    let custom_cfg = tmp.path().join("custom_dashbot.json");
    fs::write(
        &custom_cfg,
        serde_json::to_string_pretty(&json!({
            "prometheus_url": mock.base_url,
            "default_refresh_seconds": 60,
            "http_timeout_seconds": 3,
            "max_chart_rows": 15
        }))
        .unwrap(),
    )
    .unwrap();

    // Uses DASHBOT_ROOT and DASHBOT_CONFIG with no CLI flags
    let out = run_dashbot(
        &["validate", "--probe"],
        &[
            ("DASHBOT_ROOT", tmp.path().to_str().unwrap()),
            ("DASHBOT_CONFIG", custom_cfg.to_str().unwrap()),
        ],
    );
    assert_eq!(
        out.status.code(),
        Some(0),
        "DASHBOT_ROOT + DASHBOT_CONFIG should work without flags; stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );

    // CLI --prometheus-url overrides invalid PROMETHEUS_URL env var
    let out_override = run_dashbot(
        &["--prometheus-url", &mock.base_url, "collect", "--card", "prom-targets"],
        &[
            ("DASHBOT_ROOT", tmp.path().to_str().unwrap()),
            ("PROMETHEUS_URL", "https://should-be-overridden:9090"),
        ],
    );
    assert_eq!(
        out_override.status.code(),
        Some(0),
        "CLI --prometheus-url must override PROMETHEUS_URL env var; stderr={}",
        String::from_utf8_lossy(&out_override.stderr)
    );
}

// ============================================================================
// Phase 2 CLI Tests: `plan --with-content` & `--kanban-cli` (DB-12, DB-13)
// ============================================================================

#[test]
fn cli_plan_with_content_hydrates_live_chart_number_and_text_payloads() {
    let mock = MockPromServer::start();
    let tmp = TempDir::new().unwrap();
    let root_str = tmp.path().to_str().unwrap();
    write_manifest(tmp.path(), &sample_manifest());

    // Default `plan` omits content fields (backward compatibility)
    let out_plain = run_dashbot(
        &["--root", root_str, "--prometheus-url", &mock.base_url, "plan"],
        &[],
    );
    assert_eq!(out_plain.status.code(), Some(0));
    let plain_plan: Value = serde_json::from_slice(&out_plain.stdout).unwrap();
    for action in plain_plan["actions"].as_array().unwrap() {
        assert!(action.get("text").is_none());
        assert!(action.get("chart").is_none());
        assert!(action.get("number").is_none());
    }

    // `plan --with-content` populates text, chart, and number + caption live
    let out_hydrated = run_dashbot(
        &[
            "--root",
            root_str,
            "--prometheus-url",
            &mock.base_url,
            "plan",
            "--with-content",
        ],
        &[],
    );
    assert_eq!(
        out_hydrated.status.code(),
        Some(0),
        "plan --with-content failed: {}",
        String::from_utf8_lossy(&out_hydrated.stderr)
    );
    let plan: Value = serde_json::from_slice(&out_hydrated.stdout).unwrap();
    let actions = plan["actions"].as_array().unwrap();
    assert_eq!(actions.len(), 3);

    // Card 0: text
    assert_eq!(actions[0]["card_id"], "local-summary");
    assert!(!actions[0]["text"].as_str().unwrap().trim().is_empty());

    // Card 1: chart
    assert_eq!(actions[1]["card_id"], "local-disk");
    assert!(actions[1]["chart"].as_str().unwrap().starts_with("type: bar\n"));

    // Card 2: number + caption
    assert_eq!(actions[2]["card_id"], "prom-targets");
    assert_eq!(actions[2]["number"], "1/1");
    assert_eq!(actions[2]["caption"], "targets healthy");

    // Unreachable Prometheus during `plan --with-content` -> exit code 1, single-line stderr
    let closed_url = closed_local_url();
    let out_fail = run_dashbot(
        &[
            "--root",
            root_str,
            "--prometheus-url",
            &closed_url,
            "plan",
            "--with-content",
        ],
        &[],
    );
    assert_eq!(out_fail.status.code(), Some(1));
    assert_single_line_stderr(&out_fail);
}

#[test]
fn cli_kanban_cli_flag_and_agents_dir_env_wire_agent_status_fallback() {
    let tmp = TempDir::new().unwrap();
    let root_str = tmp.path().to_str().unwrap();
    let missing_kanban = tmp.path().join("missing-kanban-bin");
    let agents_dir = tmp.path().join("Agents");
    fs::create_dir_all(agents_dir.join("agent-one")).unwrap();
    fs::create_dir_all(agents_dir.join("agent-two")).unwrap();

    let manifest = json!({
        "schema_version": 1,
        "defaults": { "refresh_seconds": 60, "max_chart_rows": 15 },
        "cards": [
            {
                "id": "kpi-agents",
                "enabled": true,
                "category": "agents",
                "title": "OpenBot Agents",
                "request": "How many OpenBot agents exist?",
                "type": "number",
                "layout": { "cols": 1, "rows": 1 },
                "source": { "kind": "local", "collector": "agent_status" }
            }
        ]
    });
    write_manifest(tmp.path(), &manifest);

    let out = run_dashbot(
        &[
            "--root",
            root_str,
            "--kanban-cli",
            missing_kanban.to_str().unwrap(),
            "collect",
            "--card",
            "kpi-agents",
        ],
        &[("DASHBOT_AGENTS_DIR", agents_dir.to_str().unwrap())],
    );
    assert_eq!(
        out.status.code(),
        Some(0),
        "agent_status CLI fallback failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0], "2");
    assert!(lines[1].to_ascii_lowercase().contains("kanban"));
}
