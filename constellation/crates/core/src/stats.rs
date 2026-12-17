//! Small shared helpers for result tables: nearest-rank quantiles and time formatting.

use serde_json::{json, Value};

/// Nearest-rank quantile of sorted values (`q` in (0, 1]).
pub fn nearest_rank(sorted: &[f64], q: f64) -> Option<f64> {
    if sorted.is_empty() {
        return None;
    }
    let rank = ((q * sorted.len() as f64).ceil() as usize).clamp(1, sorted.len());
    Some(sorted[rank - 1])
}

/// `{p50, p95, p99, max}` of `values` (sorted in place); nulls when empty.
pub fn tails(values: &mut [f64]) -> Value {
    values.sort_by(f64::total_cmp);
    json!({
        "p50": nearest_rank(values, 0.50),
        "p95": nearest_rank(values, 0.95),
        "p99": nearest_rank(values, 0.99),
        "max": values.last().copied(),
        "count": values.len(),
    })
}

/// Milliseconds as minutes.
pub fn minutes(ms: i64) -> f64 {
    ms as f64 / 60_000.0
}

/// `h:mm` clock text of a time in ms since t = 0 (negative times keep their sign).
pub fn clock(ms: i64) -> String {
    let sign = if ms < 0 { "-" } else { "" };
    let total_s = ms.unsigned_abs() / 1_000;
    format!("{sign}{}:{:02}:{:02}", total_s / 3_600, (total_s / 60) % 60, total_s % 60)
}

/// Minutes text with at most two decimals.
pub fn minutes_text(ms: i64) -> String {
    let text = format!("{:.2}", minutes(ms));
    let text = text.trim_end_matches('0').trim_end_matches('.');
    format!("{text} min")
}

/// Sum of durations or fractions starting from `+0.0`, so that an empty sum prints as `0.0`
/// (`Iterator::sum` for floats starts from `-0.0`).
pub fn total(values: impl Iterator<Item = f64>) -> f64 {
    values.fold(0.0, |acc, v| acc + v)
}
