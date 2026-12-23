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
    /// Every gap that touches the window, counted whole: an edge runs to the receipt beyond it.
    Whole,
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
    /// Under `whole`, the edges (start, end) that no receipt closes: each is a lower bound.
    pub open: [bool; 2],
}

fn longest(intervals: impl IntoIterator<Item = Interval>) -> Option<Interval> {
    intervals.into_iter().fold(None, |best: Option<Interval>, next| match best {
        Some(b) if b.length() >= next.length() => Some(b),
        _ => Some(next),
    })
}

/// Summarises sorted receipt times over `window`. Only `whole` looks at receipts outside it.
///
/// An edge is censored: the true gap that crosses the window boundary is at least as long as
/// the edge. `include_edges` treats both boundaries as receipts, so it can clear a stream whose
/// true gap is too long. `interior_only` ignores an edge only while it is within the limit; an
/// edge that already breaches the limit proves a breach and governs, so no policy can clear a
/// stream that provably went silent. `whole` runs each edge to the receipt beyond it, and
/// leaves the edge open when there is none.
pub fn summarize(sorted: &[i64], window: Interval, rule: Rule) -> GapSummary {
    let inside: Vec<i64> = sorted.iter().copied().filter(|&t| t >= window.from && t <= window.to).collect();
    let interior = longest(inside.windows(2).map(|p| Interval { from: p[0], to: p[1] }));
    let whole = rule.policy == EdgePolicy::Whole;
    let before = sorted.iter().copied().rfind(|&t| whole && t <= window.from);
    let after = sorted.iter().copied().find(|&t| whole && t >= window.to);
    let (start, end) = (before.unwrap_or(window.from), after.unwrap_or(window.to));
    let leading = Interval { from: start, to: inside.first().copied().unwrap_or(end) };
    let trailing = Interval { from: inside.last().copied().unwrap_or(start), to: end };
    let open = [whole && before.is_none(), whole && after.is_none()];
    let (governing, edge_breach) = match rule.policy {
        EdgePolicy::IncludeEdges | EdgePolicy::Whole => (longest([Some(leading), interior, Some(trailing)].into_iter().flatten()), false),
        EdgePolicy::InteriorOnly => {
            let breaching_edge = longest([leading, trailing].into_iter().filter(|e| rule.breached_by(*e)));
            let governing = longest([breaching_edge, interior].into_iter().flatten());
            (governing, breaching_edge.is_some() && governing == breaching_edge)
        }
    };
    GapSummary { receipts: inside.len(), interior, leading, trailing, governing, edge_breach, open }
}

/// Status and margin (`limit - governing`) of a summary under its rule. An open edge can prove
/// a breach. It never clears the stream, and its margin is the largest possible.
pub fn judge(summary: &GapSummary, rule: Rule) -> (Status, Option<i64>) {
    match summary.governing {
        None => (Status::Undetermined, None),
        Some(gap) => {
            let status = match (rule.breached_by(gap), summary.open) {
                (true, _) => Status::Fails,
                (false, [false, false]) => Status::Meets,
                (false, _) => Status::Undetermined,
            };
            (status, Some(rule.limit - gap.length()))
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decisions_inside_the_resolution_are_withheld() {
        assert_eq!(within_resolution((Status::Meets, Some(4)), 5), (Status::Undetermined, Some(4)));
        assert_eq!(within_resolution((Status::Fails, Some(-4)), 5), (Status::Undetermined, Some(-4)));
        assert_eq!(within_resolution((Status::Fails, Some(0)), 5), (Status::Undetermined, Some(0)));
        assert_eq!(within_resolution((Status::Meets, Some(5)), 5), (Status::Meets, Some(5)));
        assert_eq!(within_resolution((Status::Fails, Some(-5)), 5), (Status::Fails, Some(-5)));
        assert_eq!(within_resolution((Status::Undetermined, None), 5), (Status::Undetermined, None));
    }

    const W: Interval = Interval { from: 0, to: 45 };

    fn rule(limit: i64, comparison: Comparison, policy: EdgePolicy) -> Rule {
        Rule { limit, comparison, policy }
    }

    #[test]
    fn one_missing_receipt_doubles_the_gap() {
        let at_most = rule(15, Comparison::AtMost, EdgePolicy::IncludeEdges);
        let full = summarize(&[0, 15, 30, 45], W, at_most);
        let missing = summarize(&[0, 15, 45], W, at_most);
        assert_eq!(full.governing.map(Interval::length), Some(15));
        assert_eq!(missing.governing, Some(Interval { from: 15, to: 45 }));
        assert_eq!(judge(&full, at_most), (Status::Meets, Some(0)));
        assert_eq!(judge(&full, rule(15, Comparison::LessThan, EdgePolicy::IncludeEdges)), (Status::Fails, Some(0)));
        assert_eq!(judge(&missing, at_most), (Status::Fails, Some(-15)));
    }

    #[test]
    fn edges_and_interior_policies_differ_within_the_limit() {
        let interior = rule(25, Comparison::AtMost, EdgePolicy::InteriorOnly);
        let s = summarize(&[20, 25], Interval { from: 0, to: 30 }, interior);
        assert_eq!((s.governing.map(Interval::length), s.edge_breach), (Some(5), false));
        assert_eq!(s.leading.length(), 20);
        let e = summarize(&[20, 25], Interval { from: 0, to: 30 }, rule(25, Comparison::AtMost, EdgePolicy::IncludeEdges));
        assert_eq!(e.governing.map(Interval::length), Some(20));
        let one = summarize(&[10], Interval { from: 0, to: 30 }, interior);
        assert_eq!(judge(&one, interior), (Status::Undetermined, None));
        let empty = summarize(&[], Interval { from: 0, to: 30 }, rule(25, Comparison::AtMost, EdgePolicy::IncludeEdges));
        assert_eq!(empty.governing.map(Interval::length), Some(30));
    }

    #[test]
    fn interior_only_never_clears_a_provable_breach() {
        // Receipts at 0 and 15 in a window of 1,440, then silence for the last 1,425.
        let window = Interval { from: 0, to: 1_440 };
        let r = rule(15, Comparison::AtMost, EdgePolicy::InteriorOnly);
        let s = summarize(&[0, 15], window, r);
        assert!(s.edge_breach);
        assert_eq!(s.governing, Some(Interval { from: 15, to: 1_440 }));
        assert_eq!(judge(&s, r), (Status::Fails, Some(-1_410)));
        // Leading edge, no receipts at all, and a strict comparison at exactly the limit.
        let lead = summarize(&[1_430, 1_440], window, r);
        assert_eq!((judge(&lead, r).0, lead.governing), (Status::Fails, Some(Interval { from: 0, to: 1_430 })));
        assert_eq!(judge(&summarize(&[], window, r), r), (Status::Fails, Some(-1_425)));
        let strict = rule(15, Comparison::LessThan, EdgePolicy::InteriorOnly);
        let at_limit = summarize(&[15, 20, 25, 30], Interval { from: 0, to: 30 }, strict);
        assert_eq!(judge(&at_limit, strict).0, Status::Fails, "edge of exactly 15 proves a gap >= 15, which `less_than` refuses");
        // A longer interior gap still governs when both breach.
        let both = summarize(&[20, 80], Interval { from: 0, to: 90 }, r);
        assert_eq!((both.governing, both.edge_breach), (Some(Interval { from: 20, to: 80 }), false));
    }

    #[test]
    fn whole_gaps_run_to_the_receipts_beyond_the_window() {
        let window = Interval { from: 100, to: 200 };
        let r = rule(60, Comparison::AtMost, EdgePolicy::Whole);
        // The gap across the start lasts 70 and only 40 of it lies inside.
        let start = summarize(&[70, 140, 190, 230], window, r);
        assert_eq!((start.governing, start.open), (Some(Interval { from: 70, to: 140 }), [false, false]));
        assert_eq!(judge(&start, r), (Status::Fails, Some(-10)));
        let cut = rule(60, Comparison::AtMost, EdgePolicy::IncludeEdges);
        assert_eq!(judge(&summarize(&[70, 140, 190, 230], window, cut), cut).0, Status::Meets, "the cut edge hides the breach");
        // The gap across the end.
        let end = summarize(&[90, 120, 170, 240], window, r);
        assert_eq!((end.governing, judge(&end, r).0), (Some(Interval { from: 170, to: 240 }), Status::Fails));
        // One gap over the whole window, once.
        let over = summarize(&[50, 260], window, r);
        assert_eq!((over.leading, over.trailing, over.receipts), (Interval { from: 50, to: 260 }, Interval { from: 50, to: 260 }, 0));
        // Receipts on both boundaries: the gaps outside do not touch the window.
        let exact = summarize(&[0, 100, 150, 200, 300], window, r);
        assert_eq!((exact.governing.map(Interval::length), exact.open), (Some(50), [false, false]));
        assert_eq!(judge(&exact, r), (Status::Meets, Some(10)));
    }

    #[test]
    fn an_open_edge_proves_a_breach_and_never_clears() {
        let window = Interval { from: 100, to: 200 };
        let r = rule(60, Comparison::AtMost, EdgePolicy::Whole);
        let start = summarize(&[130, 180, 210], window, r);
        assert_eq!((start.open, judge(&start, r)), ([true, false], (Status::Undetermined, Some(10))));
        let end = summarize(&[90, 130, 180], window, r);
        assert_eq!((end.open, judge(&end, r).0), ([false, true], Status::Undetermined));
        assert_eq!(judge(&summarize(&[90, 130], window, r), r), (Status::Fails, Some(-10)));
        let silent = summarize(&[], window, r);
        assert_eq!((silent.open, judge(&silent, r)), ([true, true], (Status::Fails, Some(-40))));
        // The other policies never report an open edge.
        assert_eq!(summarize(&[130], window, rule(60, Comparison::AtMost, EdgePolicy::InteriorOnly)).open, [false, false]);
    }
}
