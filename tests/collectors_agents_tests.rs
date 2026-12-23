//! STDD QA_RED test suite for DB-12:
//! OpenBot `agent_status` collector via `kanban board --json` with workspace fallback.
//!
//! Spec references: SPEC §3, §10.4 (2), §10.6, AC-P2-3.
//!
//! Expected public API in `src/collectors/mod.rs` (`pub mod agents;`) and `src/collectors/agents.rs`:
//! - `pub fn collect_agent_status_from_json(card: &CardDefinition, board_json: &str) -> Result<String, FormatError>`
//! - `pub fn collect_agent_status_card(card: &CardDefinition, kanban_cli_path: &Path, agents_dir: &Path) -> Result<String, FormatError>`

use std::fs;
use std::path::Path;

use dashbot::collectors::agents::{collect_agent_status_card, collect_agent_status_from_json};
use dashbot::collectors::formatters::RUNTIME_EXIT_CODE;
use dashbot::manifest::schema::{
    CardDefinition, CardFormat, CardLayout, CardSource, CardType, ChartType, PrometheusMode,
};
use serde_json::{json, Map, Value};
use tempfile::TempDir;

fn make_agent_card(
    id: &str,
    card_type: CardType,
    params: Option<Value>,
    format: Option<CardFormat>,
) -> CardDefinition {
    let params_map: Option<Map<String, Value>> = params.and_then(|v| v.as_object().cloned());
    CardDefinition {
        id: id.to_string(),
        enabled: true,
        category: Some("agents".to_string()),
        title: format!("Card {id}"),
        request: "Show OpenBot agent status".to_string(),
        card_type,
        layout: CardLayout { cols: 2, rows: 2 },
        refresh: None,
        source: CardSource::Local {
            collector: "agent_status".to_string(),
            params: params_map,
        },
        format,
    }
}

fn sample_board_json() -> String {
    json!({
        "capacity": [
            { "agent_name": "Architect", "role": "architect", "is_enabled": true, "active_tasks": 0, "max_concurrent": 1 },
            { "agent_name": "Backend Dev", "role": "backend", "is_enabled": true, "active_tasks": 1, "max_concurrent": 1 },
            { "agent_name": "DevOps", "role": "devops", "is_enabled": true, "active_tasks": 0, "max_concurrent": 1 },
            { "agent_name": "Frontend Dev", "role": "frontend", "is_enabled": false, "active_tasks": 0, "max_concurrent": 1 },
            { "agent_name": "Governance", "role": "governance", "is_enabled": true, "active_tasks": 0, "max_concurrent": 1 },
            { "agent_name": "Orchestrator", "role": "orchestrator", "is_enabled": true, "active_tasks": 0, "max_concurrent": 1 },
            { "agent_name": "QA", "role": "qa", "is_enabled": true, "active_tasks": 1, "max_concurrent": 2 }
        ],
        "tasks": [
            { "id": "DB-01", "state": "DONE", "claimed_by_name": null, "project_slug": "dashbot", "title": "Done 1" },
            { "id": "DB-02", "state": "DONE", "claimed_by_name": null, "project_slug": "dashbot", "title": "Done 2" },
            { "id": "DB-11", "state": "INTEGRATION_CHECK", "claimed_by_name": null, "project_slug": "dashbot", "title": "Schema" },
            { "id": "DB-12", "state": "DEV_IMPL", "claimed_by_name": "Backend Dev", "project_slug": "dashbot", "title": "Agent collector" },
            { "id": "DB-13", "state": "QA_RED", "claimed_by_name": "QA", "project_slug": "dashbot", "title": "Planner hydration" },
            { "id": "DB-14", "state": "BLOCKED", "claimed_by_name": null, "project_slug": "dashbot", "title": "Blocked item" },
            { "id": "DB-15", "state": "ESCALATED", "claimed_by_name": null, "project_slug": "dashbot", "title": "Escalated item" }
        ]
    })
    .to_string()
}

#[test]
fn agent_status_number_formats_enabled_total_and_busy_caption() {
    let board = sample_board_json();

    // Default caption: "agents enabled (<busy> busy)"
    let card_default = make_agent_card("kpi-openbot-agents", CardType::Number, None, None);
    let out = collect_agent_status_from_json(&card_default, &board)
        .expect("number format with default caption must succeed");
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines, vec!["6/7", "agents enabled (2 busy)"]);

    // Custom caption overrides default
    let card_custom = make_agent_card(
        "kpi-openbot-agents-custom",
        CardType::Number,
        None,
        Some(CardFormat {
            caption: Some("active teammates".to_string()),
            ..Default::default()
        }),
    );
    let out_custom = collect_agent_status_from_json(&card_custom, &board)
        .expect("number format with custom caption must succeed");
    let custom_lines: Vec<&str> = out_custom.lines().collect();
    assert_eq!(custom_lines, vec!["6/7", "active teammates"]);
}

#[test]
fn agent_status_text_formats_roster_claimed_tasks_and_pipeline_summary() {
    let board = sample_board_json();
    let card = make_agent_card(
        "openbot-agent-roster",
        CardType::Text,
        None,
        Some(CardFormat {
            max_lines: Some(12),
            ..Default::default()
        }),
    );

    let out = collect_agent_status_from_json(&card, &board)
        .expect("text roster format must succeed");
    let lines: Vec<&str> = out.lines().collect();
    assert!(!lines.is_empty());
    assert!(lines.len() <= 12);

    // Busy agent shows role, busy state, slots, and claimed task ID + stage
    let backend_line = lines
        .iter()
        .find(|l| l.contains("Backend Dev"))
        .expect("roster must include Backend Dev");
    assert!(backend_line.contains("backend"));
    assert!(backend_line.contains("busy"));
    assert!(backend_line.contains("1/1"));
    assert!(backend_line.contains("DB-12"));
    assert!(backend_line.contains("DEV_IMPL"));

    // Ready agent
    let arch_line = lines
        .iter()
        .find(|l| l.contains("Architect"))
        .expect("roster must include Architect");
    assert!(arch_line.contains("ready"));
    assert!(arch_line.contains("0/1"));

    // Disabled agent
    let fe_line = lines
        .iter()
        .find(|l| l.contains("Frontend Dev"))
        .expect("roster must include Frontend Dev");
    assert!(fe_line.contains("disabled"));

    // Summary line mentions blocked / escalated counts when non-zero
    let lower = out.to_ascii_lowercase();
    assert!(
        lower.contains("blocked") && lower.contains("escalated"),
        "roster should include summary for non-zero blocked/escalated tasks:\n{out}"
    );

    // Enforces smaller max_lines cap
    let card_capped = make_agent_card(
        "openbot-agent-roster-cap",
        CardType::Text,
        None,
        Some(CardFormat {
            max_lines: Some(3),
            ..Default::default()
        }),
    );
    let out_capped = collect_agent_status_from_json(&card_capped, &board).unwrap();
    assert!(out_capped.lines().count() <= 3);
}

#[test]
fn agent_status_chart_supports_pipeline_and_capacity_views() {
    let board = sample_board_json();

    // Default / explicit pipeline view
    let card_pipe = make_agent_card(
        "openbot-kanban-pipeline",
        CardType::Chart,
        Some(json!({ "view": "pipeline" })),
        Some(CardFormat {
            chart_type: Some(ChartType::Bar),
            horizontal: Some(true),
            decimals: Some(0),
            ..Default::default()
        }),
    );
    let out_pipe = collect_agent_status_from_json(&card_pipe, &board)
        .expect("pipeline bar chart must succeed");
    assert!(!out_pipe.contains("```"), "chart must not contain markdown fences");
    assert!(out_pipe.starts_with("type: bar\n"));
    assert!(out_pipe.contains("horizontal: true\n"));
    assert!(out_pipe.contains("QA_RED,1"));
    assert!(out_pipe.contains("DEV_IMPL,1"));
    assert!(out_pipe.contains("INTEGRATION_CHECK,1"));
    assert!(out_pipe.contains("BLOCKED,1"));
    assert!(out_pipe.contains("ESCALATED,1"));
    assert!(out_pipe.contains("DONE,2"));

    // Omitted params defaults to pipeline view
    let card_default_pipe = make_agent_card(
        "openbot-kanban-pipeline-default",
        CardType::Chart,
        None,
        Some(CardFormat {
            chart_type: Some(ChartType::Bar),
            decimals: Some(0),
            ..Default::default()
        }),
    );
    let out_default = collect_agent_status_from_json(&card_default_pipe, &board).unwrap();
    assert!(out_default.contains("DONE,2"));

    // Capacity view emits active_tasks per agent
    let card_cap = make_agent_card(
        "openbot-agent-capacity",
        CardType::Chart,
        Some(json!({ "view": "capacity" })),
        Some(CardFormat {
            chart_type: Some(ChartType::Bar),
            horizontal: Some(true),
            decimals: Some(0),
            ..Default::default()
        }),
    );
    let out_cap = collect_agent_status_from_json(&card_cap, &board)
        .expect("capacity bar chart must succeed");
    assert!(!out_cap.contains("```"));
    assert!(out_cap.starts_with("type: bar\n"));
    assert!(out_cap.contains("Backend Dev,1"));
    assert!(out_cap.contains("QA,1"));
    assert!(out_cap.contains("Architect,0"));
}

#[test]
fn agent_status_fallback_reads_agents_dir_when_kanban_cli_missing() {
    let tmp = TempDir::new().unwrap();
    let missing_kanban = tmp.path().join("no-such-kanban");
    let agents_dir = tmp.path().join("Agents");
    fs::create_dir_all(agents_dir.join("agent-alpha")).unwrap();
    fs::create_dir_all(agents_dir.join("agent-beta")).unwrap();
    fs::create_dir_all(agents_dir.join("agent-gamma")).unwrap();
    // Regular file should be ignored (only agent workspace directories counted)
    fs::write(agents_dir.join("README.txt"), "not a workspace").unwrap();

    // Number fallback
    let card_num = make_agent_card("kpi-fallback", CardType::Number, None, None);
    let out_num = collect_agent_status_card(&card_num, &missing_kanban, &agents_dir)
        .expect("fallback number card must succeed when agents_dir exists");
    let num_lines: Vec<&str> = out_num.lines().collect();
    assert_eq!(num_lines.len(), 2);
    assert_eq!(num_lines[0], "3");
    assert!(
        num_lines[1].to_ascii_lowercase().contains("kanban"),
        "fallback caption should note kanban unavailable: {}",
        num_lines[1]
    );

    // Text fallback
    let card_text = make_agent_card(
        "roster-fallback",
        CardType::Text,
        None,
        Some(CardFormat {
            max_lines: Some(10),
            ..Default::default()
        }),
    );
    let out_text = collect_agent_status_card(&card_text, &missing_kanban, &agents_dir)
        .expect("fallback text card must succeed when agents_dir exists");
    assert!(out_text.contains("agent-alpha"));
    assert!(out_text.contains("agent-beta"));
    assert!(out_text.contains("agent-gamma"));
    assert!(!out_text.contains("README.txt"));

    // Both kanban CLI and agents_dir missing -> single-line FormatError (exit code 1)
    let missing_agents = tmp.path().join("no-such-agents-dir");
    let err = collect_agent_status_card(&card_num, &missing_kanban, &missing_agents)
        .expect_err("missing both kanban CLI and agents_dir must fail cleanly");
    assert_eq!(err.exit_code(), RUNTIME_EXIT_CODE);
    assert_eq!(err.to_string().lines().count(), 1);
}

#[test]
fn agent_status_errors_cleanly_on_malformed_json_and_invalid_inputs() {
    let card_num = make_agent_card("kpi-err", CardType::Number, None, None);

    // Malformed JSON
    let err = collect_agent_status_from_json(&card_num, "{ not valid json")
        .expect_err("malformed JSON must return FormatError");
    assert_eq!(err.exit_code(), RUNTIME_EXIT_CODE);
    assert_eq!(err.to_string().lines().count(), 1);

    // Non-agent_status local card
    let wrong_local = CardDefinition {
        id: "wrong-local".to_string(),
        enabled: true,
        category: None,
        title: "Wrong".to_string(),
        request: "Wrong".to_string(),
        card_type: CardType::Number,
        layout: CardLayout { cols: 1, rows: 1 },
        refresh: None,
        source: CardSource::Local {
            collector: "cpu_usage".to_string(),
            params: None,
        },
        format: None,
    };
    let err_local = collect_agent_status_from_json(&wrong_local, &sample_board_json())
        .expect_err("non-agent_status local collector must fail");
    assert_eq!(err_local.exit_code(), RUNTIME_EXIT_CODE);

    // Prometheus card
    let wrong_prom = CardDefinition {
        id: "wrong-prom".to_string(),
        enabled: true,
        category: None,
        title: "Wrong".to_string(),
        request: "Wrong".to_string(),
        card_type: CardType::Number,
        layout: CardLayout { cols: 1, rows: 1 },
        refresh: None,
        source: CardSource::Prometheus {
            mode: PrometheusMode::Targets,
            query: None,
            window_seconds: None,
            points: None,
            label_key: None,
            top_k: None,
        },
        format: None,
    };
    let err_prom = collect_agent_status_from_json(&wrong_prom, &sample_board_json())
        .expect_err("prometheus source must fail in agent_status collector");
    assert_eq!(err_prom.exit_code(), RUNTIME_EXIT_CODE);

    // Unknown chart view param
    let bad_view = make_agent_card(
        "bad-view",
        CardType::Chart,
        Some(json!({ "view": "unknown_view" })),
        Some(CardFormat {
            chart_type: Some(ChartType::Bar),
            ..Default::default()
        }),
    );
    let err_view = collect_agent_status_from_json(&bad_view, &sample_board_json())
        .expect_err("unknown chart view must fail");
    assert_eq!(err_view.exit_code(), RUNTIME_EXIT_CODE);
}

#[test]
fn agent_status_live_kanban_cli_smoke_test() {
    let kanban = Path::new("/data/OpenBot/Shared/tools/kanban/kanban");
    let agents_dir = Path::new("/data/OpenBot/Agents");
    if !kanban.exists() {
        return;
    }

    let card_num = make_agent_card("live-kpi", CardType::Number, None, None);
    let out_num = collect_agent_status_card(&card_num, kanban, agents_dir)
        .expect("live kanban number card must succeed");
    assert_eq!(out_num.lines().count(), 2);

    let card_text = make_agent_card(
        "live-roster",
        CardType::Text,
        None,
        Some(CardFormat {
            max_lines: Some(12),
            ..Default::default()
        }),
    );
    let out_text = collect_agent_status_card(&card_text, kanban, agents_dir)
        .expect("live kanban text card must succeed");
    assert!(!out_text.trim().is_empty());
    assert!(out_text.lines().count() <= 12);

    let card_pipe = make_agent_card(
        "live-pipeline",
        CardType::Chart,
        Some(json!({ "view": "pipeline" })),
        Some(CardFormat {
            chart_type: Some(ChartType::Bar),
            horizontal: Some(true),
            decimals: Some(0),
            ..Default::default()
        }),
    );
    let out_pipe = collect_agent_status_card(&card_pipe, kanban, agents_dir)
        .expect("live kanban pipeline chart must succeed");
    assert!(out_pipe.starts_with("type: bar\n"));
    assert!(!out_pipe.contains("```"));
}
