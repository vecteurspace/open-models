//! What a fleet sees of places on the ground: gaps, waits, and how many satellites are in view.

use crate::ground::Sight;
use crate::input::{Answer, Fields};
use crate::orbit::{Elements, Orbit, Path};
use crate::passes::{scan, Daylight, Seen};
use crate::search::{both, length, parallel, rest, union, Span};
use crate::sky::DAY;
use serde_json::{json, Value};
use std::f64::consts::TAU;

/// Every window over one place: from, to and the satellite, in order.
pub type Passes = Vec<(Span, usize)>;

struct Survey<'a> {
    fleet: Vec<Path>,
    places: &'a [Seen],
    daylight: Option<Daylight>,
    step: f64,
}

impl Survey<'_> {
    /// Every window over each of `which` places.
    fn passes(&self, which: &[usize], span: Span) -> Vec<Passes> {
        let places: Vec<Seen> = which.iter().map(|&p| self.places[p]).collect();
        let found = scan(&self.fleet, &places, span, self.step);
        parallel(places.len(), |p| {
            let light = self.daylight.as_ref().map(|d| d.spans(&places[p].0, span));
            let mut all: Vec<(Span, usize)> = Vec::new();
            for (s, windows) in found.iter().enumerate() {
                match &light {
                    None => all.extend(windows[p].iter().map(|&w| (w, s))),
                    Some(light) => all.extend(both(&windows[p], light).into_iter().map(|w| (w, s))),
                }
            }
            all.sort_unstable_by(|a, b| a.0[0].total_cmp(&b.0[0]));
            all
        })
    }

    /// For each place still without one, the first moment in view after `from`, or the last before it when `back`.
    fn beyond(&self, mut waiting: Vec<usize>, from: f64, reach: f64, back: bool) -> Vec<Option<f64>> {
        let mut found = vec![None; self.places.len()];
        let (mut done, mut part) = (0.0, 6.0 * 3600.0);
        while done < reach && !waiting.is_empty() {
            part = f64::min(part, reach - done);
            let span = if back { [from - done - part, from - done] } else { [from + done, from + done + part] };
            for (&p, passes) in waiting.iter().zip(self.passes(&waiting, span)) {
                let edges = passes.iter().map(|(w, _)| if back { w[1] } else { w[0] });
                found[p] = if back { edges.reduce(f64::max) } else { edges.reduce(f64::min) };
            }
            waiting.retain(|&p| found[p].is_none());
            done += part;
            part *= 2.0;
        }
        found
    }
}

/// The wait that `share` of the requests do not exceed, when they come evenly over the period.
///
/// Each gap holds the requests made between `max(start, 0)` and `min(end, period)`, and each of them waits for its end.
fn wait(gaps: &[Span], period: f64, share: f64) -> f64 {
    let longer = |w: f64| gaps.iter().map(|g| (g[1].min(period).min(g[1] - w) - g[0].max(0.0)).max(0.0)).sum::<f64>() / period;
    let (mut low, mut high) = (0.0, gaps.iter().map(|g| g[1] - g[0].max(0.0)).fold(0.0, f64::max));
    if longer(0.0) <= 1.0 - share {
        return 0.0;
    }
    while high - low > 1e-3 {
        let middle = 0.5 * (low + high);
        *(if longer(middle) > 1.0 - share { &mut low } else { &mut high }) = middle;
    }
    high
}

fn fleet(f: &Fields, orbit: &Orbit) -> Answer<Vec<Path>> {
    let shift = f.choice("spread", &[("delta", Some(TAU)), ("star", Some(TAU / 2.0)), ("explicit", None)])?;
    let mut all: Vec<Elements> = Vec::new();
    if let Some(turn) = shift {
        let planes = f.count("planes", None, 1, 1_000)?;
        let each = f.count("per_plane", None, 1, 10_000)?;
        let phasing = f.or("phasing", 0.0, -1e4, 1e4)?;
        if f.get("satellites").is_some() {
            return Err("satellites needs spread \"explicit\".".into());
        }
        for p in 0..planes {
            for s in 0..each {
                let node = orbit.at.node + turn * p as f64 / planes as f64;
                let phase = s as f64 / each as f64 + phasing * p as f64 / (planes * each) as f64;
                all.push(Elements { node, anomaly: orbit.at.anomaly + TAU * phase, ..orbit.at });
            }
        }
    } else {
        for [node, phase] in f.rows::<2>("satellites")? {
            all.push(Elements { node: node.to_radians(), anomaly: phase.to_radians() - orbit.at.perigee, ..orbit.at });
        }
        if all.is_empty() {
            return Err("satellites must list [raan, phase] of at least one satellite.".into());
        }
    }
    if all.len() > 10_000 {
        return Err(format!("planes times per_plane must be at most 10000 satellites, not {}.", all.len()));
    }
    let mut lost = Vec::new();
    for v in f.list("lost")? {
        lost.push(crate::input::number(v, "lost", 0.0, all.len() as f64 - 1.0)? as usize);
    }
    let kept = all.into_iter().enumerate().filter(|(k, _)| !lost.contains(k)).map(|(_, at)| at);
    Ok(kept.map(|at| Path::mean(at, at.rates(orbit.model), &orbit.epoch)).collect())
}

/// See the Python layer for the names of the inputs and results.
pub fn cover(f: &Fields) -> Answer<crate::Found> {
    let orbit = Orbit::read(f, true)?;
    let fleet = fleet(f, &orbit)?;
    let period = f.num("days", 1e-3, 400.0)? * DAY;
    let step = f.or("step_s", 30.0, 1.0, 60.0)?;
    let least_s = f.or("least_s", 0.0, 0.0, 3600.0)?;
    let side = f.choice("side", &Sight::SIDES)?;
    let sight = Sight::new(f.or("mask_deg", 0.0, -5.0, 89.9)?, f.or("min_look_deg", 0.0, 0.0, 89.0)?, f.maybe("max_look_deg", 0.0, 90.0)?)?
        .abeam(side, least_s);
    let (at, places) = crate::ground::places(orbit.earth, f.list("places")?, "places")?;
    let least = f.maybe("sun_min_deg", -90.0, 90.0)?;
    let list = f.flag("gaps", false)?;
    let each = f.flag("passes", false)?;
    let within = f.flag("within", false)?;
    if least_s > 0.0 && !within && side.is_none() {
        return Err("least_s needs within: a gap is not followed beyond the period then.".into());
    }
    f.done()?;
    if places.is_empty() {
        return Err("places must hold at least one [latitude, longitude].".into());
    }
    if list && places.len() > 1 {
        return Err("gaps lists the intervals of one place: give one place.".into());
    }
    let reach = period.max(DAY);
    let daylight = least.map(|h| Daylight { sun: orbit.sun(-reach, period + reach), sin_least: h.to_radians().sin(), epoch: orbit.epoch });
    let satellites = fleet.len();
    let seen: Vec<Seen> = places.into_iter().map(|p| (p, sight)).collect();
    let survey = Survey { fleet, places: &seen, daylight, step };

    let everywhere: Vec<usize> = (0..seen.len()).collect();
    let mut passes = survey.passes(&everywhere, [0.0, period]);
    passes.iter_mut().for_each(|all| all.retain(|(w, _)| w[1] - w[0] >= least_s));
    let gaps: Vec<Vec<Span>> = passes.iter().map(|all| rest([0.0, period], &union(all.iter().map(|(w, _)| *w).collect()))).collect();
    let cut = |edge: fn(&Span, f64) -> bool| everywhere.iter().copied().filter(|&p| gaps[p].iter().any(|g| edge(g, period))).collect();
    let mut before = survey.beyond(if within { vec![] } else { cut(|g, _| g[0] <= 0.0) }, 0.0, reach, true);
    let mut after = survey.beyond(if within { vec![] } else { cut(|g, period| g[1] >= period) }, period, reach, false);
    if within {
        // Nobody asks before or after: a gap ends with the period, and only a place without a pass is open.
        for p in everywhere.iter().copied().filter(|&p| !passes[p].is_empty()) {
            (before[p], after[p]) = (Some(0.0), Some(period));
        }
    }

    let mut rows = Vec::new();
    for p in 0..seen.len() {
        let mut open = false;
        let mut whole = gaps[p].clone();
        for g in &mut whole {
            if g[0] <= 0.0 {
                open |= before[p].is_none();
                g[0] = before[p].unwrap_or(-reach);
            }
            if g[1] >= period {
                open |= after[p].is_none();
                g[1] = after[p].unwrap_or(period + reach);
            }
        }
        let longest = whole.iter().copied().fold([0.0, 0.0], |a, b| if b[1] - b[0] > a[1] - a[0] { b } else { a });
        let served = 1.0 - length(&gaps[p]) / period;
        let waited: f64 = whole
            .iter()
            .map(|g| {
                let (from, to) = (g[0].max(0.0), g[1].min(period));
                (to - from) * (g[1] - 0.5 * (from + to))
            })
            .sum();
        let begun = passes[p].iter().filter(|(w, _)| w[0] > 0.0).count();
        rows.push(json!({
            "lat": at[p][0], "lon": at[p][1],
            "longest_gap_s": longest[1] - longest[0], "longest_gap_at_s": longest[0], "longest_gap_open": open,
            "mean_gap_s": length(&whole) / whole.len().max(1) as f64,
            "wait_mean_s": waited / period,
            "wait_p50_s": wait(&whole, period, 0.5), "wait_p95_s": wait(&whole, period, 0.95), "wait_p99_s": wait(&whole, period, 0.99),
            "in_view_share": served,
            "least_in_view": least_at_once(&passes[p], period),
            "mean_in_view": passes[p].iter().map(|(w, _)| w[1] - w[0]).sum::<f64>() / period,
            "passes_per_day": begun as f64 * DAY / period,
        }));
        if list {
            let all: Vec<Value> = passes[p].iter().map(|(w, s)| json!([w[0], w[1], s])).collect();
            let numbers = json!({"satellites": satellites, "worst": worst(&rows), "places": rows, "gaps": whole, "passes": all});
            return Ok((numbers, if each { passes } else { Vec::new() }));
        }
    }
    Ok((json!({"satellites": satellites, "worst": worst(&rows), "places": rows}), if each { passes } else { Vec::new() }))
}

/// The fewest satellites in view at any moment of the period.
fn least_at_once(passes: &[(Span, usize)], period: f64) -> i64 {
    let mut edges: Vec<(f64, i64)> = passes.iter().flat_map(|(w, _)| [(w[0].max(0.0), 1), (w[1], -1)]).filter(|e| e.0 < period).collect();
    // One that rises at the moment at which another sets does not leave the place alone.
    edges.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(b.1.cmp(&a.1)));
    let mut now = edges.iter().take_while(|e| e.0 <= 0.0).map(|e| e.1).sum::<i64>();
    let mut least = now;
    for (_, turn) in edges.iter().skip_while(|e| e.0 <= 0.0) {
        now += turn;
        least = least.min(now);
    }
    least
}

/// The worst place for each number.
fn worst(rows: &[Value]) -> Value {
    let mut out = json!({});
    let most = ["longest_gap_s", "mean_gap_s", "wait_mean_s", "wait_p50_s", "wait_p95_s", "wait_p99_s"].map(|k| (k, 1.0));
    let least = ["in_view_share", "mean_in_view", "least_in_view", "passes_per_day"].map(|k| (k, -1.0));
    for (key, sign) in most.into_iter().chain(least) {
        let score = |p: &usize| sign * rows[*p][key].as_f64().unwrap_or(0.0);
        // The first of equals, so that a run repeats.
        let p = (0..rows.len()).rev().max_by(|a, b| score(a).total_cmp(&score(b))).unwrap_or(0);
        out[key] = json!({"value": rows[p][key], "place": p});
    }
    out["longest_gap_s"]["at_s"] = rows[out["longest_gap_s"]["place"].as_u64().unwrap_or(0) as usize]["longest_gap_at_s"].clone();
    out["longest_gap_s"]["open"] = rows.iter().any(|r| r["longest_gap_open"] == true).into();
    out
}
