//! STDD QA_RED test suite for DB-01:
//! Rust crate scaffold, runtime config precedence, path-independent root resolution,
//! and local-HTTP no-auth URL guardrail.
//!
//! Spec references: SPEC §2, §3, §5.2 (URL Guardrail), AC-2, AC-6.
//!
//! Expected public API in `src/lib.rs` (`pub mod config;`) and `src/config.rs`:
//! - `pub const CONFIG_EXIT_CODE: i32 = 2;`
//! - `pub const DEFAULT_PROMETHEUS_URL: &str = "http://prometheus:9090";`
//! - `pub const DEFAULT_REFRESH_SECONDS: u32 = 60;`
//! - `pub const DEFAULT_HTTP_TIMEOUT_SECONDS: u64 = 5;`
//! - `pub const DEFAULT_MAX_CHART_ROWS: usize = 15;`
//! - `pub struct ConfigError` (implements `Debug`, `Display`, `std::error::Error`,
//!   and `pub fn exit_code(&self) -> i32` returning `2`)
//! - `pub struct CliOverrides { pub prometheus_url: Option<String>, pub config_path: Option<PathBuf>, pub root_dir: Option<PathBuf> }` (implements `Default`)
//! - `pub struct EnvOverrides { pub prometheus_url: Option<String>, pub config_path: Option<PathBuf>, pub root_dir: Option<PathBuf> }` (implements `Default`, plus `pub fn from_process_env() -> Self`)
//! - `pub struct AppConfig { pub root_dir: PathBuf, pub prometheus_url: String, pub default_refresh_seconds: u32, pub http_timeout_seconds: u64, pub max_chart_rows: usize }`
//!   - `AppConfig::load(cli: &CliOverrides, env: &EnvOverrides, fallback_root: &Path) -> Result<Self, ConfigError>`
//!   - `AppConfig::config_dir(&self) -> PathBuf`
//!   - `AppConfig::manifest_dir(&self) -> PathBuf`
//!   - `AppConfig::catalog_dir(&self) -> PathBuf`
//! - `pub fn validate_prometheus_url(raw: &str) -> Result<url::Url, ConfigError>`

use std::fs;
use std::path::{Path, PathBuf};

use dashbot::config::{
    validate_prometheus_url, AppConfig, CliOverrides, EnvOverrides, CONFIG_EXIT_CODE,
    DEFAULT_AGENTS_DIR, DEFAULT_HTTP_TIMEOUT_SECONDS, DEFAULT_KANBAN_CLI_PATH,
    DEFAULT_MAX_CHART_ROWS, DEFAULT_PROMETHEUS_URL, DEFAULT_REFRESH_SECONDS,
};
use serde_json::Value;
use tempfile::TempDir;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

// ============================================================================
// 1. Repository Scaffold & Build Configuration (SPEC §2, §3, AC-6)
// ============================================================================

#[test]
fn scaffold_required_files_exist() {
    let root = repo_root();
    let required_files = [
        "Cargo.toml",
        "Cargo.lock",
        ".cargo/config.toml",
        ".gitignore",
        "config/dashbot.example.json",
        "catalog/.gitkeep",
        "src/lib.rs",
        "src/config.rs",
    ];

    for rel in required_files {
        let path = root.join(rel);
        assert!(
            path.is_file(),
            "expected required DB-01 file to exist: {}",
            path.display()
        );
    }
}

#[test]
fn cargo_toml_matches_pure_rust_musl_spec() {
    let cargo_toml = fs::read_to_string(repo_root().join("Cargo.toml"))
        .expect("Cargo.toml must be readable");

    assert!(cargo_toml.contains("name = \"dashbot\""));
    assert!(cargo_toml.contains("edition = \"2021\""));

    // Core pure-Rust dependencies from SPEC §2
    for dep in ["clap", "serde", "serde_json", "ureq", "url", "chrono", "libc", "anyhow"] {
        assert!(
            cargo_toml.contains(dep),
            "Cargo.toml must declare dependency `{dep}`"
        );
    }

    // ureq must disable default features (plain HTTP/1.1, no TLS/OpenSSL)
    assert!(
        cargo_toml.contains("default-features = false"),
        "ureq must use `default-features = false` for plain HTTP / static musl"
    );

    // Size-optimized release profile from SPEC §2
    assert!(cargo_toml.contains("[profile.release]"));
    assert!(cargo_toml.contains("opt-level = \"z\""));
    assert!(cargo_toml.contains("lto = true"));
    assert!(cargo_toml.contains("strip = true"));
}

#[test]
fn cargo_config_sets_rust_lld_for_musl() {
    let content = fs::read_to_string(repo_root().join(".cargo/config.toml"))
        .expect(".cargo/config.toml must be readable");

    assert!(content.contains("[target.x86_64-unknown-linux-musl]"));
    assert!(content.contains("linker = \"rust-lld\""));
}

#[test]
fn gitignore_excludes_runtime_and_generated_files() {
    let content = fs::read_to_string(repo_root().join(".gitignore"))
        .expect(".gitignore must be readable");

    for entry in [
        "target/",
        "config/dashbot.json",
        "catalog/discovered.json",
        "catalog/DISCOVERY.md",
    ] {
        assert!(
            content.lines().any(|line| line.trim() == entry),
            ".gitignore must ignore `{entry}`"
        );
    }
}

#[test]
fn example_config_json_matches_builtin_defaults() {
    let content = fs::read_to_string(repo_root().join("config/dashbot.example.json"))
        .expect("config/dashbot.example.json must be readable");
    let json: Value =
        serde_json::from_str(&content).expect("config/dashbot.example.json must be valid JSON");

    assert_eq!(json["prometheus_url"], DEFAULT_PROMETHEUS_URL);
    assert_eq!(json["default_refresh_seconds"], DEFAULT_REFRESH_SECONDS);
    assert_eq!(json["http_timeout_seconds"], DEFAULT_HTTP_TIMEOUT_SECONDS);
    assert_eq!(json["max_chart_rows"], DEFAULT_MAX_CHART_ROWS);
    assert_eq!(json["kanban_cli_path"], DEFAULT_KANBAN_CLI_PATH);
    assert_eq!(json["agents_dir"], DEFAULT_AGENTS_DIR);
}

// ============================================================================
// 2. Built-in Defaults & Path-Independent Root Resolution (SPEC §2, §3, AC-6)
// ============================================================================

#[test]
fn load_uses_builtin_defaults_when_no_file_env_or_cli() {
    let tmp = TempDir::new().unwrap();
    let cfg = AppConfig::load(&CliOverrides::default(), &EnvOverrides::default(), tmp.path())
        .expect("loading with no config file must fall back to built-in defaults");

    assert_eq!(cfg.root_dir, tmp.path());
    assert_eq!(cfg.prometheus_url, "http://prometheus:9090");
    assert_eq!(cfg.default_refresh_seconds, 60);
    assert_eq!(cfg.http_timeout_seconds, 5);
    assert_eq!(cfg.max_chart_rows, 15);
    assert_eq!(cfg.config_dir(), tmp.path().join("config"));
    assert_eq!(cfg.manifest_dir(), tmp.path().join("manifest"));
    assert_eq!(cfg.catalog_dir(), tmp.path().join("catalog"));
}

#[test]
fn root_precedence_cli_over_env_over_fallback() {
    let fallback = TempDir::new().unwrap();
    let env_root = TempDir::new().unwrap();
    let cli_root = TempDir::new().unwrap();

    // Env beats fallback
    let env_only = EnvOverrides {
        root_dir: Some(env_root.path().to_path_buf()),
        ..Default::default()
    };
    let cfg_env = AppConfig::load(&CliOverrides::default(), &env_only, fallback.path()).unwrap();
    assert_eq!(cfg_env.root_dir, env_root.path());
    assert_eq!(cfg_env.catalog_dir(), env_root.path().join("catalog"));

    // CLI beats env and fallback
    let cli = CliOverrides {
        root_dir: Some(cli_root.path().to_path_buf()),
        ..Default::default()
    };
    let cfg_cli = AppConfig::load(&cli, &env_only, fallback.path()).unwrap();
    assert_eq!(cfg_cli.root_dir, cli_root.path());
    assert_eq!(cfg_cli.manifest_dir(), cli_root.path().join("manifest"));
}

// ============================================================================
// 3. Configuration Precedence: CLI > Env > config/dashbot.json > Defaults
// ============================================================================

fn write_json(path: &Path, body: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, body).unwrap();
}

#[test]
fn local_override_file_overrides_defaults() {
    let tmp = TempDir::new().unwrap();
    write_json(
        &tmp.path().join("config/dashbot.json"),
        r#"{
            "prometheus_url": "http://127.0.0.1:9091",
            "default_refresh_seconds": 30,
            "http_timeout_seconds": 8,
            "max_chart_rows": 12
        }"#,
    );

    let cfg = AppConfig::load(&CliOverrides::default(), &EnvOverrides::default(), tmp.path())
        .expect("valid config/dashbot.json must load");

    assert_eq!(cfg.prometheus_url, "http://127.0.0.1:9091");
    assert_eq!(cfg.default_refresh_seconds, 30);
    assert_eq!(cfg.http_timeout_seconds, 8);
    assert_eq!(cfg.max_chart_rows, 12);
}

#[test]
fn partial_override_file_retains_defaults_for_omitted_fields() {
    let tmp = TempDir::new().unwrap();
    write_json(
        &tmp.path().join("config/dashbot.json"),
        r#"{ "default_refresh_seconds": 120 }"#,
    );

    let cfg = AppConfig::load(&CliOverrides::default(), &EnvOverrides::default(), tmp.path())
        .expect("partial config/dashbot.json must merge with defaults");

    assert_eq!(cfg.prometheus_url, DEFAULT_PROMETHEUS_URL);
    assert_eq!(cfg.default_refresh_seconds, 120);
    assert_eq!(cfg.http_timeout_seconds, DEFAULT_HTTP_TIMEOUT_SECONDS);
    assert_eq!(cfg.max_chart_rows, DEFAULT_MAX_CHART_ROWS);
}

#[test]
fn env_prometheus_url_overrides_file_and_cli_overrides_env() {
    let tmp = TempDir::new().unwrap();
    write_json(
        &tmp.path().join("config/dashbot.json"),
        r#"{ "prometheus_url": "http://prom-file:9090" }"#,
    );

    let env = EnvOverrides {
        prometheus_url: Some("http://prom-env:9090".to_string()),
        ..Default::default()
    };
    let cfg_env = AppConfig::load(&CliOverrides::default(), &env, tmp.path()).unwrap();
    assert_eq!(cfg_env.prometheus_url, "http://prom-env:9090");

    let cli = CliOverrides {
        prometheus_url: Some("http://prom-cli:9090".to_string()),
        ..Default::default()
    };
    let cfg_cli = AppConfig::load(&cli, &env, tmp.path()).unwrap();
    assert_eq!(cfg_cli.prometheus_url, "http://prom-cli:9090");
}

#[test]
fn explicit_config_path_precedence_cli_over_env_over_default_location() {
    let tmp = TempDir::new().unwrap();
    write_json(
        &tmp.path().join("config/dashbot.json"),
        r#"{ "default_refresh_seconds": 45 }"#,
    );
    let env_cfg_path = tmp.path().join("custom_env.json");
    write_json(&env_cfg_path, r#"{ "default_refresh_seconds": 90 }"#);

    let cli_cfg_path = tmp.path().join("custom_cli.json");
    write_json(&cli_cfg_path, r#"{ "default_refresh_seconds": 150 }"#);

    let env = EnvOverrides {
        config_path: Some(env_cfg_path),
        ..Default::default()
    };
    let cfg_from_env = AppConfig::load(&CliOverrides::default(), &env, tmp.path()).unwrap();
    assert_eq!(cfg_from_env.default_refresh_seconds, 90);

    let cli = CliOverrides {
        config_path: Some(cli_cfg_path),
        ..Default::default()
    };
    let cfg_from_cli = AppConfig::load(&cli, &env, tmp.path()).unwrap();
    assert_eq!(cfg_from_cli.default_refresh_seconds, 150);
}

#[test]
fn missing_explicit_config_file_returns_config_error_exit_code_2() {
    let tmp = TempDir::new().unwrap();
    let cli = CliOverrides {
        config_path: Some(tmp.path().join("does-not-exist.json")),
        ..Default::default()
    };

    let err = AppConfig::load(&cli, &EnvOverrides::default(), tmp.path())
        .expect_err("explicit --config path that does not exist must fail");
    assert_eq!(err.exit_code(), CONFIG_EXIT_CODE);
    assert!(!err.to_string().is_empty());
}

#[test]
fn malformed_config_json_returns_config_error_exit_code_2() {
    let tmp = TempDir::new().unwrap();
    write_json(&tmp.path().join("config/dashbot.json"), "{ not valid json");

    let err = AppConfig::load(&CliOverrides::default(), &EnvOverrides::default(), tmp.path())
        .expect_err("malformed JSON must return ConfigError");
    assert_eq!(err.exit_code(), CONFIG_EXIT_CODE);
}

// ============================================================================
// 4. Local-HTTP No-Auth URL Guardrail (SPEC §5.2, AC-2)
// ============================================================================

#[test]
fn validate_prometheus_url_accepts_valid_plain_http_urls() {
    for raw in [
        "http://prometheus:9090",
        "http://127.0.0.1:9090",
        "http://localhost:9090",
        "http://10.0.0.5:9090/prom",
        "http://prometheus:9090/",
    ] {
        let parsed = validate_prometheus_url(raw)
            .unwrap_or_else(|e| panic!("expected `{raw}` to be accepted, got: {e}"));
        assert_eq!(parsed.scheme(), "http");
        assert!(parsed.username().is_empty());
        assert!(parsed.password().is_none());
    }
}

#[test]
fn validate_prometheus_url_rejects_non_http_schemes_with_exit_code_2() {
    for raw in [
        "https://prometheus:9090",
        "https://localhost:9090",
        "ftp://prometheus:9090",
        "file:///etc/passwd",
        "ws://prometheus:9090",
    ] {
        let err = validate_prometheus_url(raw)
            .expect_err(&format!("non-http URL `{raw}` must be rejected"));
        assert_eq!(err.exit_code(), CONFIG_EXIT_CODE);
        assert!(
            err.to_string().to_lowercase().contains("http"),
            "error for `{raw}` should explain http-only guardrail: {err}"
        );
    }
}

#[test]
fn validate_prometheus_url_rejects_embedded_credentials_with_exit_code_2() {
    for raw in [
        "http://user:pass@prometheus:9090",
        "http://admin@prometheus:9090",
        "http://:secret@prometheus:9090",
        "http://token:x@127.0.0.1:9090",
    ] {
        let err = validate_prometheus_url(raw)
            .expect_err(&format!("credentialed URL `{raw}` must be rejected"));
        assert_eq!(err.exit_code(), CONFIG_EXIT_CODE);
    }
}

#[test]
fn validate_prometheus_url_rejects_malformed_or_hostless_urls() {
    for raw in ["", "prometheus:9090", "http://", "not a url"] {
        let err = validate_prometheus_url(raw)
            .expect_err(&format!("malformed URL `{raw}` must be rejected"));
        assert_eq!(err.exit_code(), CONFIG_EXIT_CODE);
    }
}

#[test]
fn load_enforces_url_guardrail_from_cli_env_and_file() {
    let tmp = TempDir::new().unwrap();

    // From CLI
    let cli = CliOverrides {
        prometheus_url: Some("https://prometheus:9090".to_string()),
        ..Default::default()
    };
    let err = AppConfig::load(&cli, &EnvOverrides::default(), tmp.path()).unwrap_err();
    assert_eq!(err.exit_code(), CONFIG_EXIT_CODE);

    // From Env
    let env = EnvOverrides {
        prometheus_url: Some("http://user:pass@prometheus:9090".to_string()),
        ..Default::default()
    };
    let err = AppConfig::load(&CliOverrides::default(), &env, tmp.path()).unwrap_err();
    assert_eq!(err.exit_code(), CONFIG_EXIT_CODE);

    // From File
    write_json(
        &tmp.path().join("config/dashbot.json"),
        r#"{ "prometheus_url": "https://remote-prom.example.com" }"#,
    );
    let err = AppConfig::load(&CliOverrides::default(), &EnvOverrides::default(), tmp.path())
        .unwrap_err();
    assert_eq!(err.exit_code(), CONFIG_EXIT_CODE);
}

// ============================================================================
// 5. Numeric Config Guardrails (SPEC §2, §6.1)
// ============================================================================

#[test]
fn load_rejects_out_of_bounds_numeric_settings_with_exit_code_2() {
    let cases = [
        r#"{ "default_refresh_seconds": 9 }"#,
        r#"{ "default_refresh_seconds": 86401 }"#,
        r#"{ "http_timeout_seconds": 0 }"#,
        r#"{ "max_chart_rows": 0 }"#,
        r#"{ "max_chart_rows": 21 }"#,
    ];

    for body in cases {
        let tmp = TempDir::new().unwrap();
        write_json(&tmp.path().join("config/dashbot.json"), body);
        let err = AppConfig::load(&CliOverrides::default(), &EnvOverrides::default(), tmp.path())
            .expect_err(&format!("invalid config `{body}` must be rejected"));
        assert_eq!(err.exit_code(), CONFIG_EXIT_CODE);
    }
}

#[test]
fn load_accepts_boundary_numeric_settings() {
    let tmp = TempDir::new().unwrap();
    write_json(
        &tmp.path().join("config/dashbot.json"),
        r#"{
            "default_refresh_seconds": 10,
            "http_timeout_seconds": 1,
            "max_chart_rows": 20
        }"#,
    );
    let cfg = AppConfig::load(&CliOverrides::default(), &EnvOverrides::default(), tmp.path())
        .expect("boundary minimum/maximum valid settings must pass");
    assert_eq!(cfg.default_refresh_seconds, 10);
    assert_eq!(cfg.http_timeout_seconds, 1);
    assert_eq!(cfg.max_chart_rows, 20);

    let tmp_max = TempDir::new().unwrap();
    write_json(
        &tmp_max.path().join("config/dashbot.json"),
        r#"{ "default_refresh_seconds": 86400, "max_chart_rows": 1 }"#,
    );
    let cfg_max =
        AppConfig::load(&CliOverrides::default(), &EnvOverrides::default(), tmp_max.path())
            .expect("upper refresh boundary 86400 and min max_chart_rows 1 must pass");
    assert_eq!(cfg_max.default_refresh_seconds, 86400);
    assert_eq!(cfg_max.max_chart_rows, 1);
}

// ============================================================================
// 6. Phase 2 Kanban CLI & Agents Dir Config Precedence (DB-11, SPEC §10.4)
// ============================================================================

#[test]
fn phase2_kanban_cli_and_agents_dir_defaults_and_precedence() {
    let tmp = TempDir::new().unwrap();

    // Built-in defaults
    let cfg_default =
        AppConfig::load(&CliOverrides::default(), &EnvOverrides::default(), tmp.path()).unwrap();
    assert_eq!(
        cfg_default.kanban_cli_path,
        PathBuf::from(DEFAULT_KANBAN_CLI_PATH)
    );
    assert_eq!(cfg_default.agents_dir, PathBuf::from(DEFAULT_AGENTS_DIR));

    // File overrides defaults
    write_json(
        &tmp.path().join("config/dashbot.json"),
        r#"{
            "kanban_cli_path": "/opt/file/kanban",
            "agents_dir": "/opt/file/agents"
        }"#,
    );
    let cfg_file =
        AppConfig::load(&CliOverrides::default(), &EnvOverrides::default(), tmp.path()).unwrap();
    assert_eq!(cfg_file.kanban_cli_path, PathBuf::from("/opt/file/kanban"));
    assert_eq!(cfg_file.agents_dir, PathBuf::from("/opt/file/agents"));

    // Env overrides file
    let env = EnvOverrides {
        kanban_cli_path: Some(PathBuf::from("/opt/env/kanban")),
        agents_dir: Some(PathBuf::from("/opt/env/agents")),
        ..Default::default()
    };
    let cfg_env = AppConfig::load(&CliOverrides::default(), &env, tmp.path()).unwrap();
    assert_eq!(cfg_env.kanban_cli_path, PathBuf::from("/opt/env/kanban"));
    assert_eq!(cfg_env.agents_dir, PathBuf::from("/opt/env/agents"));

    // CLI overrides env for kanban_cli_path
    let cli = CliOverrides {
        kanban_cli_path: Some(PathBuf::from("/opt/cli/kanban")),
        ..Default::default()
    };
    let cfg_cli = AppConfig::load(&cli, &env, tmp.path()).unwrap();
    assert_eq!(cfg_cli.kanban_cli_path, PathBuf::from("/opt/cli/kanban"));
    assert_eq!(cfg_cli.agents_dir, PathBuf::from("/opt/env/agents"));
}

#[test]
fn phase2_rejects_empty_kanban_cli_path_or_agents_dir() {
    let tmp = TempDir::new().unwrap();
    write_json(
        &tmp.path().join("config/dashbot.json"),
        r#"{ "kanban_cli_path": "   " }"#,
    );
    let err = AppConfig::load(&CliOverrides::default(), &EnvOverrides::default(), tmp.path())
        .expect_err("blank kanban_cli_path must fail");
    assert_eq!(err.exit_code(), CONFIG_EXIT_CODE);

    let tmp2 = TempDir::new().unwrap();
    write_json(
        &tmp2.path().join("config/dashbot.json"),
        r#"{ "agents_dir": "" }"#,
    );
    let err2 = AppConfig::load(&CliOverrides::default(), &EnvOverrides::default(), tmp2.path())
        .expect_err("blank agents_dir must fail");
    assert_eq!(err2.exit_code(), CONFIG_EXIT_CODE);
}
