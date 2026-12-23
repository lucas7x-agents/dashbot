use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use url::Url;

use crate::config::{validate_prometheus_url, ConfigError};
use crate::discovery::local::ProbeStatus;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScrapeTarget {
    pub job: String,
    pub instance: String,
    pub health: String,
    pub scrape_pool: String,
    pub scrape_interval: String,
    pub last_scrape: String,
    pub last_scrape_duration: f64,
    pub last_error: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MetricInfo {
    pub name: String,
    pub metric_type: String,
    pub help: String,
    pub unit: String,
    pub jobs: Vec<String>,
    pub series_count: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobMetrics {
    pub job: String,
    pub metrics: Vec<MetricInfo>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PrometheusDiscovery {
    pub status: ProbeStatus,
    pub url: String,
    pub error: Option<String>,
    pub job_mapping: String,
    pub targets: Vec<ScrapeTarget>,
    pub jobs: Vec<JobMetrics>,
    pub metrics: Vec<MetricInfo>,
}

impl PrometheusDiscovery {
    fn error(url: String, message: String) -> Self {
        Self {
            status: ProbeStatus::Error,
            url,
            error: Some(message),
            job_mapping: "none".to_string(),
            targets: Vec::new(),
            jobs: Vec::new(),
            metrics: Vec::new(),
        }
    }
}

fn fetch_json(agent: &ureq::Agent, url: &str) -> Result<Value, String> {
    let resp = agent
        .get(url)
        .call()
        .map_err(|err| format!("request to {url} failed: {err}"))?;
    let body = resp
        .into_string()
        .map_err(|err| format!("failed to read response body from {url}: {err}"))?;
    let val: Value = serde_json::from_str(&body)
        .map_err(|err| format!("failed to parse JSON from {url}: {err}"))?;
    if let Some(status) = val.get("status").and_then(Value::as_str) {
        if status != "success" {
            let msg = val
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("unknown prometheus error");
            return Err(format!("prometheus API error at {url}: {msg}"));
        }
    }
    Ok(val)
}

fn parse_targets(val: &Value) -> Vec<ScrapeTarget> {
    let Some(arr) = val
        .get("data")
        .and_then(|d| d.get("activeTargets"))
        .and_then(Value::as_array)
    else {
        return Vec::new();
    };

    arr.iter()
        .map(|item| {
            let labels = item.get("labels");
            let job = labels
                .and_then(|l| l.get("job"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let instance = labels
                .and_then(|l| l.get("instance"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            ScrapeTarget {
                job,
                instance,
                health: item
                    .get("health")
                    .and_then(Value::as_str)
                    .unwrap_or("unknown")
                    .to_string(),
                scrape_pool: item
                    .get("scrapePool")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                scrape_interval: item
                    .get("scrapeInterval")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                last_scrape: item
                    .get("lastScrape")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                last_scrape_duration: item
                    .get("lastScrapeDuration")
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0),
                last_error: item
                    .get("lastError")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
            }
        })
        .collect()
}

fn parse_metric_names(val: &Value) -> Vec<String> {
    let mut names: Vec<String> = val
        .get("data")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(ToString::to_string)
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names.dedup();
    names
}

struct RawMetadata {
    metric_type: String,
    help: String,
    unit: String,
}

fn parse_metadata(val: &Value) -> BTreeMap<String, RawMetadata> {
    let mut map = BTreeMap::new();
    let Some(obj) = val.get("data").and_then(Value::as_object) else {
        return map;
    };
    for (name, entries) in obj {
        if let Some(first) = entries.as_array().and_then(|a| a.first()) {
            let metric_type = first
                .get("type")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .unwrap_or("unknown")
                .to_string();
            let help = first
                .get("help")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let unit = first
                .get("unit")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            map.insert(
                name.clone(),
                RawMetadata {
                    metric_type,
                    help,
                    unit,
                },
            );
        }
    }
    map
}

fn parse_job_grouping_query(
    val: &Value,
) -> Result<(BTreeMap<String, BTreeSet<String>>, BTreeMap<String, u64>), String> {
    let results = val
        .get("data")
        .and_then(|d| d.get("result"))
        .and_then(Value::as_array)
        .ok_or_else(|| "missing data.result array in grouping query response".to_string())?;

    let mut metric_jobs: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut metric_series: BTreeMap<String, u64> = BTreeMap::new();

    for entry in results {
        let Some(metric) = entry.get("metric") else {
            continue;
        };
        let Some(name) = metric.get("__name__").and_then(Value::as_str) else {
            continue;
        };
        let job = metric
            .get("job")
            .and_then(Value::as_str)
            .filter(|j| !j.is_empty())
            .unwrap_or("unknown");

        metric_jobs
            .entry(name.to_string())
            .or_default()
            .insert(job.to_string());

        let count = entry
            .get("value")
            .and_then(Value::as_array)
            .and_then(|v| v.get(1))
            .and_then(|s| s.as_str().and_then(|t| t.parse::<u64>().ok()).or_else(|| s.as_u64()))
            .unwrap_or(0);

        *metric_series.entry(name.to_string()).or_insert(0) += count;
    }

    Ok((metric_jobs, metric_series))
}

fn metric_prefix_group(name: &str) -> String {
    name.split('_').next().unwrap_or(name).to_string()
}

fn build_endpoint(base: &Url, path: &str, query: Option<(&str, &str)>) -> String {
    let mut url = base.clone();
    let base_path = url.path().trim_end_matches('/');
    url.set_path(&format!("{base_path}{path}"));
    url.set_query(None);
    if let Some((k, v)) = query {
        url.query_pairs_mut().append_pair(k, v);
    }
    url.to_string()
}

pub fn discover_prometheus(
    prometheus_url: &str,
    timeout_seconds: u64,
) -> Result<PrometheusDiscovery, ConfigError> {
    let parsed_url = validate_prometheus_url(prometheus_url)?;
    let normalized_url = parsed_url.to_string().trim_end_matches('/').to_string();

    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(timeout_seconds.max(1)))
        .build();

    let targets_url = build_endpoint(&parsed_url, "/api/v1/targets", Some(("state", "active")));
    let targets_val = match fetch_json(&agent, &targets_url) {
        Ok(val) => val,
        Err(err) => return Ok(PrometheusDiscovery::error(normalized_url, err)),
    };
    let targets = parse_targets(&targets_val);

    let names_url = build_endpoint(&parsed_url, "/api/v1/label/__name__/values", None);
    let metric_names = match fetch_json(&agent, &names_url) {
        Ok(val) => parse_metric_names(&val),
        Err(err) => return Ok(PrometheusDiscovery::error(normalized_url, err)),
    };

    let meta_url = build_endpoint(&parsed_url, "/api/v1/metadata", None);
    let metadata_map = fetch_json(&agent, &meta_url)
        .map(|v| parse_metadata(&v))
        .unwrap_or_default();

    let group_url = build_endpoint(
        &parsed_url,
        "/api/v1/query",
        Some(("query", r#"count by (job, __name__)({__name__!=""})"#)),
    );
    let (job_mapping, metric_jobs, metric_series) = match fetch_json(&agent, &group_url)
        .and_then(|v| parse_job_grouping_query(&v))
    {
        Ok((jobs_map, series_map)) => ("query".to_string(), jobs_map, series_map),
        Err(_) => {
            let mut fallback_jobs: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
            for name in &metric_names {
                fallback_jobs
                    .entry(name.clone())
                    .or_default()
                    .insert(metric_prefix_group(name));
            }
            ("fallback_prefix".to_string(), fallback_jobs, BTreeMap::new())
        }
    };

    let mut metrics = Vec::with_capacity(metric_names.len());
    let mut by_job: BTreeMap<String, Vec<MetricInfo>> = BTreeMap::new();

    for name in metric_names {
        let meta = metadata_map.get(&name);
        let metric_type = meta
            .map(|m| m.metric_type.clone())
            .unwrap_or_else(|| "unknown".to_string());
        let help = meta.map(|m| m.help.clone()).unwrap_or_default();
        let unit = meta.map(|m| m.unit.clone()).unwrap_or_default();

        let jobs: Vec<String> = metric_jobs
            .get(&name)
            .map(|set| set.iter().cloned().collect())
            .unwrap_or_else(|| vec![metric_prefix_group(&name)]);
        let series_count = metric_series.get(&name).copied().unwrap_or(0);

        let info = MetricInfo {
            name,
            metric_type,
            help,
            unit,
            jobs: jobs.clone(),
            series_count,
        };

        for job in jobs {
            by_job.entry(job).or_default().push(info.clone());
        }
        metrics.push(info);
    }

    let jobs: Vec<JobMetrics> = by_job
        .into_iter()
        .map(|(job, metrics)| JobMetrics { job, metrics })
        .collect();

    Ok(PrometheusDiscovery {
        status: ProbeStatus::Ok,
        url: normalized_url,
        error: None,
        job_mapping,
        targets,
        jobs,
        metrics,
    })
}
