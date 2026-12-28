# DashBot

**DashBot** is a portable, GitHub-versioned monitoring kit for OpenBot's built-in **Dashboard** tab (4-column grid, up to 60 cards), licensed under **GNU GPLv3** (`LICENSE`). Compiled to a single static Linux binary (`x86_64-unknown-linux-musl`), it runs with zero runtime dependencies and keeps dashboard cards live through shell-driven auto-refresh (**60s default**, configurable per card, **zero AI turns**).

## Capabilities & Scope (v1 / Phase 2)

- **Read-only discovery:** Catalogs readable local/system metrics (`/proc`, `statvfs`, cgroups, workspace) and all active scrape targets + exposed metrics from a local Docker-network Prometheus server (`http://prometheus:9090`, no authentication).
- **Curated 26-card 4-column layout:** `manifest/cards.json` ships with **26 enabled cards** (packing cleanly into 4-column rows with **60s** refresh and **zero AI turns**) plus 2 disabled per-container `cAdvisor` templates:
  - **Top KPI strip (`kpi`):** 8 × `1×1` `number` cards across the top 2 rows (Host CPU, Host RAM, Host Disk, Docker Services, OpenBot Agents, Host 1m Load, Host Uptime, Data Stores).
  - **Category groups (`2×2` cards, `agents` tuned for readability):** `host` (CPU/RAM/disk/network via `node_exporter`), `docker` (Prometheus targets health & scrape latency), `agents` (`4×2` OpenBot agent roster, `2×2` Kanban pipeline, `1×1` Tasks Done (7d) with WoW delta, and `1×1` Tasks Done (All-Time) via `agent_status`), `databases` (Postgres & Redis), `proxy` (Traefik requests by service/status), and `openbot-runtime` (explicitly labeled OpenBot container summary & top processes).
- **Host vs. container sourcing:** All `kpi` and `host` cards query Prometheus `node_exporter` (never local container `/proc` or `statvfs`). Container-scoped local collectors live strictly in `openbot-runtime`. Per-container `cAdvisor` templates (`docker-containers-ram`, `docker-containers-cpu`) stay disabled until `cAdvisor` exposes per-container series on the host.
- **Strict OpenBot output contracts:** Supports `chart` (concise summary rows, `<= 20` rows, `<= 8` series, no markdown fences), `number` (1–2 lines), and `text` cards.
- **Explicit v1 out of scope:** Remote or authenticated Prometheus endpoints, multi-cluster federation, custom web UI/HTTP servers, alerting/notifications, and external time-series databases.

## Repeatable 5-Step Setup, Discovery, Tuning & Apply

### 1. Clone & Obtain the Static Binary

Clone this repository into your target install directory:

```bash
git clone <repo-url> <install_dir>
cd <install_dir>
```

Either copy a prebuilt static `x86_64-unknown-linux-musl` `dashbot` binary into `./dashbot` (`chmod +x ./dashbot`), or build from source:

```bash
cargo build --release --target x86_64-unknown-linux-musl
cp target/x86_64-unknown-linux-musl/release/dashbot ./dashbot
```

At runtime, `./dashbot` resolves `config/`, `manifest/`, and `catalog/` relative to `--root`, `DASHBOT_ROOT`, or the binary's parent directory—no host-specific paths are hardcoded.

### 2. Configure (Optional)

By default, DashBot uses `config/dashbot.example.json` (`prometheus_url: "http://prometheus:9090"`, `default_refresh_seconds: 60`, `http_timeout_seconds: 5`, `max_chart_rows: 15`, `kanban_cli_path`, `agents_dir`).

If your local environment differs, copy the example config to a git-ignored local override:

```bash
cp config/dashbot.example.json config/dashbot.json
```

**Configuration precedence:**
1. CLI flags (`--prometheus-url`, `--config`, `--root`, `--kanban-cli`)
2. Environment variables (`PROMETHEUS_URL`, `DASHBOT_CONFIG`, `DASHBOT_ROOT`, `DASHBOT_KANBAN_CLI`, `DASHBOT_AGENTS_DIR`)
3. Local override file (`config/dashbot.json`)
4. Built-in defaults (`config/dashbot.example.json`)

> **Guardrail:** `prometheus_url` must use plain `http://` with no embedded credentials (`user:pass@`).

### 3. Discover Available Metrics

Run read-only discovery against the local host and local Docker-network Prometheus:

```bash
./dashbot discover
```

This writes two files under `catalog/` (git-ignored):
- `catalog/DISCOVERY.md` — human-scannable inventory of local system metrics, active Prometheus scrape targets, and metrics grouped by Prometheus job (with prefix fallback if needed).
- `catalog/discovered.json` — structured machine-readable snapshot.

If Prometheus is unreachable, local discovery still succeeds and records the Prometheus error cleanly.

### 4. Select, Tune & Validate Cards

Review `catalog/DISCOVERY.md`, then edit `manifest/cards.json`:
- Enable or disable cards (up to `60` enabled cards; default curated manifest enables `26` cards).
- Tune `layout` (`cols`: `1..=4`, `rows`: `1..=4`) and `refresh.every_seconds` (defaults to `60`, bounds `10..=86400`).
- Validate schema guardrails and probe every enabled collector live:

```bash
./dashbot validate --probe
```

You can also test a single card's exact stdout payload directly:

```bash
./dashbot collect --card <card_id>
```

### 5. Plan & Apply to OpenBot Dashboard

Generate normalized `openbot.dashboard` payloads with resolved absolute binary and `--root` paths:

```bash
# Dry-run apply plan (structure + refresh commands only)
./dashbot plan

# Hydrated apply plan with live chart/number/text payloads for openbot.dashboard add/update
./dashbot plan --with-content

# Idempotent diff plan against existing cards exported from openbot.dashboard list
./dashbot plan --current dashboard_list.json --with-content
```

Apply the emitted `add` / `update` / `resize` / `move` / `remove` actions using OpenBot's built-in `openbot.dashboard` tool. Each card's `refresh` block runs `./dashbot --root <resolved_repo_root> collect --card <id>` on OpenBot's native shell scheduler (`everySeconds: 60` by default) with **zero AI turns**.

If OpenBot returns a nearest-fit grid size for a card, update its `layout` in `manifest/cards.json` and commit the change.

## Built-in Collectors

- **Local (`kind: "local"`):** `cpu_usage`, `load_average`, `memory_usage`, `disk_usage`, `uptime`, `network_io`, `socket_states`, `top_processes`, `system_summary`, `agent_status` (reads `<kanban_cli_path> board --json` with workspace fallback when `kanban` CLI is absent).
- **Prometheus (`kind: "prometheus"`):** `mode: "targets"`, `mode: "instant"`, `mode: "range"` (bounded summary points, `step >= 15s`).

## Git Workflow & License

- **License:** GNU General Public License v3.0 (`LICENSE`).
- **Branches:** `main` holds the stable baseline; all ongoing development happens on `dev` / `feat/*` branches and merges cleanly after QA + DevOps verification. Never commit runtime artifacts (`config/dashbot.json`, `catalog/discovered.json`, `catalog/DISCOVERY.md`) or compiled binaries (`dashbot`, `target/`).

## Exit Codes

- `0` — Success.
- `1` — Runtime or collector/data error (single-line diagnostic on `stderr`, no panics).
- `2` — Configuration, URL guardrail, or manifest schema validation error.

## Verification

```bash
cargo test
cargo build --release --target x86_64-unknown-linux-musl
```
