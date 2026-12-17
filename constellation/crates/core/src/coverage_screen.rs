//! `coverage_screen`: next-pass wait, coverage and longest contact gap per ground site for
//! Walker options, plus footprint geometry and an optional brute-force random cross-check.
//!
//! A contact gap is geometry only: it is not an end-to-end service gap, which also needs a
//! gateway (store-and-forward) or simultaneous gateway view (bent pipe).

use crate::access::{access_table, Contact, Span, Station};
use crate::constants::{EARTH_RADIUS_KM, LOOKAHEAD_S};
use crate::coverage::{sampled_quantile, union, wait_summary};
use crate::error::{Checked, Code, Envelope, InputError};
use crate::gaps::Comparison;
use crate::input::{field, join, keys, list, unique, within, within_int, ComparisonIn, Nullable, WalkerIn};
use crate::orbit::{coverage_half_angle, walker, Satellite, WalkerConfig};
use crate::rng::{uniform, Stream};
use crate::site::{Motion, Site};
use crate::units::Radians;
use serde::Deserialize;
use serde_json::{json, Value};

/// Largest number of site-satellite samples one screen may evaluate.
pub const SAMPLE_BUDGET: f64 = 4.0e8;
const MAX_LISTED_WINDOWS: usize = 50_000;

/// A ground point.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PointIn {
    /// Identifier.
    pub id: String,
    /// Latitude, degrees.
    pub lat_deg: f64,
    /// Longitude, degrees.
    pub lon_deg: f64,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ConstellationIn {
    name: String,
    walker: WalkerIn,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RandomCheckIn {
    samples: u32,
    seed: u64,
    confidence: f64,
}

/// Distribution-free confidence interval of the `q`-quantile from sorted samples: order
/// statistics `X(l) <= X(u)` with `P(l <= B < u) >= c` for `B ~ Binomial(n, q)` and equal
/// tails. `None` when the sample is too small for the requested confidence.
pub fn quantile_interval(sorted: &[f64], q: f64, c: f64) -> Option<(f64, f64)> {
    let n = sorted.len();
    let mut log_pmf = n as f64 * (1.0 - q).ln();
    let ratio = (q / (1.0 - q)).ln();
    let mut cdf = Vec::with_capacity(n + 1);
    let mut total = 0.0;
    for k in 0..=n {
        total += log_pmf.exp();
        cdf.push(total);
        log_pmf += ((n - k) as f64 / (k + 1) as f64).ln() + ratio;
    }
    let alpha = (1.0 - c) / 2.0;
    // l = largest order index with P(B <= l - 1) <= alpha; u = smallest with P(B <= u - 1) >= 1 - alpha.
    let l = (1..=n).rev().find(|&l| cdf[l - 1] <= alpha)?;
    let u = (1..=n).find(|&u| cdf[u - 1] >= 1.0 - alpha)?;
    Some((sorted[l - 1], sorted[u - 1]))
}

/// Wait and contact statistics of one site.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SiteStats {
    /// Fraction of time with a satellite in view.
    pub coverage_fraction: f64,
    /// Mean number of satellites in view.
    pub mean_in_view: f64,
    /// Exact continuous-time wait quantile, s.
    pub quantile_exact_s: f64,
    /// Nearest-rank quantile of fixed-step samples, s (`None` when censored).
    pub quantile_sampled_s: Option<f64>,
    /// Longest contact gap, s.
    pub max_gap_s: f64,
    /// Contacts starting inside the window.
    pub passes: usize,
    /// True when a gap reached the end of propagation.
    pub censored: bool,
}

/// Statistics over `[0, horizon_s)` with propagation to `horizon_s + LOOKAHEAD_S`.
pub fn site_stats(contacts: &[Contact], horizon_s: f64, step_s: f64, q: f64) -> SiteStats {
    let merged = union(contacts.iter().map(|c| c.window));
    let summary = wait_summary(&merged, 0.0, horizon_s, horizon_s + LOOKAHEAD_S, q);
    let in_view = crate::stats::total(contacts.iter().map(|c| (c.window.end.min(horizon_s) - c.window.start.max(0.0)).max(0.0)));
    SiteStats {
        coverage_fraction: summary.coverage_fraction,
        mean_in_view: in_view / horizon_s,
        quantile_exact_s: summary.quantile_s,
        quantile_sampled_s: sampled_quantile(&merged, 0.0, horizon_s, step_s, q),
        max_gap_s: summary.max_wait_s,
        passes: contacts.iter().filter(|c| c.window.start >= 0.0 && c.window.start < horizon_s).count(),
        censored: summary.censored,
    }
}

/// Footprint geometry of a circular orbit at altitude `altitude_km` and elevation `mask` (rad).
pub fn footprint(altitude_km: f64, mask: f64) -> Value {
    let r = EARTH_RADIUS_KM + altitude_km;
    let lambda = coverage_half_angle(r, mask);
    let nadir = std::f64::consts::FRAC_PI_2 - mask - lambda;
    let slant = (r * r - (EARTH_RADIUS_KM * mask.cos()).powi(2)).sqrt() - EARTH_RADIUS_KM * mask.sin();
    json!({
        "earth_central_half_angle_deg": lambda.to_degrees(),
        "nadir_half_angle_deg": nadir.to_degrees(),
        "field_of_view_full_deg": 2.0 * nadir.to_degrees(),
        "ground_radius_km": EARTH_RADIUS_KM * lambda,
        "slant_range_km": slant,
    })
}

/// Decision of a quantile check that compares both the exact and the sampled value with the
/// limit: `None` when they straddle it or the sampled value is censored.
pub fn quantile_decision(exact_s: f64, sampled_s: Option<f64>, limit_s: f64, comparison: Comparison) -> Option<bool> {
    let pass = |v: f64| comparison.accepts(v.total_cmp(&limit_s));
    match sampled_s {
        Some(s) if pass(s) == pass(exact_s) => Some(pass(exact_s)),
        _ => None,
    }
}

/// Validates a ground point.
pub fn point(p: &PointIn, path: &str) -> Checked<Site> {
    within(&join(path, "lat_deg"), p.lat_deg, -90.0, 90.0, "latitude")?;
    within(&join(path, "lon_deg"), p.lon_deg, -180.0, 180.0, "longitude")?;
    site_deg(p.lat_deg, p.lon_deg).ok_or_else(|| InputError::new(Code::Range, path, "angle not finite"))
}

/// Records the compute budget of an access computation.
pub fn check_budget(env: &mut Envelope, path: &str, satellites: usize, stations: usize, span_s: f64, step_s: f64) {
    let samples = satellites as f64 * stations as f64 * (span_s / step_s);
    env.at_most(
        "access_samples",
        path,
        samples,
        SAMPLE_BUDGET,
        "site-satellite samples of the access search; reduce sites, satellites or horizon, or raise access_step_s",
    );
}

/// Wait from `t` to the first instant any satellite is above the mask, by forward stepping
/// of the direct visibility test (independent of the certified window search).
fn brute_wait(sats: &[Satellite], site: &Site, cos_limit: &[f64], t: f64, step: f64, cap: f64) -> Option<f64> {
    let g = site.unit_ecef(0.0);
    let mut k = 0.0;
    while k <= cap {
        let visible = sats.iter().zip(cos_limit).any(|(s, c)| {
            let u = s.orbit.unit_ecef(t + k);
            u[0] * g[0] + u[1] * g[1] + u[2] * g[2] >= *c
        });
        if visible {
            return Some(k);
        }
        k += step;
    }
    None
}

/// Runs a `coverage_screen` scenario.
pub fn run(inputs: &Value, env: &mut Envelope) -> Checked<Value> {
    let p = "inputs";
    let o = keys(
        inputs,
        p,
        &[
            "constellations",
            "elevation_mask_deg",
            "sites",
            "horizon_h",
            "sample_step_s",
            "access_step_s",
            "wait_quantile",
            "wait_limit_min",
            "comparison",
            "random_check",
            "list_windows",
        ],
    )?;
    let constellations: Vec<ConstellationIn> = list(o, "constellations", p, 1, 8)?;
    unique(&join(p, "constellations"), constellations.iter().map(|c| c.name.as_str()))?;
    let configs: Vec<WalkerConfig> = constellations
        .iter()
        .enumerate()
        .map(|(i, c)| c.walker.config(&format!("{p}.constellations[{i}].walker"), env))
        .collect::<Checked<_>>()?;
    let mask_deg = within(&join(p, "elevation_mask_deg"), field(o, "elevation_mask_deg", p)?, 0.0, 60.0, "elevation mask")?;
    let points: Vec<PointIn> = list(o, "sites", p, 1, 2_000)?;
    unique(&join(p, "sites"), points.iter().map(|s| s.id.as_str()))?;
    let sites: Vec<Site> = points.iter().enumerate().map(|(i, s)| point(s, &format!("{p}.sites[{i}]"))).collect::<Checked<_>>()?;
    let horizon_s = within(&join(p, "horizon_h"), field(o, "horizon_h", p)?, 0.25, 720.0, "horizon")? * 3_600.0;
    let step_s = within(&join(p, "sample_step_s"), field(o, "sample_step_s", p)?, 1.0, 3_600.0, "sample step")?;
    let access_step = within(&join(p, "access_step_s"), field(o, "access_step_s", p)?, 1.0, 120.0, "access step")?;
    let q = within(&join(p, "wait_quantile"), field(o, "wait_quantile", p)?, 0.5, 0.999, "wait quantile")?;
    let limit_min = within(&join(p, "wait_limit_min"), field(o, "wait_limit_min", p)?, 0.01, 10_000.0, "wait limit")?;
    let comparison = field::<ComparisonIn>(o, "comparison", p)?.core();
    let random: Option<RandomCheckIn> = field::<Nullable<RandomCheckIn>>(o, "random_check", p)?.0;
    if let Some(r) = &random {
        let at = join(p, "random_check");
        within_int(&join(&at, "samples"), u64::from(r.samples), 10, 5_000, "random samples")?;
        within(&join(&at, "confidence"), r.confidence, 0.5, 0.999, "confidence")?;
        let total = f64::from(r.samples) * sites.len() as f64 * configs.len() as f64;
        env.at_most("random_check_waits", &at, total, 200_000.0, "brute-force waits of the random cross-check");
    }
    let list_windows: bool = field(o, "list_windows", p)?;
    let span = Span { start: 0.0, end: horizon_s + LOOKAHEAD_S, step: access_step };
    let total_sats: usize = configs.iter().map(|c| c.satellites as usize).sum();
    check_budget(env, &join(p, "sites"), total_sats, sites.len(), span.end, access_step);
    env.close()?;
    let mask = mask_deg.to_radians();
    let stations: Vec<Station> = sites.iter().map(|s| Station { site: s.clone(), mask }).collect();
    let limit_s = limit_min * 60.0;
    let mut out = Vec::new();
    for (c, config) in constellations.iter().zip(&configs) {
        let sats = walker(config);
        let table = access_table(&sats, &stations, span);
        let mut rows = Vec::new();
        let mut worst: Option<(usize, f64)> = None;
        let mut worst_sampled: Option<f64> = Some(0.0);
        let mut worst_gap: Option<(usize, f64)> = None;
        let mut listed = 0usize;
        for (i, contacts) in table.per_station.iter().enumerate() {
            let s = site_stats(contacts, horizon_s, step_s, q);
            if worst.is_none_or(|(_, w)| s.quantile_exact_s > w) {
                worst = Some((i, s.quantile_exact_s));
            }
            if worst_gap.is_none_or(|(_, w)| s.max_gap_s > w) {
                worst_gap = Some((i, s.max_gap_s));
            }
            worst_sampled = match (worst_sampled, s.quantile_sampled_s) {
                (Some(a), Some(b)) => Some(a.max(b)),
                _ => None,
            };
            let windows = list_windows.then(|| {
                contacts
                    .iter()
                    .filter(|w| w.window.start < horizon_s)
                    .take(MAX_LISTED_WINDOWS.saturating_sub(listed))
                    .inspect(|_| listed += 1)
                    .map(|w| json!({"sat": sats[w.sat].id, "start_s": w.window.start, "end_s": w.window.end}))
                    .collect::<Vec<_>>()
            });
            rows.push(json!({
                "id": points[i].id, "lat_deg": points[i].lat_deg, "lon_deg": points[i].lon_deg,
                "coverage_fraction": s.coverage_fraction, "mean_in_view": s.mean_in_view,
                "wait_quantile_exact_min": s.quantile_exact_s / 60.0,
                "wait_quantile_sampled_min": s.quantile_sampled_s.map(|v| v / 60.0),
                "max_gap_min": s.max_gap_s / 60.0, "passes": s.passes, "censored": s.censored,
                "windows": windows,
            }));
        }
        let (wi, wq) = worst.unwrap_or((0, 0.0));
        let decision = quantile_decision(wq, worst_sampled, limit_s, comparison);
        let random_check = random.as_ref().map(|r| {
            let cos_limit: Vec<f64> = sats.iter().map(|s| coverage_half_angle(s.orbit.radius_km(), mask).cos()).collect();
            let per_site: Vec<Value> = points
                .iter()
                .enumerate()
                .map(|(i, pt)| {
                    let mut waits = Vec::new();
                    let mut censored = 0u32;
                    for k in 0..u64::from(r.samples) {
                        let t = uniform(r.seed, Stream::Uplink, i as u64, 2 * k) * horizon_s;
                        let lon = uniform(r.seed, Stream::Downlink, i as u64, 2 * k + 1) * 360.0 - 180.0;
                        let Some(site) = site_deg(pt.lat_deg, lon) else { continue };
                        match brute_wait(&sats, &site, &cos_limit, t, 1.0, LOOKAHEAD_S) {
                            Some(w) => waits.push(w),
                            None => censored += 1,
                        }
                    }
                    waits.sort_by(f64::total_cmp);
                    let random_q = (censored == 0).then(|| crate::stats::nearest_rank(&waits, q)).flatten();
                    let interval = (censored == 0).then(|| quantile_interval(&waits, q, r.confidence)).flatten();
                    let exact_q = table.per_station.get(i).map(|c| site_stats(c, horizon_s, step_s, q).quantile_exact_s);
                    let consistent = interval.zip(exact_q).map(|((lo, hi), e)| lo <= e && e <= hi);
                    json!({
                        "id": pt.id, "random_quantile_min": random_q.map(|v| v / 60.0),
                        "interval_min": interval.map(|(lo, hi)| [lo / 60.0, hi / 60.0]),
                        "fixed_longitude_exact_min": exact_q.map(|v| v / 60.0),
                        "difference_min": random_q.zip(exact_q).map(|(a, b)| (a - b) / 60.0),
                        "consistent": consistent, "censored_samples": censored,
                    })
                })
                .collect();
            json!({
                "method": "forward 1 s stepping of the direct visibility test at random times and longitudes (same propagation, independent of the window search)",
                "samples_per_site": r.samples, "seed": r.seed, "confidence": r.confidence,
                "inconsistent_sites": per_site.iter().filter(|v| v["consistent"] != json!(true)).count(),
                "expected_inconsistent_by_chance": per_site.len() as f64 * (1.0 - r.confidence),
                "reading": "the random-longitude quantile and the fixed-longitude exact quantile are different estimands; an inconsistent site flags longitude dependence or a defect, a consistent one bounds neither",
                "sites": per_site,
            })
        });
        out.push(json!({
            "name": c.name,
            "walker": walker_text(config),
            "footprint": footprint(config.altitude.get(), mask),
            "period_min": std::f64::consts::TAU / sats.first().map_or(1.0, |s| s.orbit.rates().mean_motion) / 60.0,
            "sites": rows,
            "worst_site": points.get(wi).map(|s| s.id.clone()),
            "worst_wait_exact_min": wq / 60.0,
            "worst_wait_sampled_min": worst_sampled.map(|v| v / 60.0),
            "worst_gap_site": worst_gap.and_then(|(i, _)| points.get(i).map(|s| s.id.clone())),
            "worst_gap_min": worst_gap.map(|(_, g)| g / 60.0),
            "ok": decision,
            "unresolved_touches": table.unresolved_touches,
            "random_check": random_check,
            "windows_truncated": list_windows && listed >= MAX_LISTED_WINDOWS,
        }));
    }
    Ok(json!({
        "basis": "geometry",
        "criterion": format!("{}-quantile of the wait to the next pass above {mask_deg} deg {} {limit_min} min at every site", q, comparison.as_str()),
        "constellations": out,
        "assumptions": [
            "Spherical Earth, circular orbits and first-order J2 secular rates; no drag. Visibility is an elevation-mask test with no terrain or antenna pattern.",
            "Sites are fixed on the rotating Earth.",
            "The exact quantile integrates the wait over every instant of the horizon; the sampled quantile is nearest-rank over instants spaced sample_step_s apart.",
        ],
        "limits": [
            "Contact gaps are geometry: they are not delivery gaps. Store-and-forward also waits for a gateway; bent pipe needs simultaneous gateway view.",
            "ok is null when the exact and the sampled quantile straddle the limit or the sampled wait is censored.",
            "Unresolved touches are short intervals near the mask that the certified search could not resolve to 1 ms; each hides at most a grazing pass or dropout shorter than 1 ms, which is ignored.",
        ],
    }))
}

/// `i:T/P/F` text with altitude.
pub fn walker_text(c: &WalkerConfig) -> String {
    format!("{:?} {:.1} deg: {}/{}/{} at {} km", c.pattern, c.inclination.degrees(), c.satellites, c.planes, c.phasing, c.altitude.get())
}

/// Exact and sampled wait quantiles at `points` for one constellation (used by the capacity
/// screen's timing case). Returns per-point `(exact_s, sampled_s)` and unresolved touches.
pub fn waits_at(
    config: &WalkerConfig,
    points: &[Site],
    mask: f64,
    horizon_s: f64,
    step_s: f64,
    access_step: f64,
    q: f64,
) -> (Vec<(f64, Option<f64>)>, u32) {
    let sats = walker(config);
    let stations: Vec<Station> = points.iter().map(|s| Station { site: s.clone(), mask }).collect();
    let span = Span { start: 0.0, end: horizon_s + LOOKAHEAD_S, step: access_step };
    let table = access_table(&sats, &stations, span);
    let waits = table
        .per_station
        .iter()
        .map(|c| {
            let s = site_stats(c, horizon_s, step_s, q);
            (s.quantile_exact_s, s.quantile_sampled_s)
        })
        .collect();
    (waits, table.unresolved_touches)
}

/// A stationary site from finite degrees.
pub fn site_deg(lat_deg: f64, lon_deg: f64) -> Option<Site> {
    Some(Site::new(Radians::from_degrees(lat_deg)?, Radians::from_degrees(lon_deg)?, Motion::Stationary))
}
