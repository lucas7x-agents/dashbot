# DashBot

**DashBot** is a portable, GitHub-versioned monitoring kit for OpenBot's built-in **Dashboard** tab (4-column grid, up to 60 cards). Compiled to a single static Linux binary (`x86_64-unknown-linux-musl`), it runs with zero runtime dependencies and keeps dashboard cards live through shell-driven auto-refresh (**60s default**, configurable per card, **zero AI turns**).

## Capabilities & Scope (v1)

- **Read-only discovery:** Catalogs readable local/system metrics (`/proc`, `statvfs`, cgroups, workspace) and all active scrape targets + exposed metrics from a local Docker-network Prometheus server (`http://prometheus:9090`, no authentication).
- **Declarative manifest:** Define card layout (`cols`/`rows` 1–4), collector bindings, and refresh intervals (`10`–`86400s`, default `60s`) in `manifest/cards.json`.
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

By default, DashBot uses `config/dashbot.example.json` (`prometheus_url: "http://prometheus:9090"`, `default_refresh_seconds: 60`, `http_timeout_seconds: 5`, `max_chart_rows: 15`).

If your local environment differs, copy the example config to a git-ignored local override:

```bash
cp config/dashbot.example.json config/dashbot.json
```

**Configuration precedence:**
1. CLI flags (`--prometheus-url`, `--config`, `--root`)
2. Environment variables (`PROMETHEUS_URL`, `DASHBOT_CONFIG`, `DASHBOT_ROOT`)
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
- Set `"enabled": true` on the cards you want deployed (up to `60` enabled cards).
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
# Initial apply plan
./dashbot plan

# Idempotent diff plan against existing cards exported from openbot.dashboard list
./dashbot plan --current dashboard_list.json
```

Apply the emitted `add` / `update` / `resize` / `move` / `remove` actions using OpenBot's built-in `openbot.dashboard` tool. Each card's `refresh` block runs `./dashbot --root <resolved_repo_root> collect --card <id>` on OpenBot's native shell scheduler (`everySeconds: 60` by default) with **zero AI turns**.

If OpenBot returns a nearest-fit grid size for a card, update its `layout` in `manifest/cards.json` and commit the change.

## Built-in Collectors

- **Local (`kind: "local"`):** `cpu_usage`, `load_average`, `memory_usage`, `disk_usage`, `uptime`, `network_io`, `socket_states`, `top_processes`, `system_summary`.
- **Prometheus (`kind: "prometheus"`):** `mode: "targets"`, `mode: "instant"`, `mode: "range"` (bounded summary points, `step >= 15s`).

## Exit Codes

- `0` — Success.
- `1` — Runtime or collector/data error (single-line diagnostic on `stderr`, no panics).
- `2` — Configuration, URL guardrail, or manifest schema validation error.

## Verification

```bash
cargo test
cargo build --release --target x86_64-unknown-linux-musl
```
