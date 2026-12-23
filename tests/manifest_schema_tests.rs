//! STDD QA_RED test suite for DB-02:
//! Card manifest schema types, starter `manifest/cards.json`, and OpenBot guardrail validator.
//!
//! Spec references: SPEC §3, §6 (§6.1, §6.2), §7.3 (registered local collectors), AC-3.
//!
//! Expected public API in `src/lib.rs` (`pub mod manifest;`), `src/manifest/mod.rs`,
//! and `src/manifest/schema.rs` (re-exported from `dashbot::manifest::schema`):
//! - `pub const SUPPORTED_SCHEMA_VERSION: u32 = 1;`
//! - `pub const MAX_ENABLED_CARDS: usize = 60;`
//! - `pub const REGISTERED_LOCAL_COLLECTORS: &[&str]` (all 9 collectors from SPEC §7.3)
//! - `pub struct ValidationError` (implements `Debug`, `Display`, `std::error::Error`,
//!   `pub fn exit_code(&self) -> i32` returning `2`, `pub fn messages(&self) -> &[String]`)
//! - `pub struct CardManifest { pub schema_version: u32, pub defaults: ManifestDefaults, pub cards: Vec<CardDefinition> }`
//!   - `CardManifest::parse_str(raw: &str) -> Result<Self, ValidationError>`
//!   - `CardManifest::load_file(path: &Path) -> Result<Self, ValidationError>` (reads, parses, validates)
//!   - `CardManifest::validate(&self) -> Result<(), ValidationError>`
//! - `pub struct ManifestDefaults { pub refresh_seconds: u32, pub max_chart_rows: usize }` (implements `Default`: 60, 15)
//! - `pub struct CardDefinition` with fields:
//!   - `pub id: String`, `pub enabled: bool`, `pub title: String`, `pub request: String`,
//!   - `#[serde(rename = "type")] pub card_type: CardType`,
//!   - `pub layout: CardLayout`, `pub refresh: Option<CardRefresh>`,
//!   - `pub source: CardSource`, `pub format: Option<CardFormat>`
//!   - `CardDefinition::effective_refresh_seconds(&self, defaults: &ManifestDefaults) -> u32`
//!   - `CardDefinition::is_refresh_enabled(&self) -> bool`
//! - `pub enum CardType { Chart, Number, Text }` (serde lowercase)
//! - `pub struct CardLayout { pub cols: u8, pub rows: u8 }`
//! - `pub struct CardRefresh { pub enabled: bool, pub every_seconds: Option<u32> }`
//! - `pub enum CardSource` (serde tag = `"kind"`, lowercase):
//!   - `Local { collector: String, params: Option<serde_json::Map<String, serde_json::Value>> }`
//!   - `Prometheus { mode: PrometheusMode, query: Option<String>, window_seconds: Option<u64>, points: Option<usize>, label_key: Option<String>, top_k: Option<usize> }`
//! - `pub enum PrometheusMode { Instant, Range, Targets }` (serde lowercase)
//! - `pub enum ChartType { Line, Area, Bar, Pie, Radar, Funnel, Scatter, Heatmap, Sankey, Gauge, Candlestick, Gantt }` (serde lowercase)
//! - `pub struct CardFormat` with optional fields matching SPEC §6.1:
//!   `chart_type: Option<ChartType>`, `unit: Option<String>`, `stacked: Option<bool>`,
//!   `horizontal: Option<bool>`, `max_rows: Option<usize>`, `max_series: Option<usize>`,
//!   `decimals: Option<u8>`, `gauge_max: Option<f64>`, `caption: Option<String>`,
//!   `max_lines: Option<usize>`

use std::path::PathBuf;

use dashbot::manifest::schema::{
    CardManifest, CardType, ChartType, PrometheusMode, MAX_ENABLED_CARDS,
    REGISTERED_LOCAL_COLLECTORS, SUPPORTED_SCHEMA_VERSION,
};
use serde_json::{json, Value};

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn minimal_local_number_card(id: &str, enabled: bool) -> Value {
    json!({
        "id": id,
        "enabled": enabled,
        "title": format!("Card {id}"),
        "request": "Show current CPU usage",
        "type": "number",
        "layout": { "cols": 1, "rows": 1 },
        "source": {
            "kind": "local",
            "collector": "cpu_usage"
        }
    })
}

fn manifest_with_cards(cards: Vec<Value>) -> Value {
    json!({
        "schema_version": 1,
        "defaults": {
            "refresh_seconds": 60,
            "max_chart_rows": 15
        },
        "cards": cards
    })
}

fn parse_and_validate(val: &Value) -> Result<CardManifest, dashbot::manifest::schema::ValidationError> {
    let manifest = CardManifest::parse_str(&val.to_string())?;
    manifest.validate()?;
    Ok(manifest)
}

// ============================================================================
// 1. Starter manifest/cards.json & Schema Basics (SPEC §3, §6.2)
// ============================================================================

#[test]
fn starter_manifest_cards_json_exists_parses_and_validates() {
    let path = repo_root().join("manifest/cards.json");
    assert!(
        path.is_file(),
        "starter manifest/cards.json must exist at {}",
        path.display()
    );

    let manifest =
        CardManifest::load_file(&path).expect("starter manifest/cards.json must parse and validate");
    assert_eq!(manifest.schema_version, SUPPORTED_SCHEMA_VERSION);
    assert_eq!(manifest.defaults.refresh_seconds, 60);
    assert_eq!(manifest.defaults.max_chart_rows, 15);
    assert!(!manifest.cards.is_empty(), "starter manifest should include example cards");

    // Must cover all three card types (chart, number, text)
    assert!(manifest.cards.iter().any(|c| c.card_type == CardType::Chart));
    assert!(manifest.cards.iter().any(|c| c.card_type == CardType::Number));
    assert!(manifest.cards.iter().any(|c| c.card_type == CardType::Text));
    assert!(
        manifest.cards.iter().filter(|c| c.enabled).count() <= MAX_ENABLED_CARDS,
        "enabled cards must not exceed OpenBot hard limit"
    );
}

#[test]
fn defaults_apply_when_omitted_in_json() {
    let raw = json!({
        "schema_version": 1,
        "cards": [minimal_local_number_card("cpu-now", true)]
    });

    let manifest = parse_and_validate(&raw).expect("manifest with omitted defaults must pass");
    assert_eq!(manifest.defaults.refresh_seconds, 60);
    assert_eq!(manifest.defaults.max_chart_rows, 15);
    assert_eq!(
        manifest.cards[0].effective_refresh_seconds(&manifest.defaults),
        60
    );
    assert!(manifest.cards[0].is_refresh_enabled());
}

#[test]
fn rejects_unsupported_schema_version() {
    for bad_ver in [0_u32, 2, 99] {
        let raw = json!({
            "schema_version": bad_ver,
            "cards": []
        });
        let err = parse_and_validate(&raw)
            .expect_err(&format!("schema_version {bad_ver} must be rejected"));
        assert_eq!(err.exit_code(), 2);
        assert!(!err.messages().is_empty());
    }
}

#[test]
fn rejects_out_of_bounds_defaults() {
    let cases = [
        json!({ "schema_version": 1, "defaults": { "refresh_seconds": 9, "max_chart_rows": 15 }, "cards": [] }),
        json!({ "schema_version": 1, "defaults": { "refresh_seconds": 86401, "max_chart_rows": 15 }, "cards": [] }),
        json!({ "schema_version": 1, "defaults": { "refresh_seconds": 60, "max_chart_rows": 0 }, "cards": [] }),
        json!({ "schema_version": 1, "defaults": { "refresh_seconds": 60, "max_chart_rows": 21 }, "cards": [] }),
    ];
    for raw in cases {
        let err = parse_and_validate(&raw).expect_err("invalid defaults must be rejected");
        assert_eq!(err.exit_code(), 2);
    }
}

// ============================================================================
// 2. Enabled Card Cap (<=60) & Card ID Guardrails (SPEC §6.1, AC-3)
// ============================================================================

#[test]
fn allows_exactly_60_enabled_cards_plus_extra_disabled_cards() {
    let mut cards: Vec<Value> = (0..MAX_ENABLED_CARDS)
        .map(|i| minimal_local_number_card(&format!("card-{i:02}"), true))
        .collect();
    // Adding disabled templates beyond 60 total is allowed as long as enabled <= 60
    cards.push(minimal_local_number_card("template-disabled-1", false));
    cards.push(minimal_local_number_card("template-disabled-2", false));

    let raw = manifest_with_cards(cards);
    let manifest = parse_and_validate(&raw).expect("60 enabled + 2 disabled cards must pass");
    assert_eq!(manifest.cards.iter().filter(|c| c.enabled).count(), 60);
}

#[test]
fn rejects_more_than_60_enabled_cards() {
    let cards: Vec<Value> = (0..=MAX_ENABLED_CARDS)
        .map(|i| minimal_local_number_card(&format!("card-{i:02}"), true))
        .collect();
    let raw = manifest_with_cards(cards);
    let err = parse_and_validate(&raw).expect_err("61 enabled cards must be rejected");
    assert_eq!(err.exit_code(), 2);
}

#[test]
fn rejects_duplicate_card_ids() {
    let raw = manifest_with_cards(vec![
        minimal_local_number_card("dup-card", true),
        minimal_local_number_card("dup-card", false),
    ]);
    let err = parse_and_validate(&raw).expect_err("duplicate card IDs must be rejected");
    assert_eq!(err.exit_code(), 2);
}

#[test]
fn validates_card_id_pattern_and_length() {
    // Valid IDs: 2..=64 chars, starts with [a-z0-9], followed by [a-z0-9_-]
    let valid_64 = format!("a{}", "b".repeat(63));
    for id in ["a1", "0-test_card", valid_64.as_str()] {
        let raw = manifest_with_cards(vec![minimal_local_number_card(id, true)]);
        parse_and_validate(&raw).unwrap_or_else(|e| panic!("valid id `{id}` failed: {e}"));
    }

    // Invalid IDs
    let too_long = format!("a{}", "b".repeat(64)); // 65 chars
    for bad_id in [
        "",
        "a",            // too short (1 char)
        "-bad-start",   // starts with hyphen
        "_bad_start",   // starts with underscore
        "BadUpper",     // uppercase
        "has space",    // space
        "has.dot",      // dot
        too_long.as_str(),
    ] {
        let raw = manifest_with_cards(vec![minimal_local_number_card(bad_id, true)]);
        let err = parse_and_validate(&raw)
            .expect_err(&format!("invalid card id `{bad_id}` must be rejected"));
        assert_eq!(err.exit_code(), 2);
    }
}

// ============================================================================
// 3. Title, Request, Card Type, Layout, and Refresh Bounds (SPEC §6.1, AC-3)
// ============================================================================

#[test]
fn rejects_invalid_title_and_request_lengths() {
    let long_title = "T".repeat(81);
    let long_request = "R".repeat(201);

    let cases = [
        ("", "valid request"),
        ("   ", "valid request"),
        (long_title.as_str(), "valid request"),
        ("Valid Title", ""),
        ("Valid Title", "   "),
        ("Valid Title", long_request.as_str()),
    ];

    for (title, request) in cases {
        let mut card = minimal_local_number_card("card-text-check", true);
        card["title"] = json!(title);
        card["request"] = json!(request);
        let err = parse_and_validate(&manifest_with_cards(vec![card]))
            .expect_err("invalid title/request length must be rejected");
        assert_eq!(err.exit_code(), 2);
    }
}

#[test]
fn rejects_unsupported_card_type() {
    let mut card = minimal_local_number_card("bad-type", true);
    card["type"] = json!("table");
    let raw = manifest_with_cards(vec![card]);
    let err = CardManifest::parse_str(&raw.to_string())
        .expect_err("unsupported card type `table` must fail parsing");
    assert_eq!(err.exit_code(), 2);
}

#[test]
fn validates_layout_bounds_1_to_4() {
    for (cols, rows) in [(1, 1), (4, 4), (2, 3), (4, 1)] {
        let mut card = minimal_local_number_card("good-layout", true);
        card["layout"] = json!({ "cols": cols, "rows": rows });
        parse_and_validate(&manifest_with_cards(vec![card]))
            .unwrap_or_else(|e| panic!("layout {cols}x{rows} should pass: {e}"));
    }

    for (cols, rows) in [(0, 1), (1, 0), (5, 1), (1, 5), (0, 0), (5, 5)] {
        let mut card = minimal_local_number_card("bad-layout", true);
        card["layout"] = json!({ "cols": cols, "rows": rows });
        let err = parse_and_validate(&manifest_with_cards(vec![card]))
            .expect_err(&format!("layout {cols}x{rows} must be rejected"));
        assert_eq!(err.exit_code(), 2);
    }
}

#[test]
fn validates_per_card_refresh_bounds_10_to_86400() {
    for secs in [10_u32, 60, 3600, 86400] {
        let mut card = minimal_local_number_card("good-refresh", true);
        card["refresh"] = json!({ "enabled": true, "every_seconds": secs });
        let manifest = parse_and_validate(&manifest_with_cards(vec![card])).unwrap();
        assert_eq!(
            manifest.cards[0].effective_refresh_seconds(&manifest.defaults),
            secs
        );
    }

    for bad_secs in [0_u32, 9, 86401] {
        let mut card = minimal_local_number_card("bad-refresh", true);
        card["refresh"] = json!({ "enabled": true, "every_seconds": bad_secs });
        let err = parse_and_validate(&manifest_with_cards(vec![card]))
            .expect_err(&format!("every_seconds {bad_secs} must be rejected"));
        assert_eq!(err.exit_code(), 2);
    }
}

// ============================================================================
// 4. Local & Prometheus Sources (SPEC §6.1, §7.3, AC-3)
// ============================================================================

#[test]
fn accepts_all_9_registered_local_collectors_and_rejects_unknown() {
    let expected = [
        "cpu_usage",
        "load_average",
        "memory_usage",
        "disk_usage",
        "uptime",
        "network_io",
        "socket_states",
        "top_processes",
        "system_summary",
    ];
    for name in expected {
        assert!(
            REGISTERED_LOCAL_COLLECTORS.contains(&name),
            "REGISTERED_LOCAL_COLLECTORS must contain `{name}`"
        );
        let mut card = minimal_local_number_card("local-col", true);
        card["source"] = json!({ "kind": "local", "collector": name });
        parse_and_validate(&manifest_with_cards(vec![card]))
            .unwrap_or_else(|e| panic!("registered collector `{name}` must pass: {e}"));
    }

    let mut bad = minimal_local_number_card("unknown-col", true);
    bad["source"] = json!({ "kind": "local", "collector": "nonexistent_probe" });
    let err = parse_and_validate(&manifest_with_cards(vec![bad]))
        .expect_err("unknown local collector must be rejected");
    assert_eq!(err.exit_code(), 2);
}

#[test]
fn validates_prometheus_source_modes_queries_window_points_and_top_k() {
    // Valid targets mode (no query required)
    let targets_card = json!({
        "id": "prom-targets",
        "enabled": true,
        "title": "Targets",
        "request": "How many targets are up?",
        "type": "number",
        "layout": { "cols": 1, "rows": 1 },
        "source": { "kind": "prometheus", "mode": "targets" }
    });
    let m = parse_and_validate(&manifest_with_cards(vec![targets_card])).unwrap();
    match &m.cards[0].source {
        dashbot::manifest::schema::CardSource::Prometheus { mode, .. } => {
            assert_eq!(*mode, PrometheusMode::Targets);
        }
        _ => panic!("expected prometheus source"),
    }

    // Valid instant mode with top_k
    let instant_card = json!({
        "id": "prom-instant",
        "enabled": true,
        "title": "Top Jobs",
        "request": "Show top jobs by series count",
        "type": "chart",
        "layout": { "cols": 2, "rows": 2 },
        "source": {
            "kind": "prometheus",
            "mode": "instant",
            "query": "count by (job) ({__name__!=\"\"})",
            "label_key": "job",
            "top_k": 10
        },
        "format": { "chart_type": "bar", "max_rows": 10 }
    });
    parse_and_validate(&manifest_with_cards(vec![instant_card])).unwrap();

    // Valid range mode
    let range_card = json!({
        "id": "prom-range",
        "enabled": true,
        "title": "CPU Trend",
        "request": "Show CPU over last hour",
        "type": "chart",
        "layout": { "cols": 2, "rows": 2 },
        "source": {
            "kind": "prometheus",
            "mode": "range",
            "query": "sum(rate(node_cpu_seconds_total[5m]))",
            "window_seconds": 3600,
            "points": 12
        },
        "format": { "chart_type": "line", "max_rows": 15, "max_series": 4 }
    });
    parse_and_validate(&manifest_with_cards(vec![range_card])).unwrap();

    // Invalid Prometheus cases
    let invalid_sources = [
        // instant without query
        json!({ "kind": "prometheus", "mode": "instant" }),
        // instant with blank query
        json!({ "kind": "prometheus", "mode": "instant", "query": "   " }),
        // range without query
        json!({ "kind": "prometheus", "mode": "range", "window_seconds": 300 }),
        // range without window_seconds
        json!({ "kind": "prometheus", "mode": "range", "query": "up" }),
        // range window_seconds < 60
        json!({ "kind": "prometheus", "mode": "range", "query": "up", "window_seconds": 59 }),
        // range window_seconds > 86400
        json!({ "kind": "prometheus", "mode": "range", "query": "up", "window_seconds": 86401 }),
        // range points < 2
        json!({ "kind": "prometheus", "mode": "range", "query": "up", "window_seconds": 300, "points": 1 }),
        // range points > defaults.max_chart_rows (15)
        json!({ "kind": "prometheus", "mode": "range", "query": "up", "window_seconds": 300, "points": 16 }),
        // top_k == 0
        json!({ "kind": "prometheus", "mode": "instant", "query": "up", "top_k": 0 }),
        // top_k > 20
        json!({ "kind": "prometheus", "mode": "instant", "query": "up", "top_k": 21 }),
    ];

    for source in invalid_sources {
        let card = json!({
            "id": "prom-bad",
            "enabled": true,
            "title": "Bad Prom",
            "request": "Invalid prometheus config",
            "type": "chart",
            "layout": { "cols": 2, "rows": 2 },
            "source": source,
            "format": { "chart_type": "line" }
        });
        let err = parse_and_validate(&manifest_with_cards(vec![card]))
            .expect_err("invalid prometheus source must be rejected");
        assert_eq!(err.exit_code(), 2);
    }
}

// ============================================================================
// 5. Format Guardrails for chart, number, and text (SPEC §6.1, AC-3)
// ============================================================================

#[test]
fn validates_chart_format_guardrails() {
    // Valid chart with all 12 supported chart types
    let chart_types = [
        ("line", ChartType::Line),
        ("area", ChartType::Area),
        ("bar", ChartType::Bar),
        ("pie", ChartType::Pie),
        ("radar", ChartType::Radar),
        ("funnel", ChartType::Funnel),
        ("scatter", ChartType::Scatter),
        ("heatmap", ChartType::Heatmap),
        ("sankey", ChartType::Sankey),
        ("gauge", ChartType::Gauge),
        ("candlestick", ChartType::Candlestick),
        ("gantt", ChartType::Gantt),
    ];
    for (name, expected_variant) in chart_types {
        let card = json!({
            "id": "chart-ok",
            "enabled": true,
            "title": "Chart",
            "request": "Show chart",
            "type": "chart",
            "layout": { "cols": 2, "rows": 2 },
            "source": { "kind": "local", "collector": "disk_usage" },
            "format": {
                "chart_type": name,
                "max_rows": 20,
                "max_series": 8,
                "decimals": 4
            }
        });
        let m = parse_and_validate(&manifest_with_cards(vec![card]))
            .unwrap_or_else(|e| panic!("chart_type `{name}` must pass: {e}"));
        assert_eq!(
            m.cards[0].format.as_ref().unwrap().chart_type,
            Some(expected_variant)
        );
    }

    // Chart missing format / chart_type
    let missing_format = json!({
        "id": "chart-no-fmt",
        "enabled": true,
        "title": "Chart",
        "request": "Show chart",
        "type": "chart",
        "layout": { "cols": 2, "rows": 2 },
        "source": { "kind": "local", "collector": "disk_usage" }
    });
    assert_eq!(
        parse_and_validate(&manifest_with_cards(vec![missing_format]))
            .unwrap_err()
            .exit_code(),
        2
    );

    // Chart exceeding max_rows (>20), max_series (>8), decimals (>4), or zero limits
    let bad_formats = [
        json!({ "chart_type": "bar", "max_rows": 0 }),
        json!({ "chart_type": "bar", "max_rows": 21 }),
        json!({ "chart_type": "line", "max_series": 0 }),
        json!({ "chart_type": "line", "max_series": 9 }),
        json!({ "chart_type": "bar", "decimals": 5 }),
    ];
    for fmt in bad_formats {
        let card = json!({
            "id": "chart-bad-fmt",
            "enabled": true,
            "title": "Chart",
            "request": "Show chart",
            "type": "chart",
            "layout": { "cols": 2, "rows": 2 },
            "source": { "kind": "local", "collector": "disk_usage" },
            "format": fmt
        });
        let err = parse_and_validate(&manifest_with_cards(vec![card]))
            .expect_err("out-of-bounds chart format must be rejected");
        assert_eq!(err.exit_code(), 2);
    }
}

#[test]
fn validates_number_and_text_format_guardrails() {
    // Number decimals > 4 fails
    let bad_num = json!({
        "id": "num-bad",
        "enabled": true,
        "title": "Num",
        "request": "Show num",
        "type": "number",
        "layout": { "cols": 1, "rows": 1 },
        "source": { "kind": "local", "collector": "uptime" },
        "format": { "decimals": 5 }
    });
    assert_eq!(
        parse_and_validate(&manifest_with_cards(vec![bad_num]))
            .unwrap_err()
            .exit_code(),
        2
    );

    // Text max_lines 1..=20 passes; 0 or 21 fails
    for ok_lines in [1_usize, 12, 20] {
        let ok_text = json!({
            "id": "text-ok",
            "enabled": true,
            "title": "Summary",
            "request": "Show summary",
            "type": "text",
            "layout": { "cols": 2, "rows": 1 },
            "source": { "kind": "local", "collector": "system_summary" },
            "format": { "max_lines": ok_lines }
        });
        parse_and_validate(&manifest_with_cards(vec![ok_text])).unwrap();
    }

    for bad_lines in [0_usize, 21] {
        let bad_text = json!({
            "id": "text-bad",
            "enabled": true,
            "title": "Summary",
            "request": "Show summary",
            "type": "text",
            "layout": { "cols": 2, "rows": 1 },
            "source": { "kind": "local", "collector": "system_summary" },
            "format": { "max_lines": bad_lines }
        });
        assert_eq!(
            parse_and_validate(&manifest_with_cards(vec![bad_text]))
                .unwrap_err()
                .exit_code(),
            2
        );
    }
}

// ============================================================================
// 6. Phase 2 Optional Category Slug & agent_status Collector (DB-11, SPEC §10.4)
// ============================================================================

#[test]
fn phase2_accepts_agent_status_collector_and_validates_optional_category() {
    assert!(
        REGISTERED_LOCAL_COLLECTORS.contains(&"agent_status"),
        "REGISTERED_LOCAL_COLLECTORS must include `agent_status`"
    );

    // Valid omitted category (backward compatible with Phase 1)
    let without_cat = minimal_local_number_card("no-cat", true);
    let m0 = parse_and_validate(&manifest_with_cards(vec![without_cat])).unwrap();
    assert_eq!(m0.cards[0].category, None);

    // Valid category slugs (1..=32 chars, ^[a-z0-9][a-z0-9_-]{0,31}$) + agent_status collector
    let valid_32 = format!("a{}", "b".repeat(31));
    for cat in ["a", "kpi", "host", "openbot-runtime", "db_1", valid_32.as_str()] {
        let mut card = minimal_local_number_card("agent-card", true);
        card["category"] = json!(cat);
        card["source"] = json!({ "kind": "local", "collector": "agent_status" });
        let m = parse_and_validate(&manifest_with_cards(vec![card]))
            .unwrap_or_else(|e| panic!("valid category `{cat}` must pass: {e}"));
        assert_eq!(m.cards[0].category.as_deref(), Some(cat));
    }

    // Invalid category slugs rejected with exit code 2
    let too_long = format!("a{}", "b".repeat(32)); // 33 chars
    for bad_cat in [
        "",
        "-leading-hyphen",
        "_leading_under",
        "UpperCase",
        "has space",
        "has.dot",
        too_long.as_str(),
    ] {
        let mut card = minimal_local_number_card("bad-cat-card", true);
        card["category"] = json!(bad_cat);
        let err = parse_and_validate(&manifest_with_cards(vec![card]))
            .expect_err(&format!("invalid category `{bad_cat}` must be rejected"));
        assert_eq!(err.exit_code(), 2);
    }
}
