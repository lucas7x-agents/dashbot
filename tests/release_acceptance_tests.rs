use std::fs;
use std::net::TcpListener;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;
use tempfile::TempDir;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn closed_local_url() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral port");
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    format!("http://127.0.0.1:{port}")
}

fn assert_static_x86_64_elf(path: &Path) {
    let bytes = fs::read(path).expect("read static binary");
    assert!(bytes.len() > 64, "binary is unexpectedly small");
    assert_eq!(&bytes[0..4], b"\x7fELF", "binary must be an ELF executable");
    assert_eq!(bytes[4], 2, "ELF class must be 64-bit (ELFCLASS64)");
    assert_eq!(bytes[5], 1, "ELF data must be little-endian (ELFDATA2LSB)");

    let e_machine = u16::from_le_bytes([bytes[18], bytes[19]]);
    assert_eq!(e_machine, 62, "ELF machine must be EM_X86_64 (62)");

    let e_phoff = u64::from_le_bytes(bytes[32..40].try_into().unwrap()) as usize;
    let e_phentsize = u16::from_le_bytes([bytes[54], bytes[55]]) as usize;
    let e_phnum = u16::from_le_bytes([bytes[56], bytes[57]]) as usize;

    assert!(e_phnum > 0 && e_phentsize >= 4, "invalid ELF program headers");
    for i in 0..e_phnum {
        let off = e_phoff + i * e_phentsize;
        let p_type = u32::from_le_bytes(bytes[off..off + 4].try_into().unwrap());
        // PT_INTERP == 3 means dynamically linked with a runtime loader (e.g. ld-linux.so)
        assert_ne!(
            p_type, 3,
            "binary must be statically linked (found PT_INTERP dynamic loader segment)"
        );
    }
}

fn collect_rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).expect("read dir") {
        let path = entry.expect("dir entry").path();
        if path.is_dir() {
            collect_rs_files(&path, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
            out.push(path);
        }
    }
}

#[test]
fn readme_exists_and_documents_five_step_setup_discovery_tuning_and_apply() {
    let readme_path = repo_root().join("README.md");
    assert!(
        readme_path.exists(),
        "README.md must exist at repository root: {}",
        readme_path.display()
    );

    let readme = fs::read_to_string(&readme_path).expect("read README.md");
    let lower = readme.to_ascii_lowercase();

    assert!(
        readme.len() >= 500,
        "README.md must provide complete repeatable setup, discovery, tuning, and apply instructions"
    );
    for required in [
        "x86_64-unknown-linux-musl",
        "cargo build --release --target x86_64-unknown-linux-musl",
        "config/dashbot.example.json",
        "config/dashbot.json",
        "discover",
        "catalog/discovery.md",
        "catalog/discovered.json",
        "manifest/cards.json",
        "validate --probe",
        "plan",
        "--current",
        "openbot.dashboard",
    ] {
        assert!(
            lower.contains(required),
            "README.md must document `{required}` per SPEC §8 & AC-6"
        );
    }
    assert!(
        lower.contains("60") && (lower.contains("zero ai") || lower.contains("0 ai")),
        "README.md must mention 60s default refresh and zero AI turns"
    );
}

#[test]
fn static_musl_binary_exists_is_static_elf_and_runs_from_relocated_directory() {
    let bin_path = repo_root().join("dashbot");
    assert!(
        bin_path.exists(),
        "static musl binary must exist at {} per SPEC §8 Step 1 & AC-6",
        bin_path.display()
    );

    let mode = fs::metadata(&bin_path).unwrap().permissions().mode();
    assert!(
        mode & 0o111 != 0,
        "dashbot binary must have executable permissions"
    );
    assert_static_x86_64_elf(&bin_path);

    // Relocate binary + minimal tracked config/manifest into a brand-new temp directory
    let tmp = TempDir::new().unwrap();
    let relocated_bin = tmp.path().join("dashbot");
    fs::copy(&bin_path, &relocated_bin).unwrap();
    fs::set_permissions(&relocated_bin, fs::Permissions::from_mode(0o755)).unwrap();

    fs::create_dir_all(tmp.path().join("config")).unwrap();
    fs::copy(
        repo_root().join("config/dashbot.example.json"),
        tmp.path().join("config/dashbot.example.json"),
    )
    .unwrap();

    fs::create_dir_all(tmp.path().join("manifest")).unwrap();
    fs::copy(
        repo_root().join("manifest/cards.json"),
        tmp.path().join("manifest/cards.json"),
    )
    .unwrap();

    // Run relocated binary without --root (must resolve relative to binary's parent dir)
    let out_val = Command::new(&relocated_bin)
        .arg("validate")
        .env_remove("PROMETHEUS_URL")
        .env_remove("DASHBOT_CONFIG")
        .env_remove("DASHBOT_ROOT")
        .output()
        .expect("run relocated dashbot validate");
    assert_eq!(
        out_val.status.code(),
        Some(0),
        "relocated validate failed: {}",
        String::from_utf8_lossy(&out_val.stderr)
    );

    let out_plan = Command::new(&relocated_bin)
        .arg("plan")
        .env_remove("PROMETHEUS_URL")
        .env_remove("DASHBOT_CONFIG")
        .env_remove("DASHBOT_ROOT")
        .output()
        .expect("run relocated dashbot plan");
    assert_eq!(
        out_plan.status.code(),
        Some(0),
        "relocated plan failed: {}",
        String::from_utf8_lossy(&out_plan.stderr)
    );
    let plan: Value = serde_json::from_slice(&out_plan.stdout).expect("plan JSON");
    assert_eq!(
        PathBuf::from(plan["repo_root"].as_str().unwrap()),
        tmp.path(),
        "relocated binary must resolve repo_root to its own parent directory"
    );

    // Run relocated discover with unreachable local Prometheus -> must still succeed and write catalog/
    let closed_url = closed_local_url();
    let out_disc = Command::new(&relocated_bin)
        .args(["--prometheus-url", &closed_url, "discover"])
        .env_remove("PROMETHEUS_URL")
        .env_remove("DASHBOT_CONFIG")
        .env_remove("DASHBOT_ROOT")
        .output()
        .expect("run relocated dashbot discover");
    assert_eq!(
        out_disc.status.code(),
        Some(0),
        "relocated discover failed: {}",
        String::from_utf8_lossy(&out_disc.stderr)
    );
    assert!(tmp.path().join("catalog/discovered.json").exists());
    assert!(tmp.path().join("catalog/DISCOVERY.md").exists());
}

#[test]
fn strict_scope_compliance_audit_ac7() {
    let cargo_toml = fs::read_to_string(repo_root().join("Cargo.toml")).expect("read Cargo.toml");
    let cargo_lower = cargo_toml.to_ascii_lowercase();

    for forbidden_crate in [
        "axum",
        "actix-web",
        "warp",
        "rocket",
        "tiny_http",
        "hyper",
        "openssl",
        "native-tls",
        "rustls",
        "sqlx",
        "rusqlite",
        "postgres",
        "redis",
        "lettre",
    ] {
        assert!(
            !cargo_lower.contains(forbidden_crate),
            "AC-7 violation: out-of-scope dependency `{forbidden_crate}` found in Cargo.toml"
        );
    }

    assert!(
        cargo_toml.contains("ureq") && cargo_toml.contains("default-features = false"),
        "AC-7 / SPEC §2: ureq must use default-features = false (plain HTTP/1.1 only)"
    );

    let mut rs_files = Vec::new();
    collect_rs_files(&repo_root().join("src"), &mut rs_files);
    assert!(!rs_files.is_empty(), "src/ must contain Rust source files");

    for file in rs_files {
        let content = fs::read_to_string(&file).expect("read source file");
        let lower = content.to_ascii_lowercase();
        assert!(
            !lower.contains("\"authorization\"") && !lower.contains("bearer "),
            "AC-7 violation: auth header logic found in {}",
            file.display()
        );
        assert!(
            !lower.contains("tcplistener::bind"),
            "AC-7 violation: HTTP/TCP server listener found in production source {}",
            file.display()
        );
    }
}

#[test]
fn repo_layout_matches_spec_section_3() {
    let root = repo_root();
    let required_files = [
        "README.md",
        ".gitignore",
        "Cargo.toml",
        "Cargo.lock",
        ".cargo/config.toml",
        "config/dashbot.example.json",
        "manifest/cards.json",
        "catalog/.gitkeep",
        "src/main.rs",
        "src/lib.rs",
        "src/cli.rs",
        "src/config.rs",
        "src/discovery/mod.rs",
        "src/discovery/local.rs",
        "src/discovery/prometheus.rs",
        "src/discovery/report.rs",
        "src/collectors/mod.rs",
        "src/collectors/local.rs",
        "src/collectors/prometheus.rs",
        "src/collectors/formatters.rs",
        "src/manifest/mod.rs",
        "src/manifest/schema.rs",
        "src/manifest/planner.rs",
    ];

    for rel in required_files {
        let path = root.join(rel);
        assert!(
            path.exists(),
            "SPEC §3 required repository file missing: {}",
            path.display()
        );
    }
}

// ============================================================================
// Phase 2 Release Acceptance Tests (DB-15, SPEC §1.1, §8, §10.3, §10.5, §10.6)
// ============================================================================

#[test]
fn phase2_readme_documents_curated_layout_with_content_agent_status_and_git_policy() {
    let readme = fs::read_to_string(repo_root().join("README.md")).expect("read README.md");
    let lower = readme.to_ascii_lowercase();

    for required in [
        "agent_status",
        "--with-content",
        "--kanban-cli",
        "node_exporter",
        "cadvisor",
        "gpl",
        "dev",
        "openbot-runtime",
    ] {
        assert!(
            lower.contains(required),
            "Phase 2 README.md must document `{required}` per SPEC §10.3, §10.5, §10.6 & AC-P2-6"
        );
    }
    assert!(
        lower.contains("26") && lower.contains("kpi"),
        "Phase 2 README.md must document the 26-card curated layout and top KPI strip"
    );
}

#[test]
fn phase2_static_musl_binary_supports_phase2_cli_and_curated_relocated_plan() {
    let bin_path = repo_root().join("dashbot");
    assert!(
        bin_path.exists(),
        "static musl binary must exist at {}",
        bin_path.display()
    );
    assert_static_x86_64_elf(&bin_path);

    // Ensure static binary was rebuilt with Phase 2 flags (--kanban-cli and plan --with-content)
    let help_root = Command::new(&bin_path)
        .arg("--help")
        .output()
        .expect("run dashbot --help");
    assert_eq!(help_root.status.code(), Some(0));
    let help_root_str = String::from_utf8_lossy(&help_root.stdout);
    assert!(
        help_root_str.contains("--kanban-cli"),
        "static musl binary must be rebuilt with Phase 2 --kanban-cli flag"
    );

    let help_plan = Command::new(&bin_path)
        .args(["plan", "--help"])
        .output()
        .expect("run dashbot plan --help");
    assert_eq!(help_plan.status.code(), Some(0));
    let help_plan_str = String::from_utf8_lossy(&help_plan.stdout);
    assert!(
        help_plan_str.contains("--with-content"),
        "static musl binary must be rebuilt with Phase 2 plan --with-content flag"
    );

    // Relocate binary + Phase 2 manifest into a clean directory and verify validate + 24-card plan
    let tmp = TempDir::new().unwrap();
    let relocated_bin = tmp.path().join("dashbot");
    fs::copy(&bin_path, &relocated_bin).unwrap();
    fs::set_permissions(&relocated_bin, fs::Permissions::from_mode(0o755)).unwrap();

    fs::create_dir_all(tmp.path().join("config")).unwrap();
    fs::copy(
        repo_root().join("config/dashbot.example.json"),
        tmp.path().join("config/dashbot.example.json"),
    )
    .unwrap();

    fs::create_dir_all(tmp.path().join("manifest")).unwrap();
    fs::copy(
        repo_root().join("manifest/cards.json"),
        tmp.path().join("manifest/cards.json"),
    )
    .unwrap();

    let out_val = Command::new(&relocated_bin)
        .arg("validate")
        .env_remove("PROMETHEUS_URL")
        .env_remove("DASHBOT_CONFIG")
        .env_remove("DASHBOT_ROOT")
        .output()
        .expect("run relocated Phase 2 validate");
    assert_eq!(
        out_val.status.code(),
        Some(0),
        "relocated Phase 2 validate failed: {}",
        String::from_utf8_lossy(&out_val.stderr)
    );

    let out_plan = Command::new(&relocated_bin)
        .arg("plan")
        .env_remove("PROMETHEUS_URL")
        .env_remove("DASHBOT_CONFIG")
        .env_remove("DASHBOT_ROOT")
        .output()
        .expect("run relocated Phase 2 plan");
    assert_eq!(
        out_plan.status.code(),
        Some(0),
        "relocated Phase 2 plan failed: {}",
        String::from_utf8_lossy(&out_plan.stderr)
    );

    let plan: Value = serde_json::from_slice(&out_plan.stdout).expect("plan JSON");
    assert_eq!(
        PathBuf::from(plan["repo_root"].as_str().unwrap()),
        tmp.path()
    );
    let actions = plan["actions"].as_array().unwrap();
    assert_eq!(
        actions.len(),
        26,
        "relocated Phase 2 plan must emit 26 add actions for the curated manifest (24 baseline + openbot-tasks-done-7d + openbot-tasks-done-all-time)"
    );
    for action in actions {
        assert_eq!(action["action"], "add");
        assert_eq!(action["refresh"]["everySeconds"], 60);
    }
}

#[test]
fn phase2_git_hygiene_and_gplv3_license_compliance_ac_p2_6() {
    let root = repo_root();

    // GPLv3 LICENSE file must exist
    let license_path = root.join("LICENSE");
    assert!(
        license_path.exists(),
        "AC-P2-6: GPLv3 LICENSE file must exist at {}",
        license_path.display()
    );
    let license = fs::read_to_string(&license_path).expect("read LICENSE");
    assert!(
        license.contains("GNU GENERAL PUBLIC LICENSE") && license.contains("Version 3"),
        "LICENSE must be GNU General Public License Version 3"
    );

    // Phase 2 agent_status collector module must exist
    assert!(
        root.join("src/collectors/agents.rs").exists(),
        "Phase 2 src/collectors/agents.rs must exist"
    );

    // Runtime artifacts must never be tracked by git
    let ls_files = Command::new("git")
        .args(["-C", root.to_str().unwrap(), "ls-files"])
        .output()
        .expect("run git ls-files");
    assert_eq!(ls_files.status.code(), Some(0));
    let tracked = String::from_utf8_lossy(&ls_files.stdout);
    for forbidden in [
        "config/dashbot.json",
        "catalog/discovered.json",
        "catalog/DISCOVERY.md",
    ] {
        assert!(
            !tracked.lines().any(|l| l.trim() == forbidden),
            "AC-P2-6 violation: runtime artifact `{forbidden}` must not be tracked in git"
        );
    }
}
