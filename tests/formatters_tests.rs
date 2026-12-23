//! STDD QA_RED test suite for DB-03:
//! Strict OpenBot stdout formatters for `chart`, `number`, and `text` cards.
//!
//! Spec references: SPEC §3, §7.2, §7.5, AC-4.
//!
//! Expected public API in `src/lib.rs` (`pub mod collectors;`), `src/collectors/mod.rs`,
//! and `src/collectors/formatters.rs` (accessible via `dashbot::collectors::formatters`):
//! - `pub const RUNTIME_EXIT_CODE: i32 = 1;`
//! - `pub const HARD_MAX_CHART_ROWS: usize = 20;`
//! - `pub const HARD_MAX_CHART_SERIES: usize = 8;`
//! - `pub const DEFAULT_TEXT_MAX_LINES: usize = 12;`
//! - `pub const HARD_MAX_TEXT_LINES: usize = 20;`
//! - `pub struct FormatError` (implements `Debug`, `Display`, `std::error::Error`,
//!   `pub fn exit_code(&self) -> i32` returning `1`; `Display` is always a single non-empty line)
//! - `pub struct ChartOptions { pub chart_type: ChartType, pub unit: Option<String>, pub stacked: bool, pub horizontal: bool, pub max_rows: usize, pub max_series: usize, pub decimals: u8 }`
//! - `pub struct ChartRow { pub label: String, pub values: Vec<f64> }`
//! - `pub fn format_chart(options: &ChartOptions, label_header: &str, series_headers: &[String], rows: &[ChartRow]) -> Result<String, FormatError>`
//!   - Emits OpenBot chart lines WITHOUT markdown ```` ```chart ```` fences.
//!   - Caps rows to `min(options.max_rows, 20)` and series to `min(options.max_series, 8)`.
//!   - Filters out rows containing any `NaN`/`Inf` value; returns `Err(FormatError)` if no valid rows remain or if `series_headers` is empty.
//! - `pub fn format_gauge(value: f64, max: Option<f64>, unit: Option<&str>, decimals: u8) -> Result<String, FormatError>`
//!   - Emits `type: gauge`, optional `unit: ...`, header `value,max` (or `value` if `max` is `None`), and one numeric row.
//!   - Rejects non-finite `value` or `max`.
//! - `pub fn format_number_value(value: f64, unit: Option<&str>, decimals: u8, caption: Option<&str>) -> Result<String, FormatError>`
//!   - Emits strictly 1 or 2 lines. `%` unit attaches without space (`24.8%`); other non-empty units attach with a space (`1.42 GB`).
//!   - Rejects `NaN`/`Inf`.
//! - `pub fn format_number_text(value: &str, caption: Option<&str>) -> Result<String, FormatError>`
//!   - Emits strictly 1 or 2 lines (e.g. `6/6\ntargets healthy`); rejects empty/whitespace-only value.
//! - `pub fn format_text(lines: &[String], max_lines: Option<usize>) -> Result<String, FormatError>`
//!   - Emits plain text lines capped at `min(max_lines.unwrap_or(12), 20)`; rejects empty input.

use dashbot::collectors::formatters::{
    format_chart, format_gauge, format_number_text, format_number_value, format_text,
    ChartOptions, ChartRow, HARD_MAX_CHART_ROWS, HARD_MAX_CHART_SERIES, RUNTIME_EXIT_CODE,
};
use dashbot::manifest::schema::ChartType;

fn bar_options() -> ChartOptions {
    ChartOptions {
        chart_type: ChartType::Bar,
        unit: Some("%".to_string()),
        stacked: false,
        horizontal: true,
        max_rows: 15,
        max_series: 8,
        decimals: 1,
    }
}

// ============================================================================
// 1. Chart Formatting Contract (SPEC §7.2, AC-4)
// ============================================================================

#[test]
fn format_chart_emits_valid_openbot_lines_without_markdown_fences() {
    let opts = bar_options();
    let series = vec!["Used".to_string()];
    let rows = vec![
        ChartRow {
            label: "/".to_string(),
            values: vec![38.44],
        },
        ChartRow {
            label: "/data".to_string(),
            values: vec![61.21],
        },
    ];

    let out = format_chart(&opts, "mount", &series, &rows).expect("valid bar chart must format");
    assert!(!out.contains("```"), "stdout must never contain markdown fences");

    let expected = "\
type: bar
unit: %
horizontal: true
mount,Used
/,38.4
/data,61.2";
    assert_eq!(out, expected);
}

#[test]
fn format_chart_supports_stacked_and_omits_false_flags_and_empty_unit() {
    let opts = ChartOptions {
        chart_type: ChartType::Area,
        unit: None,
        stacked: true,
        horizontal: false,
        max_rows: 10,
        max_series: 4,
        decimals: 2,
    };
    let series = vec!["User".to_string(), "System".to_string()];
    let rows = vec![ChartRow {
        label: "10:00".to_string(),
        values: vec![12.5, 3.25],
    }];

    let out = format_chart(&opts, "time", &series, &rows).unwrap();
    assert!(out.starts_with("type: area\nstacked: true\ntime,User,System\n10:00,12.50,3.25"));
    assert!(!out.contains("horizontal:"));
    assert!(!out.contains("unit:"));
}

#[test]
fn format_chart_enforces_hard_caps_of_20_rows_and_8_series() {
    let opts = ChartOptions {
        chart_type: ChartType::Line,
        unit: None,
        stacked: false,
        horizontal: false,
        max_rows: 50,   // exceeds hard cap 20
        max_series: 12, // exceeds hard cap 8
        decimals: 0,
    };
    let series: Vec<String> = (1..=10).map(|i| format!("s{i}")).collect();
    let rows: Vec<ChartRow> = (1..=30)
        .map(|r| ChartRow {
            label: format!("t{r}"),
            values: (1..=10).map(|c| (r * c) as f64).collect(),
        })
        .collect();

    let out = format_chart(&opts, "time", &series, &rows).unwrap();
    let lines: Vec<&str> = out.lines().collect();
    // Line 0: `type: line`, Line 1: CSV header, Lines 2..: data rows
    assert_eq!(lines[0], "type: line");
    let header_cols: Vec<&str> = lines[1].split(',').collect();
    assert_eq!(
        header_cols.len(),
        1 + HARD_MAX_CHART_SERIES,
        "series must be capped at 8 numeric columns"
    );
    let data_rows = &lines[2..];
    assert_eq!(
        data_rows.len(),
        HARD_MAX_CHART_ROWS,
        "data rows must be capped at 20"
    );
    for row in data_rows {
        assert_eq!(row.split(',').count(), 1 + HARD_MAX_CHART_SERIES);
    }
}

#[test]
fn format_chart_filters_nan_and_inf_rows_and_errors_when_none_valid() {
    let opts = bar_options();
    let series = vec!["Val".to_string()];

    // Mixed valid + non-finite rows: filters non-finite, keeps valid
    let mixed = vec![
        ChartRow { label: "a".to_string(), values: vec![f64::NAN] },
        ChartRow { label: "b".to_string(), values: vec![42.0] },
        ChartRow { label: "c".to_string(), values: vec![f64::INFINITY] },
        ChartRow { label: "d".to_string(), values: vec![f64::NEG_INFINITY] },
    ];
    let out = format_chart(&opts, "item", &series, &mixed).unwrap();
    assert!(out.contains("b,42.0"));
    assert!(!out.contains("NaN"));
    assert!(!out.contains("inf"));
    assert!(!out.contains("\na,"));

    // All non-finite rows -> error with exit code 1
    let all_bad = vec![
        ChartRow { label: "a".to_string(), values: vec![f64::NAN] },
        ChartRow { label: "c".to_string(), values: vec![f64::INFINITY] },
    ];
    let err = format_chart(&opts, "item", &series, &all_bad)
        .expect_err("chart with zero finite rows must error");
    assert_eq!(err.exit_code(), RUNTIME_EXIT_CODE);
    assert!(!err.to_string().contains('\n'));

    // Empty rows -> error with exit code 1
    let err_empty = format_chart(&opts, "item", &series, &[])
        .expect_err("chart with empty rows must error");
    assert_eq!(err_empty.exit_code(), RUNTIME_EXIT_CODE);

    // Empty series headers -> error with exit code 1
    let err_no_series = format_chart(&opts, "item", &[], &mixed)
        .expect_err("chart with no series headers must error");
    assert_eq!(err_no_series.exit_code(), RUNTIME_EXIT_CODE);
}

#[test]
fn format_chart_sanitizes_commas_and_newlines_in_labels() {
    let opts = bar_options();
    let series = vec!["Used".to_string()];
    let rows = vec![ChartRow {
        label: "vol,1\nextra".to_string(),
        values: vec![12.3],
    }];

    let out = format_chart(&opts, "mount", &series, &rows).unwrap();
    let data_line = out.lines().last().unwrap();
    assert_eq!(
        data_line.split(',').count(),
        2,
        "sanitized label must not split CSV into extra columns: `{data_line}`"
    );
}

// ============================================================================
// 2. Gauge Formatting Contract (SPEC §7.2)
// ============================================================================

#[test]
fn format_gauge_emits_valid_single_row_and_rejects_non_finite() {
    let out = format_gauge(64.25, Some(100.0), Some("%"), 1).unwrap();
    assert_eq!(out, "type: gauge\nunit: %\nvalue,max\n64.3,100.0");

    let out_no_max = format_gauge(42.0, None, None, 0).unwrap();
    assert_eq!(out_no_max, "type: gauge\nvalue\n42");

    for (val, max) in [
        (f64::NAN, Some(100.0)),
        (f64::INFINITY, Some(100.0)),
        (50.0, Some(f64::NAN)),
        (50.0, Some(f64::INFINITY)),
    ] {
        let err = format_gauge(val, max, Some("%"), 1)
            .expect_err("non-finite gauge inputs must fail");
        assert_eq!(err.exit_code(), RUNTIME_EXIT_CODE);
        assert!(!err.to_string().contains('\n'));
    }
}

// ============================================================================
// 3. Number Formatting Contract (SPEC §7.2, AC-4)
// ============================================================================

#[test]
fn format_number_value_and_text_emit_strictly_one_or_two_lines() {
    // Percent unit attaches without space
    assert_eq!(
        format_number_value(24.84, Some("%"), 1, None).unwrap(),
        "24.8%"
    );
    // Word unit attaches with space + optional caption on line 2
    assert_eq!(
        format_number_value(1.424, Some("GB"), 2, Some("memory used")).unwrap(),
        "1.42 GB\nmemory used"
    );
    // No unit, no caption
    assert_eq!(
        format_number_value(12.0, None, 0, None).unwrap(),
        "12"
    );
    // Preformatted ratio text + caption
    let targets = format_number_text("6/6", Some("targets healthy")).unwrap();
    assert_eq!(targets, "6/6\ntargets healthy");
    assert_eq!(targets.lines().count(), 2);

    // Preformatted single line
    let single = format_number_text("4d 12h", None).unwrap();
    assert_eq!(single, "4d 12h");
    assert_eq!(single.lines().count(), 1);
}

#[test]
fn format_number_rejects_non_finite_and_empty_values() {
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let err = format_number_value(bad, Some("%"), 1, None)
            .expect_err("non-finite number must be rejected");
        assert_eq!(err.exit_code(), RUNTIME_EXIT_CODE);
        assert!(!err.to_string().contains('\n'));
    }

    for blank in ["", "   ", "\n\t"] {
        let err = format_number_text(blank, None)
            .expect_err("empty number text must be rejected");
        assert_eq!(err.exit_code(), RUNTIME_EXIT_CODE);
    }
}

// ============================================================================
// 4. Text Formatting Contract (SPEC §7.2, AC-4)
// ============================================================================

#[test]
fn format_text_caps_lines_and_rejects_empty_input() {
    let lines: Vec<String> = (1..=25).map(|i| format!("line-{i}: ok")).collect();

    // Default cap is 12
    let default_out = format_text(&lines, None).unwrap();
    assert_eq!(default_out.lines().count(), 12);
    assert_eq!(default_out.lines().next().unwrap(), "line-1: ok");
    assert_eq!(default_out.lines().last().unwrap(), "line-12: ok");

    // Explicit cap <= 20 is respected
    let custom_out = format_text(&lines, Some(5)).unwrap();
    assert_eq!(custom_out.lines().count(), 5);

    // Hard cap at 20 even if caller asks for more
    let capped_out = format_text(&lines, Some(50)).unwrap();
    assert_eq!(capped_out.lines().count(), 20);

    // Empty input returns exit code 1
    let err = format_text(&[], None).expect_err("empty text lines must error");
    assert_eq!(err.exit_code(), RUNTIME_EXIT_CODE);
    assert!(!err.to_string().contains('\n'));
}
