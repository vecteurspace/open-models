//! Inter-receipt gaps over an observation window: one owner for edge policy, comparison and
//! margin, shared by simulation, probes and audits. Times are integers in a caller unit.

use std::cmp::Ordering;

/// How the window edges enter the governing gap.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EdgePolicy {
    /// Window boundaries count as receipts: leading and trailing intervals are gaps.
    IncludeEdges,
    /// Only gaps between receipts inside the window; needs at least two receipts.
    InteriorOnly,
}

/// Promise comparison of an observed value with its limit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Comparison {
    /// value <= limit passes.
    AtMost,
    /// value < limit passes.
    LessThan,
}

impl Comparison {
    /// True when `value.cmp(limit)` satisfies the comparison.
    pub fn accepts(self, value_vs_limit: Ordering) -> bool {
        match self {
            Comparison::AtMost => value_vs_limit != Ordering::Greater,
            Comparison::LessThan => value_vs_limit == Ordering::Less,
        }
    }

    /// Stable identifier.
    pub fn as_str(self) -> &'static str {
        match self {
            Comparison::AtMost => "at_most",
            Comparison::LessThan => "less_than",
        }
    }
}

/// Outcome of a check.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// Evidence satisfies the limit.
    Meets,
    /// Evidence breaches the limit.
    Fails,
    /// Evidence cannot decide.
    Undetermined,
}

impl Status {
    /// Stable identifier.
    pub fn as_str(self) -> &'static str {
        match self {
            Status::Meets => "meets",
            Status::Fails => "fails",
            Status::Undetermined => "undetermined",
        }
    }
}

/// A half-open time interval `[from, to]` in caller units.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Interval {
    /// Start.
    pub from: i64,
    /// End.
    pub to: i64,
}

impl Interval {
    /// Length.
    pub fn length(self) -> i64 {
        self.to - self.from
    }
}

/// A promise on inter-receipt gaps: limit, comparison and edge policy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rule {
    /// Largest acceptable gap, caller units.
    pub limit: i64,
    /// How the gap is compared with the limit.
    pub comparison: Comparison,
    /// How the window edges enter the governing gap.
    pub policy: EdgePolicy,
}

impl Rule {
    /// True when a gap of this length breaches the limit.
    pub fn breached_by(self, gap: Interval) -> bool {
        !self.comparison.accepts(gap.length().cmp(&self.limit))
    }
}

/// Gaps of one receipt stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GapSummary {
    /// Receipts inside the window.
    pub receipts: usize,
    /// Longest gap between consecutive receipts inside the window (earliest on ties).
    pub interior: Option<Interval>,
    /// From window start to the first receipt (whole window when none).
    pub leading: Interval,
    /// From the last receipt to window end (whole window when none).
    pub trailing: Interval,
    /// Gap that governs the promise under the rule.
    pub governing: Option<Interval>,
    /// True when an edge governs under `interior_only` because it already breaches the limit.
    pub edge_breach: bool,
}

fn longest(intervals: impl IntoIterator<Item = Interval>) -> Option<Interval> {
    intervals.into_iter().fold(None, |best: Option<Interval>, next| match best {
        Some(b) if b.length() >= next.length() => Some(b),
        _ => Some(next),
    })
}

/// Summarises sorted receipt times over `window` (receipts outside are ignored).
///
/// An edge is censored: the true gap that crosses the window boundary is at least as long as
/// the edge. `include_edges` treats both boundaries as receipts. `interior_only` ignores an
/// edge only while it is within the limit; an edge that already breaches the limit proves a
/// breach and governs, so no policy can clear a stream that provably went silent.
pub fn summarize(sorted: &[i64], window: Interval, rule: Rule) -> GapSummary {
    let inside: Vec<i64> = sorted.iter().copied().filter(|&t| t >= window.from && t <= window.to).collect();
    let interior = longest(inside.windows(2).map(|p| Interval { from: p[0], to: p[1] }));
    let leading = Interval { from: window.from, to: inside.first().copied().unwrap_or(window.to) };
    let trailing = Interval { from: inside.last().copied().unwrap_or(window.from), to: window.to };
    let (governing, edge_breach) = match rule.policy {
        EdgePolicy::IncludeEdges => (longest([Some(leading), interior, Some(trailing)].into_iter().flatten()), false),
        EdgePolicy::InteriorOnly => {
            let breaching_edge = longest([leading, trailing].into_iter().filter(|e| rule.breached_by(*e)));
            let governing = longest([breaching_edge, interior].into_iter().flatten());
            (governing, breaching_edge.is_some() && governing == breaching_edge)
        }
    };
    GapSummary { receipts: inside.len(), interior, leading, trailing, governing, edge_breach }
}

/// Status and margin (`limit - governing`) of a summary under its rule.
pub fn judge(summary: &GapSummary, rule: Rule) -> (Status, Option<i64>) {
    match summary.governing {
        None => (Status::Undetermined, None),
        Some(gap) => (if rule.breached_by(gap) { Status::Fails } else { Status::Meets }, Some(rule.limit - gap.length())),
    }
}

/// Withholds a decision finer than the model's time resolution: a met or failed limit whose
/// margin is smaller than `resolution` becomes undetermined; the margin is still reported.
pub fn within_resolution(judged: (Status, Option<i64>), resolution: i64) -> (Status, Option<i64>) {
    match judged {
        (Status::Meets | Status::Fails, Some(margin)) if margin.abs() < resolution => (Status::Undetermined, Some(margin)),
        other => other,
    }
}
