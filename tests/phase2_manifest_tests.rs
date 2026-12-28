//! STDD QA_RED test suite for DB-14:
//! Curated Phase 2 4-column `manifest/cards.json` (top KPIs, host/docker/agents/DB/proxy/container
//! categories, 60s refresh, strict host vs container sourcing, disabled cAdvisor templates).
//!
//! Spec references: SPEC §10.1, §10.2, §10.6, AC-P2-1, AC-P2-2, AC-P2-4.

use std::path::PathBuf;

use dashbot::manifest::schema::{
    CardManifest, CardSource, CardType, ChartType, PrometheusMode, MAX_ENABLED_CARDS,
};

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn load_manifest() -> CardManifest {
    let path = repo_root().join("manifest/cards.json");
    CardManifest::load_file(&path).expect("manifest/cards.json must parse and validate cleanly")
}

#[test]
fn phase2_manifest_has_24_enabled_cards_in_curated_order_plus_2_disabled_templates() {
    let manifest = load_manifest();

    let enabled: Vec<_> = manifest.cards.iter().filter(|c| c.enabled).collect();
    let disabled: Vec<_> = manifest.cards.iter().filter(|c| !c.enabled).collect();

    assert_eq!(
        enabled.len(),
        26,
        "SPEC §10.1 + DB-18/DB-20 requires 26 enabled curated cards (24 baseline + openbot-tasks-done-7d + openbot-tasks-done-all-time)"
    );
    assert!(enabled.len() <= MAX_ENABLED_CARDS);
    assert_eq!(
        disabled.len(),
        2,
        "SPEC §10.1 requires 2 disabled per-container cAdvisor templates"
    );

    let expected_enabled: &[(&str, &str, u8, u8, CardType)] = &[
        // Rows 1-2: Top KPI strip (8 x 1x1 number cards)
        ("kpi-host-cpu", "kpi", 1, 1, CardType::Number),
        ("kpi-host-ram", "kpi", 1, 1, CardType::Number),
        ("kpi-host-disk", "kpi", 1, 1, CardType::Number),
        ("kpi-docker-services", "kpi", 1, 1, CardType::Number),
        ("kpi-openbot-agents", "kpi", 1, 1, CardType::Number),
        ("kpi-host-load", "kpi", 1, 1, CardType::Number),
        ("kpi-host-uptime", "kpi", 1, 1, CardType::Number),
        ("kpi-data-stores", "kpi", 1, 1, CardType::Number),
        // Rows 3-18: Category groups (16 x 2x2 cards)
        ("host-cpu-trend", "host", 2, 2, CardType::Chart),
        ("host-ram-trend", "host", 2, 2, CardType::Chart),
        ("host-disk-mounts", "host", 2, 2, CardType::Chart),
        ("host-network-rx-tx", "host", 2, 2, CardType::Chart),
        ("docker-targets-health", "docker", 2, 2, CardType::Text),
        ("docker-scrape-duration", "docker", 2, 2, CardType::Chart),
        ("openbot-agent-roster", "agents", 4, 2, CardType::Text),
        ("openbot-kanban-pipeline", "agents", 2, 2, CardType::Chart),
        ("openbot-tasks-done-7d", "agents", 1, 1, CardType::Number),
        ("openbot-tasks-done-all-time", "agents", 1, 1, CardType::Number),
        ("postgres-db-sizes", "databases", 2, 2, CardType::Chart),
        ("postgres-connections", "databases", 2, 2, CardType::Chart),
        ("redis-memory-trend", "databases", 2, 2, CardType::Chart),
        ("redis-ops-rate", "databases", 2, 2, CardType::Chart),
        ("traefik-requests-by-service", "proxy", 2, 2, CardType::Chart),
        ("traefik-requests-by-status", "proxy", 2, 2, CardType::Chart),
        ("openbot-container-summary", "openbot-runtime", 2, 2, CardType::Text),
        ("openbot-top-processes", "openbot-runtime", 2, 2, CardType::Chart),
    ];

    for (idx, (id, cat, cols, rows, ctype)) in expected_enabled.iter().enumerate() {
        let card = enabled[idx];
        assert_eq!(card.id, *id, "unexpected card id at enabled position {idx}");
        assert_eq!(
            card.category.as_deref(),
            Some(*cat),
            "card `{id}` must have category `{cat}`"
        );
        assert_eq!(
            (card.layout.cols, card.layout.rows),
            (*cols, *rows),
            "card `{id}` must have layout {cols}x{rows}"
        );
        assert_eq!(card.card_type, *ctype, "card `{id}` has unexpected type");
    }

    let disabled_ids: Vec<&str> = disabled.iter().map(|c| c.id.as_str()).collect();
    assert!(disabled_ids.contains(&"docker-containers-ram"));
    assert!(disabled_ids.contains(&"docker-containers-cpu"));
}

#[test]
fn phase2_four_column_grid_packs_cleanly_and_uses_60s_refresh() {
    let manifest = load_manifest();
    let enabled: Vec<_> = manifest.cards.iter().filter(|c| c.enabled).collect();
    assert!(!enabled.is_empty(), "enabled cards must not be empty");

    // Every enabled card uses 60s auto-refresh with refresh enabled
    for card in &enabled {
        assert!(
            card.is_refresh_enabled(),
            "enabled card `{}` must have refresh enabled",
            card.id
        );
        assert_eq!(
            card.effective_refresh_seconds(&manifest.defaults),
            60,
            "enabled card `{}` must use 60s default refresh per AC-P2-4",
            card.id
        );
    }

    // Category sequence invariant: KPI first, then host -> docker -> agents -> databases -> proxy -> openbot-runtime
    let expected_order = [
        "kpi",
        "host",
        "docker",
        "agents",
        "databases",
        "proxy",
        "openbot-runtime",
    ];
    let mut seen_order: Vec<&str> = Vec::new();
    for card in &enabled {
        let cat = card
            .category
            .as_deref()
            .unwrap_or_else(|| panic!("enabled card `{}` must set category", card.id));
        if seen_order.last().copied() != Some(cat) {
            seen_order.push(cat);
        }
    }
    assert_eq!(seen_order, expected_order);

    // Every category group packs cleanly into full 4-column rows without ragged gaps
    for cat in expected_order {
        let group: Vec<_> = enabled
            .iter()
            .filter(|c| c.category.as_deref() == Some(cat))
            .collect();
        let mut row_cols: u8 = 0;
        for card in group {
            assert!(
                row_cols + card.layout.cols <= 4,
                "category `{cat}` card `{}` overflows 4-column row",
                card.id
            );
            row_cols += card.layout.cols;
            if row_cols == 4 {
                row_cols = 0;
            }
        }
        assert_eq!(
            row_cols, 0,
            "category `{cat}` must pack into complete 4-column rows (remainder {row_cols})"
        );
    }
}

#[test]
fn phase2_strict_host_vs_container_metric_sourcing_ac_p2_1() {
    let manifest = load_manifest();
    let enabled: Vec<_> = manifest.cards.iter().filter(|c| c.enabled).collect();
    assert!(!enabled.is_empty());

    let host_kpi_ids = [
        "kpi-host-cpu",
        "kpi-host-ram",
        "kpi-host-disk",
        "kpi-host-load",
        "kpi-host-uptime",
    ];

    for card in &enabled {
        let is_host_card =
            host_kpi_ids.contains(&card.id.as_str()) || card.category.as_deref() == Some("host");
        if is_host_card {
            match &card.source {
                CardSource::Prometheus { query, .. } => {
                    let q = query.as_deref().unwrap_or("");
                    assert!(
                        q.contains("node_"),
                        "host card `{}` must query node_exporter (`node_*`) metrics, got `{q}`",
                        card.id
                    );
                }
                CardSource::Local { .. } => {
                    panic!(
                        "AC-P2-1 violation: host card `{}` must NOT use local container collector",
                        card.id
                    );
                }
            }
        }

        // Non-agent_status local collectors must stay isolated in `openbot-runtime` with explicit OpenBot Container title
        if let CardSource::Local { collector, .. } = &card.source {
            if collector != "agent_status" {
                assert_eq!(
                    card.category.as_deref(),
                    Some("openbot-runtime"),
                    "local container card `{}` must be in `openbot-runtime` category",
                    card.id
                );
                assert!(
                    card.title.to_ascii_lowercase().contains("openbot container"),
                    "local container card `{}` title must explicitly include \"OpenBot Container\", got `{}`",
                    card.id,
                    card.title
                );
            }
        }
    }
}

#[test]
fn phase2_docker_health_and_disabled_cadvisor_templates_ac_p2_2() {
    let manifest = load_manifest();

    let by_id = |id: &str| {
        manifest
            .cards
            .iter()
            .find(|c| c.id == id)
            .unwrap_or_else(|| panic!("missing required card `{id}`"))
    };

    // kpi-docker-services -> Prometheus targets
    let kpi_docker = by_id("kpi-docker-services");
    assert!(kpi_docker.enabled);
    assert!(matches!(
        kpi_docker.source,
        CardSource::Prometheus {
            mode: PrometheusMode::Targets,
            ..
        }
    ));

    // docker-targets-health -> Prometheus targets text
    let targets_health = by_id("docker-targets-health");
    assert!(targets_health.enabled);
    assert_eq!(targets_health.card_type, CardType::Text);
    assert!(matches!(
        targets_health.source,
        CardSource::Prometheus {
            mode: PrometheusMode::Targets,
            ..
        }
    ));

    // docker-scrape-duration -> Prometheus instant scrape_duration_seconds bar chart
    let scrape_dur = by_id("docker-scrape-duration");
    assert!(scrape_dur.enabled);
    assert_eq!(
        scrape_dur.format.as_ref().and_then(|f| f.chart_type),
        Some(ChartType::Bar)
    );
    match &scrape_dur.source {
        CardSource::Prometheus {
            mode: PrometheusMode::Instant,
            query,
            label_key,
            ..
        } => {
            assert!(query
                .as_deref()
                .unwrap_or("")
                .contains("scrape_duration_seconds"));
            assert_eq!(label_key.as_deref(), Some("job"));
        }
        other => panic!("unexpected source for docker-scrape-duration: {other:?}"),
    }

    // Disabled cAdvisor templates
    for (id, metric_substr) in [
        ("docker-containers-ram", "container_memory_working_set_bytes"),
        ("docker-containers-cpu", "container_cpu_usage_seconds_total"),
    ] {
        let tpl = by_id(id);
        assert!(
            !tpl.enabled,
            "cAdvisor template `{id}` must remain disabled until DevOps fixes per-container discovery"
        );
        match &tpl.source {
            CardSource::Prometheus {
                mode: PrometheusMode::Instant,
                query,
                label_key,
                ..
            } => {
                assert!(query.as_deref().unwrap_or("").contains(metric_substr));
                assert_eq!(label_key.as_deref(), Some("name"));
            }
            other => panic!("unexpected source for `{id}`: {other:?}"),
        }
    }
}

#[test]
fn phase2_agent_cards_wire_agent_status_collector() {
    let manifest = load_manifest();
    let by_id = |id: &str| {
        manifest
            .cards
            .iter()
            .find(|c| c.id == id)
            .unwrap_or_else(|| panic!("missing required agent card `{id}`"))
    };

    for id in [
        "kpi-openbot-agents",
        "openbot-agent-roster",
        "openbot-kanban-pipeline",
        "openbot-tasks-done-7d",
        "openbot-tasks-done-all-time",
    ] {
        let card = by_id(id);
        assert!(card.enabled);
        match &card.source {
            CardSource::Local { collector, params } => {
                assert_eq!(collector, "agent_status");
                if id == "openbot-kanban-pipeline" {
                    assert_eq!(
                        params
                            .as_ref()
                            .and_then(|p| p.get("view"))
                            .and_then(|v| v.as_str()),
                        Some("pipeline")
                    );
                } else if id == "openbot-tasks-done-7d" {
                    assert_eq!(
                        params
                            .as_ref()
                            .and_then(|p| p.get("view"))
                            .and_then(|v| v.as_str()),
                        Some("done_7d")
                    );
                } else if id == "openbot-tasks-done-all-time" {
                    assert_eq!(
                        params
                            .as_ref()
                            .and_then(|p| p.get("view"))
                            .and_then(|v| v.as_str()),
                        Some("done_all_time")
                    );
                }
            }
            other => panic!("expected local agent_status source for `{id}`, got {other:?}"),
        }
    }
}
