use std::collections::BTreeMap;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use chrono::DateTime;
use serde_json::Value;
use url::Url;

use crate::collectors::formatters::{
    format_chart, format_gauge, format_number_text, format_number_value, format_text,
    ChartOptions, ChartRow, FormatError, HARD_MAX_CHART_ROWS, HARD_MAX_CHART_SERIES,
};
use crate::config::validate_prometheus_url;
use crate::manifest::schema::{
    CardDefinition, CardFormat, CardSource, CardType, ChartType, PrometheusMode,
};

pub fn compute_range_step(window_seconds: u64, points: usize) -> u64 {
    let clamped = points.clamp(2, 20);
    let intervals = (clamped - 1) as u64;
    (window_seconds / intervals).max(15)
}

fn build_endpoint(base: &Url, path: &str, query_pairs: &[(&str, String)]) -> String {
    let mut url = base.clone();
    let base_path = url.path().trim_end_matches('/');
    url.set_path(&format!("{base_path}{path}"));
    url.set_query(None);
    {
        let mut qp = url.query_pairs_mut();
        for (k, v) in query_pairs {
            qp.append_pair(k, v);
        }
    }
    url.to_string()
}

fn fetch_json(agent: &ureq::Agent, url: &str) -> Result<Value, FormatError> {
    let resp = agent
        .get(url)
        .call()
        .map_err(|err| FormatError::new(format!("prometheus request failed: {err}")))?;
    let body = resp
        .into_string()
        .map_err(|err| FormatError::new(format!("failed to read prometheus response: {err}")))?;
    let val: Value = serde_json::from_str(&body)
        .map_err(|err| FormatError::new(format!("failed to parse prometheus JSON: {err}")))?;
    if let Some(status) = val.get("status").and_then(Value::as_str) {
        if status != "success" {
            let msg = val
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("unknown prometheus API error");
            return Err(FormatError::new(format!("prometheus error: {msg}")));
        }
    }
    Ok(val)
}

fn parse_prom_value(raw: &Value) -> Option<f64> {
    let num = if let Some(s) = raw.as_str() {
        s.parse::<f64>().ok()?
    } else {
        raw.as_f64()?
    };
    if num.is_finite() {
        Some(num)
    } else {
        None
    }
}

fn extract_label(metric: Option<&Value>, label_key: Option<&str>, fallback: &str) -> String {
    let Some(obj) = metric.and_then(Value::as_object) else {
        return fallback.to_string();
    };
    if let Some(key) = label_key {
        if let Some(v) = obj.get(key).and_then(Value::as_str) {
            if !v.is_empty() {
                return v.to_string();
            }
        }
    }
    for key in ["job", "instance", "name", "__name__"] {
        if let Some(v) = obj.get(key).and_then(Value::as_str) {
            if !v.is_empty() {
                return v.to_string();
            }
        }
    }
    fallback.to_string()
}

fn chart_options(
    fmt: Option<&CardFormat>,
    default_type: ChartType,
    default_decimals: u8,
) -> ChartOptions {
    ChartOptions {
        chart_type: fmt.and_then(|f| f.chart_type).unwrap_or(default_type),
        unit: fmt.and_then(|f| f.unit.clone()),
        stacked: fmt.and_then(|f| f.stacked).unwrap_or(false),
        horizontal: fmt.and_then(|f| f.horizontal).unwrap_or(false),
        max_rows: fmt
            .and_then(|f| f.max_rows)
            .unwrap_or(HARD_MAX_CHART_ROWS)
            .min(HARD_MAX_CHART_ROWS),
        max_series: fmt
            .and_then(|f| f.max_series)
            .unwrap_or(HARD_MAX_CHART_SERIES)
            .min(HARD_MAX_CHART_SERIES),
        decimals: fmt.and_then(|f| f.decimals).unwrap_or(default_decimals),
    }
}

fn format_timestamp(ts: f64) -> String {
    let secs = ts.round() as i64;
    if let Some(dt) = DateTime::from_timestamp(secs, 0) {
        dt.format("%H:%M").to_string()
    } else {
        format!("{secs}")
    }
}

pub fn collect_prometheus_card(
    card: &CardDefinition,
    prometheus_url: &str,
    timeout_seconds: u64,
) -> Result<String, FormatError> {
    let base_url = validate_prometheus_url(prometheus_url)
        .map_err(|err| FormatError::new(err.to_string()))?;

    let (mode, query, window_seconds, points, label_key, top_k) = match &card.source {
        CardSource::Prometheus {
            mode,
            query,
            window_seconds,
            points,
            label_key,
            top_k,
        } => (
            *mode,
            query.as_deref(),
            *window_seconds,
            *points,
            label_key.as_deref(),
            *top_k,
        ),
        CardSource::Local { .. } => {
            return Err(FormatError::new(format!(
                "card `{}` has non-prometheus source",
                card.id
            )));
        }
    };

    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(timeout_seconds.max(1)))
        .build();
    let fmt = card.format.as_ref();

    match mode {
        PrometheusMode::Targets => {
            let url = build_endpoint(&base_url, "/api/v1/targets", &[("state", "active".into())]);
            let val = fetch_json(&agent, &url)?;
            let targets = val
                .get("data")
                .and_then(|d| d.get("activeTargets"))
                .and_then(Value::as_array)
                .ok_or_else(|| FormatError::new("missing activeTargets in prometheus response"))?;

            if targets.is_empty() {
                return Err(FormatError::new("no active prometheus targets found"));
            }

            let mut up_count = 0usize;
            let mut down_count = 0usize;
            let mut text_lines = Vec::new();
            for item in targets {
                let job = item
                    .get("labels")
                    .and_then(|l| l.get("job"))
                    .and_then(Value::as_str)
                    .unwrap_or("unknown");
                let instance = item
                    .get("labels")
                    .and_then(|l| l.get("instance"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let health = item
                    .get("health")
                    .and_then(Value::as_str)
                    .unwrap_or("unknown");
                if health == "up" {
                    up_count += 1;
                } else {
                    down_count += 1;
                }
                text_lines.push(format!("{job} ({instance}): {health}"));
            }

            match card.card_type {
                CardType::Number => format_number_text(
                    &format!("{up_count}/{}", targets.len()),
                    fmt.and_then(|f| f.caption.as_deref()),
                ),
                CardType::Text => format_text(&text_lines, fmt.and_then(|f| f.max_lines)),
                CardType::Chart => {
                    let opts = chart_options(fmt, ChartType::Bar, 0);
                    let rows = vec![
                        ChartRow {
                            label: "up".to_string(),
                            values: vec![up_count as f64],
                        },
                        ChartRow {
                            label: "down".to_string(),
                            values: vec![down_count as f64],
                        },
                    ];
                    format_chart(&opts, "health", &["count".to_string()], &rows)
                }
            }
        }
        PrometheusMode::Instant => {
            let promql = query
                .map(str::trim)
                .filter(|q| !q.is_empty())
                .ok_or_else(|| FormatError::new("instant prometheus source requires a query"))?;
            let url = build_endpoint(&base_url, "/api/v1/query", &[("query", promql.to_string())]);
            let val = fetch_json(&agent, &url)?;
            let data = val
                .get("data")
                .ok_or_else(|| FormatError::new("missing data in prometheus query response"))?;
            let result_type = data
                .get("resultType")
                .and_then(Value::as_str)
                .unwrap_or("vector");

            let mut pairs: Vec<(String, f64)> = Vec::new();
            if result_type == "scalar" {
                if let Some(v) = data
                    .get("result")
                    .and_then(Value::as_array)
                    .and_then(|a| a.get(1))
                    .and_then(parse_prom_value)
                {
                    pairs.push(("value".to_string(), v));
                }
            } else {
                let results = data
                    .get("result")
                    .and_then(Value::as_array)
                    .ok_or_else(|| FormatError::new("missing result array in prometheus response"))?;
                for (idx, item) in results.iter().enumerate() {
                    let Some(v) = item
                        .get("value")
                        .and_then(Value::as_array)
                        .and_then(|a| a.get(1))
                        .and_then(parse_prom_value)
                    else {
                        continue;
                    };
                    let fallback = format!("series_{idx}");
                    let label = extract_label(item.get("metric"), label_key, &fallback);
                    pairs.push((label, v));
                }
            }

            if pairs.is_empty() {
                return Err(FormatError::new(
                    "prometheus query returned no valid finite samples",
                ));
            }

            pairs.sort_by(|a, b| b.1.total_cmp(&a.1));
            if let Some(k) = top_k {
                pairs.truncate(k.min(HARD_MAX_CHART_ROWS));
            }

            match card.card_type {
                CardType::Number => format_number_value(
                    pairs[0].1,
                    fmt.and_then(|f| f.unit.as_deref()),
                    fmt.and_then(|f| f.decimals).unwrap_or(1),
                    fmt.and_then(|f| f.caption.as_deref()),
                ),
                CardType::Chart => {
                    let opts = chart_options(fmt, ChartType::Bar, 1);
                    if opts.chart_type == ChartType::Gauge {
                        format_gauge(
                            pairs[0].1,
                            fmt.and_then(|f| f.gauge_max),
                            opts.unit.as_deref(),
                            opts.decimals,
                        )
                    } else {
                        let rows: Vec<ChartRow> = pairs
                            .into_iter()
                            .map(|(label, value)| ChartRow {
                                label,
                                values: vec![value],
                            })
                            .collect();
                        let col_header = label_key.unwrap_or("value").to_string();
                        format_chart(&opts, &col_header, &["value".to_string()], &rows)
                    }
                }
                CardType::Text => {
                    let decimals = fmt.and_then(|f| f.decimals).unwrap_or(1) as usize;
                    let lines: Vec<String> = pairs
                        .into_iter()
                        .map(|(label, value)| format!("{label}: {value:.decimals$}"))
                        .collect();
                    format_text(&lines, fmt.and_then(|f| f.max_lines))
                }
            }
        }
        PrometheusMode::Range => {
            let promql = query
                .map(str::trim)
                .filter(|q| !q.is_empty())
                .ok_or_else(|| FormatError::new("range prometheus source requires a query"))?;
            let window = window_seconds.ok_or_else(|| {
                FormatError::new("range prometheus source requires window_seconds")
            })?;
            let pts = points.unwrap_or(12);
            let step = compute_range_step(window, pts);

            let end = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            let start = end.saturating_sub(window);

            let url = build_endpoint(
                &base_url,
                "/api/v1/query_range",
                &[
                    ("query", promql.to_string()),
                    ("start", start.to_string()),
                    ("end", end.to_string()),
                    ("step", step.to_string()),
                ],
            );
            let val = fetch_json(&agent, &url)?;
            let results = val
                .get("data")
                .and_then(|d| d.get("result"))
                .and_then(Value::as_array)
                .ok_or_else(|| FormatError::new("missing matrix result in prometheus response"))?;

            if results.is_empty() {
                return Err(FormatError::new("prometheus range query returned no series"));
            }

            let opts = chart_options(fmt, ChartType::Line, 1);
            let max_series = opts.max_series.min(HARD_MAX_CHART_SERIES);
            let mut series_headers = Vec::new();
            let mut by_ts: BTreeMap<i64, Vec<f64>> = BTreeMap::new();

            let active_results: Vec<&Value> = results.iter().take(max_series).collect();
            let series_count = active_results.len();

            for (s_idx, item) in active_results.iter().enumerate() {
                let fallback = format!("s{s_idx}");
                series_headers.push(extract_label(item.get("metric"), label_key, &fallback));
                if let Some(vals) = item.get("values").and_then(Value::as_array) {
                    for pair in vals {
                        let Some(arr) = pair.as_array() else {
                            continue;
                        };
                        let (Some(ts_raw), Some(v_raw)) = (arr.first(), arr.get(1)) else {
                            continue;
                        };
                        let Some(ts) = ts_raw.as_f64() else {
                            continue;
                        };
                        let Some(v) = parse_prom_value(v_raw) else {
                            continue;
                        };
                        let entry = by_ts
                            .entry(ts.round() as i64)
                            .or_insert_with(|| vec![f64::NAN; series_count]);
                        entry[s_idx] = v;
                    }
                }
            }

            let rows: Vec<ChartRow> = by_ts
                .into_iter()
                .map(|(ts, values)| ChartRow {
                    label: format_timestamp(ts as f64),
                    values,
                })
                .collect();

            match card.card_type {
                CardType::Chart => format_chart(&opts, "time", &series_headers, &rows),
                CardType::Text => {
                    let lines: Vec<String> = rows
                        .iter()
                        .map(|r| {
                            let vals: Vec<String> =
                                r.values.iter().map(|v| format!("{v:.1}")).collect();
                            format!("{}: {}", r.label, vals.join(", "))
                        })
                        .collect();
                    format_text(&lines, fmt.and_then(|f| f.max_lines))
                }
                CardType::Number => {
                    let last = rows
                        .iter()
                        .rev()
                        .find_map(|r| r.values.first().copied().filter(|v| v.is_finite()))
                        .ok_or_else(|| {
                            FormatError::new("prometheus range query had no finite values")
                        })?;
                    format_number_value(
                        last,
                        fmt.and_then(|f| f.unit.as_deref()),
                        fmt.and_then(|f| f.decimals).unwrap_or(1),
                        fmt.and_then(|f| f.caption.as_deref()),
                    )
                }
            }
        }
    }
}
