//! Time statistics of a site's union visibility: coverage fraction, wait to the next
//! acquisition (exact continuous-time distribution and fixed-step sampling).

use crate::access::Window;

/// Merges windows sorted by start into disjoint intervals.
pub fn union(windows: impl IntoIterator<Item = Window>) -> Vec<Window> {
    let mut merged: Vec<Window> = Vec::new();
    for w in windows {
        match merged.last_mut() {
            Some(last) if w.start <= last.end => last.end = last.end.max(w.end),
            _ => merged.push(w),
        }
    }
    merged
}

/// Wait from `t` to the next instant in view: 0 when in view. `None` when no acquisition
/// occurs before the end of the propagated span.
pub fn wait_at(merged: &[Window], t: f64) -> Option<f64> {
    let i = merged.partition_point(|w| w.end < t);
    merged.get(i).map(|w| (w.start - t).max(0.0))
}

/// Statistics over the evaluation window `[from, to)`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WaitSummary {
    /// Fraction of time with at least one satellite in view.
    pub coverage_fraction: f64,
    /// Exact quantile of the wait for a uniformly random instant, s.
    pub quantile_s: f64,
    /// Longest wait, s (the longest gap measured from its first instant inside the window).
    pub max_wait_s: f64,
    /// True when a gap ran past the propagated span: the values are lower bounds.
    pub censored: bool,
}

/// Exact statistics. `span_end` is the end of propagation (beyond `to`).
pub fn wait_summary(merged: &[Window], from: f64, to: f64, span_end: f64, q: f64) -> WaitSummary {
    // Gaps as (first instant inside the window, last instant inside, next acquisition).
    let mut gaps: Vec<(f64, f64, f64)> = Vec::new();
    let mut cursor = from;
    let mut covered = 0.0;
    let mut censored = false;
    for w in merged {
        if w.end <= from {
            continue;
        }
        if cursor >= to {
            break;
        }
        if w.start > cursor {
            gaps.push((cursor, w.start.min(to), w.start));
        }
        covered += w.end.min(to) - w.start.max(cursor).min(to);
        cursor = cursor.max(w.end);
    }
    if cursor < to {
        gaps.push((cursor, to, span_end));
        censored = true;
    }
    let duration = to - from;
    let exceed = |w: f64| -> f64 { crate::stats::total(gaps.iter().map(|&(a, b, next)| (b.min(next - w) - a).max(0.0))) / duration };
    let max_wait_s = gaps.iter().map(|&(a, _, next)| next - a).fold(0.0, f64::max);
    let mut quantile_s = 0.0;
    if exceed(0.0) > 1.0 - q {
        let (mut lo, mut hi) = (0.0, max_wait_s);
        for _ in 0..80 {
            let mid = 0.5 * (lo + hi);
            if exceed(mid) > 1.0 - q {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        quantile_s = hi;
    }
    WaitSummary { coverage_fraction: covered / duration, quantile_s, max_wait_s, censored }
}

/// Nearest-rank quantile of fixed-step samples `from + k step < to`. `None` when a sampled
/// wait is censored by the end of propagation.
pub fn sampled_quantile(merged: &[Window], from: f64, to: f64, step: f64, q: f64) -> Option<f64> {
    let count = ((to - from) / step).ceil() as usize;
    let mut waits = Vec::with_capacity(count);
    for k in 0..count {
        waits.push(wait_at(merged, from + step * k as f64)?);
    }
    waits.sort_by(f64::total_cmp);
    let rank = ((q * count as f64).ceil() as usize).clamp(1, count);
    waits.get(rank - 1).copied()
}
