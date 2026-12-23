use std::error::Error;
use std::fmt;

use crate::manifest::schema::ChartType;

pub const RUNTIME_EXIT_CODE: i32 = 1;
pub const HARD_MAX_CHART_ROWS: usize = 20;
pub const HARD_MAX_CHART_SERIES: usize = 8;
pub const DEFAULT_TEXT_MAX_LINES: usize = 12;
pub const HARD_MAX_TEXT_LINES: usize = 20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormatError {
    message: String,
}

impl FormatError {
    pub fn new(message: impl Into<String>) -> Self {
        let single_line = message
            .into()
            .replace(['\r', '\n'], " ")
            .trim()
            .to_string();
        let message = if single_line.is_empty() {
            "formatting error".to_string()
        } else {
            single_line
        };
        Self { message }
    }

    pub fn exit_code(&self) -> i32 {
        RUNTIME_EXIT_CODE
    }
}

impl fmt::Display for FormatError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl Error for FormatError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChartOptions {
    pub chart_type: ChartType,
    pub unit: Option<String>,
    pub stacked: bool,
    pub horizontal: bool,
    pub max_rows: usize,
    pub max_series: usize,
    pub decimals: u8,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ChartRow {
    pub label: String,
    pub values: Vec<f64>,
}

fn chart_type_name(chart_type: ChartType) -> &'static str {
    match chart_type {
        ChartType::Line => "line",
        ChartType::Area => "area",
        ChartType::Bar => "bar",
        ChartType::Pie => "pie",
        ChartType::Radar => "radar",
        ChartType::Funnel => "funnel",
        ChartType::Scatter => "scatter",
        ChartType::Heatmap => "heatmap",
        ChartType::Sankey => "sankey",
        ChartType::Gauge => "gauge",
        ChartType::Candlestick => "candlestick",
        ChartType::Gantt => "gantt",
    }
}

fn sanitize_csv_field(raw: &str) -> String {
    raw.replace([',', '\r', '\n'], " ").trim().to_string()
}

fn format_float(value: f64, decimals: u8) -> String {
    let prec = decimals.min(4) as usize;
    let factor = 10_f64.powi(prec as i32);
    let scaled = value * factor;
    let rounded = if scaled.is_finite() {
        scaled.round() / factor
    } else {
        value
    };
    let formatted = format!("{rounded:.prec$}");
    if formatted == "-0" || formatted == "-0.0" || formatted == "-0.00" || formatted == "-0.000" || formatted == "-0.0000" {
        formatted.trim_start_matches('-').to_string()
    } else {
        formatted
    }
}

pub fn format_chart(
    options: &ChartOptions,
    label_header: &str,
    series_headers: &[String],
    rows: &[ChartRow],
) -> Result<String, FormatError> {
    if series_headers.is_empty() {
        return Err(FormatError::new("chart requires at least one series column"));
    }

    let series_cap = options.max_series.min(HARD_MAX_CHART_SERIES);
    if series_cap == 0 {
        return Err(FormatError::new("chart max_series must be greater than 0"));
    }
    let row_cap = options.max_rows.min(HARD_MAX_CHART_ROWS);
    if row_cap == 0 {
        return Err(FormatError::new("chart max_rows must be greater than 0"));
    }

    let active_series = series_headers.len().min(series_cap);
    let mut out_lines = Vec::new();
    out_lines.push(format!("type: {}", chart_type_name(options.chart_type)));

    if let Some(unit) = options.unit.as_deref().map(str::trim).filter(|u| !u.is_empty()) {
        out_lines.push(format!("unit: {}", sanitize_csv_field(unit)));
    }
    if options.stacked {
        out_lines.push("stacked: true".to_string());
    }
    if options.horizontal {
        out_lines.push("horizontal: true".to_string());
    }

    let mut header_parts = Vec::with_capacity(1 + active_series);
    header_parts.push(sanitize_csv_field(label_header));
    for header in series_headers.iter().take(active_series) {
        header_parts.push(sanitize_csv_field(header));
    }
    out_lines.push(header_parts.join(","));

    let mut valid_rows = 0usize;
    for row in rows {
        if valid_rows >= row_cap {
            break;
        }
        if row.values.len() < active_series {
            continue;
        }
        if row.values.iter().take(active_series).any(|v| !v.is_finite()) {
            continue;
        }

        let mut row_parts = Vec::with_capacity(1 + active_series);
        row_parts.push(sanitize_csv_field(&row.label));
        for val in row.values.iter().take(active_series) {
            row_parts.push(format_float(*val, options.decimals));
        }
        out_lines.push(row_parts.join(","));
        valid_rows += 1;
    }

    if valid_rows == 0 {
        return Err(FormatError::new("chart has no valid finite data rows"));
    }

    Ok(out_lines.join("\n"))
}

pub fn format_gauge(
    value: f64,
    max: Option<f64>,
    unit: Option<&str>,
    decimals: u8,
) -> Result<String, FormatError> {
    if !value.is_finite() {
        return Err(FormatError::new("gauge value must be finite"));
    }
    if let Some(m) = max {
        if !m.is_finite() {
            return Err(FormatError::new("gauge max must be finite"));
        }
    }

    let mut lines = vec!["type: gauge".to_string()];
    if let Some(u) = unit.map(str::trim).filter(|u| !u.is_empty()) {
        lines.push(format!("unit: {}", sanitize_csv_field(u)));
    }

    if let Some(m) = max {
        lines.push("value,max".to_string());
        lines.push(format!(
            "{},{}",
            format_float(value, decimals),
            format_float(m, decimals)
        ));
    } else {
        lines.push("value".to_string());
        lines.push(format_float(value, decimals));
    }

    Ok(lines.join("\n"))
}

pub fn format_number_value(
    value: f64,
    unit: Option<&str>,
    decimals: u8,
    caption: Option<&str>,
) -> Result<String, FormatError> {
    if !value.is_finite() {
        return Err(FormatError::new("number value must be finite"));
    }

    let num_str = format_float(value, decimals);
    let line1 = match unit.map(str::trim).filter(|u| !u.is_empty()) {
        Some("%") => format!("{num_str}%"),
        Some(u) => format!("{num_str} {u}"),
        None => num_str,
    };

    format_number_text(&line1, caption)
}

pub fn format_number_text(value: &str, caption: Option<&str>) -> Result<String, FormatError> {
    let line1 = value.replace(['\r', '\n'], " ").trim().to_string();
    if line1.is_empty() {
        return Err(FormatError::new("number value must not be empty"));
    }

    if let Some(cap) = caption
        .map(|c| c.replace(['\r', '\n'], " ").trim().to_string())
        .filter(|c| !c.is_empty())
    {
        Ok(format!("{line1}\n{cap}"))
    } else {
        Ok(line1)
    }
}

pub fn format_text(lines: &[String], max_lines: Option<usize>) -> Result<String, FormatError> {
    if lines.is_empty() {
        return Err(FormatError::new("text output must not be empty"));
    }

    let cap = max_lines
        .unwrap_or(DEFAULT_TEXT_MAX_LINES)
        .min(HARD_MAX_TEXT_LINES);
    if cap == 0 {
        return Err(FormatError::new("text max_lines must be greater than 0"));
    }

    let collected: Vec<String> = lines
        .iter()
        .take(cap)
        .map(|l| l.replace(['\r', '\n'], " "))
        .collect();

    Ok(collected.join("\n"))
}
