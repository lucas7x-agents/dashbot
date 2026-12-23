//! STDD QA_RED test suite for DB-08:
//! OpenBot Dashboard apply/diff planner with 60s default shell auto-refresh.
//!
//! Spec references: SPEC §3, §7.1, §8, AC-5.
//!
//! Expected public API in `src/manifest/mod.rs` (`pub mod planner;`) and
//! `src/manifest/planner.rs` (accessible via `dashbot::manifest::planner`):
//! - `pub struct RefreshSpec { pub command: String, #[serde(rename = "everySeconds")] pub every_seconds: u32 }`
//! - `pub struct ExistingDashboardCard { pub id: String, pub title: String, pub request: Option<String>, #[serde(rename = "type")] pub card_type: Option<CardType>, pub cols: u8, pub rows: u8, pub refresh: Option<RefreshSpec>, pub position: Option<usize> }`
//! - `pub enum PlanAction` (`#[serde(tag = "action", rename_all = "lowercase")]`):
//!   - `Add { card_id: String, title: String, request: String, #[serde(rename = "type")] card_type: CardType, cols: u8, rows: u8, refresh: Option<RefreshSpec>, position: usize }`
//!   - `Update { existing_id: String, card_id: String, title: String, request: String, #[serde(rename = "type")] card_type: CardType, refresh: Option<RefreshSpec> }`
//!   - `Resize { existing_id: String, card_id: String, cols: u8, rows: u8 }`
//!   - `Move { existing_id: String, card_id: String, position: usize }`
//!   - `Remove { existing_id: String, card_id: String }`
//! - `pub struct DashboardPlan { pub repo_root: PathBuf, pub binary_path: PathBuf, pub actions: Vec<PlanAction> }`
//! - `pub fn build_refresh_command(binary_path: &Path, repo_root: &Path, card_id: &str) -> String`
//!   - Emits `<binary_path> --root <repo_root> collect --card <card_id>`
//! - `pub fn build_plan(manifest: &CardManifest, repo_root: &Path, binary_path: &Path, current: Option<&[ExistingDashboardCard]>) -> DashboardPlan`
//! - `pub fn parse_current_dashboard_json(raw: &str) -> Result<Vec<ExistingDashboardCard>, String>`
//!   - Accepts either a top-level JSON array `[...]` or `{ "cards": [...] }`.

use std::path::Path;

use dashbot::manifest::planner::{
    build_plan, build_refresh_command, hydrate_plan, parse_collected_content,
    parse_current_dashboard_json, CardContent, ExistingDashboardCard, HydratedPlanAction,
    PlanAction, RefreshSpec,
};
use dashbot::manifest::schema::{CardManifest, CardType};
use serde_json::{json, Value};

fn sample_manifest() -> CardManifest {
    let raw = json!({
        "schema_version": 1,
        "defaults": {
            "refresh_seconds": 60,
            "max_chart_rows": 15
        },
        "cards": [
            {
                "id": "prom-targets-up",
                "enabled": true,
                "title": "Prometheus Targets",
                "request": "How many Prometheus targets are up?",
                "type": "number",
                "layout": { "cols": 1, "rows": 1 },
                "source": { "kind": "prometheus", "mode": "targets" }
            },
            {
                "id": "local-disk-usage",
                "enabled": true,
                "title": "Disk Usage",
                "request": "Show disk usage across mounts",
                "type": "chart",
                "layout": { "cols": 2, "rows": 2 },
                "refresh": { "enabled": true, "every_seconds": 300 },
                "source": { "kind": "local", "collector": "disk_usage" },
                "format": { "chart_type": "bar", "unit": "%" }
            },
            {
                "id": "disabled-template",
                "enabled": false,
                "title": "Disabled Card",
                "request": "Should not be planned",
                "type": "text",
                "layout": { "cols": 2, "rows": 1 },
                "source": { "kind": "local", "collector": "system_summary" }
            },
            {
                "id": "static-summary",
                "enabled": true,
                "title": "Static Summary",
                "request": "Manual refresh only",
                "type": "text",
                "layout": { "cols": 2, "rows": 1 },
                "refresh": { "enabled": false },
                "source": { "kind": "local", "collector": "system_summary" }
            }
        ]
    });
    let m = CardManifest::parse_str(&raw.to_string()).unwrap();
    m.validate().unwrap();
    m
}

// ============================================================================
// 1. Fresh Plan (No Current Dashboard): Defaults, Overrides, Disabled Cards
// ============================================================================

#[test]
fn build_refresh_command_uses_resolved_binary_and_root_paths() {
    let cmd = build_refresh_command(
        Path::new("/opt/dashbot/dashbot"),
        Path::new("/opt/dashbot"),
        "local-disk-usage",
    );
    assert_eq!(
        cmd,
        "/opt/dashbot/dashbot --root /opt/dashbot collect --card local-disk-usage"
    );
}

#[test]
fn fresh_plan_emits_adds_for_enabled_cards_with_60s_default_and_custom_override() {
    let manifest = sample_manifest();
    let root = Path::new("/srv/monitoring/dashbot");
    let bin = Path::new("/srv/monitoring/dashbot/dashbot");

    let plan = build_plan(&manifest, root, bin, None);
    assert_eq!(plan.repo_root, root);
    assert_eq!(plan.binary_path, bin);
    // 3 enabled cards; `disabled-template` is skipped
    assert_eq!(plan.actions.len(), 3);

    // Card 0: omitted refresh defaults to 60s
    assert_eq!(
        plan.actions[0],
        PlanAction::Add {
            card_id: "prom-targets-up".to_string(),
            title: "Prometheus Targets".to_string(),
            request: "How many Prometheus targets are up?".to_string(),
            card_type: CardType::Number,
            cols: 1,
            rows: 1,
            refresh: Some(RefreshSpec {
                command: "/srv/monitoring/dashbot/dashbot --root /srv/monitoring/dashbot collect --card prom-targets-up".to_string(),
                every_seconds: 60,
            }),
            position: 0,
        }
    );

    // Card 1: custom every_seconds = 300
    assert_eq!(
        plan.actions[1],
        PlanAction::Add {
            card_id: "local-disk-usage".to_string(),
            title: "Disk Usage".to_string(),
            request: "Show disk usage across mounts".to_string(),
            card_type: CardType::Chart,
            cols: 2,
            rows: 2,
            refresh: Some(RefreshSpec {
                command: "/srv/monitoring/dashbot/dashbot --root /srv/monitoring/dashbot collect --card local-disk-usage".to_string(),
                every_seconds: 300,
            }),
            position: 1,
        }
    );

    // Card 2: refresh.enabled = false -> refresh omitted (None)
    assert_eq!(
        plan.actions[2],
        PlanAction::Add {
            card_id: "static-summary".to_string(),
            title: "Static Summary".to_string(),
            request: "Manual refresh only".to_string(),
            card_type: CardType::Text,
            cols: 2,
            rows: 1,
            refresh: None,
            position: 2,
        }
    );

    // JSON serialization uses OpenBot's exact camelCase `everySeconds` and `type`
    let serialized: Value = serde_json::to_value(&plan).unwrap();
    assert_eq!(serialized["actions"][0]["action"], "add");
    assert_eq!(serialized["actions"][0]["type"], "number");
    assert_eq!(serialized["actions"][0]["refresh"]["everySeconds"], 60);
    assert!(serialized["actions"][2].get("refresh").is_none());
}

// ============================================================================
// 2. Idempotent Diff Planning (No-Op, Update, Resize, Move, Remove) (AC-5)
// ============================================================================

#[test]
fn diff_plan_is_idempotent_when_current_dashboard_matches_manifest() {
    let manifest = sample_manifest();
    let root = Path::new("/opt/dashbot");
    let bin = Path::new("/opt/dashbot/dashbot");

    let current = vec![
        ExistingDashboardCard {
            id: "dash-1".to_string(),
            title: "Prometheus Targets".to_string(),
            request: Some("How many Prometheus targets are up?".to_string()),
            card_type: Some(CardType::Number),
            cols: 1,
            rows: 1,
            refresh: Some(RefreshSpec {
                command: build_refresh_command(bin, root, "prom-targets-up"),
                every_seconds: 60,
            }),
            position: Some(0),
        },
        ExistingDashboardCard {
            id: "dash-2".to_string(),
            title: "Disk Usage".to_string(),
            request: Some("Show disk usage across mounts".to_string()),
            card_type: Some(CardType::Chart),
            cols: 2,
            rows: 2,
            refresh: Some(RefreshSpec {
                command: build_refresh_command(bin, root, "local-disk-usage"),
                every_seconds: 300,
            }),
            position: Some(1),
        },
        ExistingDashboardCard {
            id: "dash-3".to_string(),
            title: "Static Summary".to_string(),
            request: Some("Manual refresh only".to_string()),
            card_type: Some(CardType::Text),
            cols: 2,
            rows: 1,
            refresh: None,
            position: Some(2),
        },
    ];

    let plan = build_plan(&manifest, root, bin, Some(&current));
    assert!(
        plan.actions.is_empty(),
        "idempotent diff must emit zero actions when dashboard matches manifest, got: {:?}",
        plan.actions
    );
}

#[test]
fn diff_plan_emits_update_resize_move_add_and_remove_without_touching_unrelated_cards() {
    let manifest = sample_manifest();
    let root = Path::new("/opt/dashbot");
    let bin = Path::new("/opt/dashbot/dashbot");

    let current = vec![
        // Unrelated non-DashBot user card -> must NOT be removed
        ExistingDashboardCard {
            id: "user-manual-card".to_string(),
            title: "My Personal Notes".to_string(),
            request: Some("Keep my notes".to_string()),
            card_type: Some(CardType::Text),
            cols: 1,
            rows: 1,
            refresh: None,
            position: Some(0),
        },
        // Managed card that was moved (pos 1 -> 0), resized (2x1 -> 1x1), and refresh changed (120 -> 60)
        ExistingDashboardCard {
            id: "dash-prom".to_string(),
            title: "Old Title".to_string(),
            request: Some("How many Prometheus targets are up?".to_string()),
            card_type: Some(CardType::Number),
            cols: 2,
            rows: 1,
            refresh: Some(RefreshSpec {
                command: build_refresh_command(bin, root, "prom-targets-up"),
                every_seconds: 120,
            }),
            position: Some(1),
        },
        // Managed card that is now disabled in manifest -> must emit Remove
        ExistingDashboardCard {
            id: "dash-disabled".to_string(),
            title: "Disabled Card".to_string(),
            request: Some("Should not be planned".to_string()),
            card_type: Some(CardType::Text),
            cols: 2,
            rows: 1,
            refresh: Some(RefreshSpec {
                command: build_refresh_command(bin, root, "disabled-template"),
                every_seconds: 60,
            }),
            position: Some(2),
        },
    ];

    let plan = build_plan(&manifest, root, bin, Some(&current));

    // Update emitted for dash-prom (title + everySeconds changed)
    assert!(plan.actions.iter().any(|a| matches!(
        a,
        PlanAction::Update { existing_id, card_id, .. }
            if existing_id == "dash-prom" && card_id == "prom-targets-up"
    )));

    // Resize emitted for dash-prom (cols 2->1)
    assert!(plan.actions.iter().any(|a| matches!(
        a,
        PlanAction::Resize { existing_id, card_id, cols: 1, rows: 1 }
            if existing_id == "dash-prom" && card_id == "prom-targets-up"
    )));

    // Move emitted for dash-prom (pos 1->0)
    assert!(plan.actions.iter().any(|a| matches!(
        a,
        PlanAction::Move { existing_id, card_id, position: 0 }
            if existing_id == "dash-prom" && card_id == "prom-targets-up"
    )));

    // Add emitted for missing enabled cards (`local-disk-usage` and `static-summary`)
    assert!(plan.actions.iter().any(|a| matches!(
        a,
        PlanAction::Add { card_id, .. } if card_id == "local-disk-usage"
    )));
    assert!(plan.actions.iter().any(|a| matches!(
        a,
        PlanAction::Add { card_id, .. } if card_id == "static-summary"
    )));

    // Remove emitted for `disabled-template`
    assert!(plan.actions.iter().any(|a| matches!(
        a,
        PlanAction::Remove { existing_id, card_id }
            if existing_id == "dash-disabled" && card_id == "disabled-template"
    )));

    // Unrelated user card is NOT removed
    assert!(!plan.actions.iter().any(|a| matches!(
        a,
        PlanAction::Remove { existing_id, .. } if existing_id == "user-manual-card"
    )));
}

// ============================================================================
// 3. Parsing Current Dashboard List JSON
// ============================================================================

#[test]
fn parse_current_dashboard_json_supports_array_and_wrapped_cards_object() {
    let card_json = json!({
        "id": "c-1",
        "title": "Prometheus Targets",
        "request": "How many targets?",
        "type": "number",
        "cols": 1,
        "rows": 1,
        "refresh": {
            "command": "/opt/dashbot/dashbot --root /opt/dashbot collect --card prom-targets-up",
            "everySeconds": 60
        },
        "position": 0
    });

    let from_array = parse_current_dashboard_json(&json!([card_json]).to_string())
        .expect("array format must parse");
    assert_eq!(from_array.len(), 1);
    assert_eq!(from_array[0].id, "c-1");

    let from_obj = parse_current_dashboard_json(&json!({ "cards": [card_json] }).to_string())
        .expect("wrapped `{ cards: [...] }` format must parse");
    assert_eq!(from_obj.len(), 1);
    assert_eq!(from_obj[0].refresh.as_ref().unwrap().every_seconds, 60);

    assert!(parse_current_dashboard_json("{ bad json").is_err());
}

// ============================================================================
// 4. Phase 2 Live Payload Hydration (`hydrate_plan`, DB-13, SPEC §10.4, AC-P2-5)
// ============================================================================

#[test]
fn parse_collected_content_splits_chart_number_caption_and_text() {
    let chart = parse_collected_content(CardType::Chart, "type: bar\nmount,Used\n/,40.0\n");
    assert_eq!(
        chart,
        CardContent {
            chart: Some("type: bar\nmount,Used\n/,40.0".to_string()),
            number: None,
            caption: None,
            text: None,
        }
    );

    let num_with_cap = parse_collected_content(CardType::Number, "6/6\ndocker services up\n");
    assert_eq!(
        num_with_cap,
        CardContent {
            chart: None,
            number: Some("6/6".to_string()),
            caption: Some("docker services up".to_string()),
            text: None,
        }
    );

    let num_only = parse_collected_content(CardType::Number, "42.5%\n");
    assert_eq!(
        num_only,
        CardContent {
            chart: None,
            number: Some("42.5%".to_string()),
            caption: None,
            text: None,
        }
    );

    let text = parse_collected_content(CardType::Text, "line 1\nline 2\n");
    assert_eq!(
        text,
        CardContent {
            chart: None,
            number: None,
            caption: None,
            text: Some("line 1\nline 2".to_string()),
        }
    );
}

#[test]
fn hydrate_plan_populates_add_and_update_and_preserves_resize_move_remove() {
    let manifest = sample_manifest();
    let root = Path::new("/opt/dashbot");
    let bin = Path::new("/opt/dashbot/dashbot");

    let current = vec![
        ExistingDashboardCard {
            id: "dash-prom".to_string(),
            title: "Old Title".to_string(),
            request: Some("How many Prometheus targets are up?".to_string()),
            card_type: Some(CardType::Number),
            cols: 2,
            rows: 1,
            refresh: Some(RefreshSpec {
                command: build_refresh_command(bin, root, "prom-targets-up"),
                every_seconds: 120,
            }),
            position: Some(1),
        },
        ExistingDashboardCard {
            id: "dash-disabled".to_string(),
            title: "Disabled Card".to_string(),
            request: Some("Should not be planned".to_string()),
            card_type: Some(CardType::Text),
            cols: 2,
            rows: 1,
            refresh: Some(RefreshSpec {
                command: build_refresh_command(bin, root, "disabled-template"),
                every_seconds: 60,
            }),
            position: Some(2),
        },
    ];

    let base_plan = build_plan(&manifest, root, bin, Some(&current));
    let mut collected_ids = Vec::new();
    let hydrated = hydrate_plan(base_plan, |card_id| -> Result<String, String> {
        collected_ids.push(card_id.to_string());
        match card_id {
            "prom-targets-up" => Ok("6/6\ndocker services up".to_string()),
            "local-disk-usage" => Ok("type: bar\nunit: %\nmount,Used\n/,42.0".to_string()),
            "static-summary" => Ok("Host: box\nUptime: 2d".to_string()),
            other => Err(format!("unexpected card `{other}`")),
        }
    })
    .expect("hydrate_plan must succeed");

    // Only Add and Update actions invoke collector
    assert_eq!(
        collected_ids,
        vec!["prom-targets-up", "local-disk-usage", "static-summary"]
    );

    let json_val: Value = serde_json::to_value(&hydrated).unwrap();
    let actions = json_val["actions"].as_array().unwrap();

    // Update carries flattened number + caption
    let update = actions
        .iter()
        .find(|a| a["action"] == "update" && a["card_id"] == "prom-targets-up")
        .expect("hydrated update action");
    assert_eq!(update["number"], "6/6");
    assert_eq!(update["caption"], "docker services up");
    assert!(update.get("chart").is_none() && update.get("text").is_none());

    // Add chart carries flattened chart string
    let add_chart = actions
        .iter()
        .find(|a| a["action"] == "add" && a["card_id"] == "local-disk-usage")
        .expect("hydrated chart add action");
    assert_eq!(add_chart["chart"], "type: bar\nunit: %\nmount,Used\n/,42.0");
    assert!(add_chart.get("number").is_none() && add_chart.get("text").is_none());

    // Add text carries flattened text string
    let add_text = actions
        .iter()
        .find(|a| a["action"] == "add" && a["card_id"] == "static-summary")
        .expect("hydrated text add action");
    assert_eq!(add_text["text"], "Host: box\nUptime: 2d");

    // Resize, Move, Remove pass through unchanged
    assert!(hydrated
        .actions
        .iter()
        .any(|a| matches!(a, HydratedPlanAction::Resize { .. })));
    assert!(hydrated
        .actions
        .iter()
        .any(|a| matches!(a, HydratedPlanAction::Move { .. })));
    assert!(hydrated
        .actions
        .iter()
        .any(|a| matches!(a, HydratedPlanAction::Remove { .. })));
}

#[test]
fn hydrate_plan_propagates_collector_error() {
    let manifest = sample_manifest();
    let base_plan = build_plan(
        &manifest,
        Path::new("/opt/dashbot"),
        Path::new("/opt/dashbot/dashbot"),
        None,
    );
    let err = hydrate_plan(base_plan, |card_id| -> Result<String, String> {
        Err(format!("probe failed for {card_id}"))
    })
    .expect_err("collector error must abort hydration");
    assert!(err.contains("prom-targets-up"));
}
