//! `daily_capacity_screen`: the spec's screening slice. Exact daily demand versus a capacity
//! bound to one explicitly selected source and basis (gross ratings take the loss lever once;
//! net ratings take none), optional next-pass timing, illustrative build and launch cost and
//! a launch-package price sweep. A daily average never implies continuous service.

use crate::coverage_screen::{check_budget, quantile_decision, site_deg, waits_at, walker_text};
use crate::error::{Checked, Code, Envelope, InputError};
use crate::exact::Ratio;
use crate::input::{exact, field, join, keys, list, unique, within, within_int, ComparisonIn, CostIn, Nullable, WalkerIn};
use crate::orbit::WalkerConfig;
use crate::site::Site;
use serde::Deserialize;
use serde_json::{json, Value};
use std::cmp::Ordering;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Basis {
    Gross,
    Net,
    Unknown,
}

impl Basis {
    fn as_str(self) -> &'static str {
        match self {
            Basis::Gross => "gross",
            Basis::Net => "net",
            Basis::Unknown => "unknown",
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SourceIn {
    id: String,
    msgs_per_sat_per_day: f64,
    basis: Basis,
    locator: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct OptionIn {
    satellites: u32,
    planes: Nullable<u32>,
    walker: Nullable<WalkerIn>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum MarginComparison {
    Inclusive,
    Strict,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct TimingIn {
    elevation_mask_deg: f64,
    latitudes_deg: Vec<f64>,
    longitude_deg: f64,
    horizon_h: f64,
    sample_step_s: f64,
    access_step_s: f64,
    wait_quantile: f64,
    wait_limit_min: f64,
    comparison: ComparisonIn,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SweepIn {
    planes: u32,
    prices_eur: Vec<u64>,
}

fn ratio_json(r: Ratio) -> Value {
    json!({"exact": r.exact_text(), "value": r.to_f64()})
}

fn overflow(path: &str) -> InputError {
    InputError::new(Code::Range, path, "exact arithmetic overflow; values too large")
}

struct Binding {
    bound: Option<(String, Basis, Ratio)>,
    value: Value,
}

fn bind(sources: &[SourceIn], selected: Option<&str>, loss: Option<Ratio>, path: &str) -> Checked<Binding> {
    let mut conflicts = Vec::new();
    for (i, a) in sources.iter().enumerate() {
        for b in &sources[i + 1..] {
            if a.basis != b.basis {
                conflicts.push(json!({
                    "sources": [a.id, b.id], "bases": [a.basis.as_str(), b.basis.as_str()],
                    "same_number": a.msgs_per_sat_per_day.total_cmp(&b.msgs_per_sat_per_day) == Ordering::Equal,
                }));
            }
        }
    }
    let blocked = |reason: String, source: Option<&SourceIn>| Binding {
        bound: None,
        value: json!({
            "status": "blocked", "source": source.map(|s| &s.id), "basis": source.map(|s| s.basis.as_str()),
            "method": Value::Null, "reason": reason, "conflicts": conflicts,
        }),
    };
    let Some(id) = selected else {
        let why = if conflicts.is_empty() {
            "no capacity source selected; demand and question are kept, no capacity result is bound".to_string()
        } else {
            "no capacity source selected and the sources define the rating differently; conflicting definitions block selection".to_string()
        };
        return Ok(blocked(why, None));
    };
    let source = sources
        .iter()
        .find(|s| s.id == id)
        .ok_or_else(|| InputError::new(Code::Inconsistent, &join(path, "selected_source"), format!("unknown source `{id}`")))?;
    let raw = exact(&format!("{path}.capacity_sources"), source.msgs_per_sat_per_day)?;
    let (method, effective) = match (source.basis, loss) {
        (Basis::Unknown, _) => return Ok(blocked("the selected source does not state whether its rating is gross or net".into(), Some(source))),
        (Basis::Gross, None) => return Ok(blocked("gross rating selected but the loss basis is omitted: no binding to the pre-loss method".into(), Some(source))),
        (Basis::Net, Some(_)) => {
            return Ok(blocked(
                "net rating selected with a loss lever: loss would be applied twice, and a net figure cannot be extrapolated to another loss rate".into(),
                Some(source),
            ))
        }
        (Basis::Gross, Some(l)) => {
            let keep = Ratio::integer(1).checked_sub(l.checked_div(Ratio::integer(100)).ok_or_else(|| overflow(path))?).ok_or_else(|| overflow(path))?;
            ("gross rating x (1 - loss): loss applied once", raw.checked_mul(keep).ok_or_else(|| overflow(path))?)
        }
        (Basis::Net, None) => ("net rating at its stated operating point: fixed-point comparison, no loss lever", raw),
    };
    Ok(Binding {
        bound: Some((source.id.clone(), source.basis, effective)),
        value: json!({
            "status": "bound", "source": source.id, "basis": source.basis.as_str(), "locator": source.locator,
            "method": method, "per_satellite_per_day": ratio_json(effective),
            "reason": if conflicts.is_empty() { "explicit selection".to_string() } else { format!("explicit selection of `{}` resolves {} conflicting definition(s)", source.id, conflicts.len()) },
            "conflicts": conflicts,
        }),
    })
}

pub(super) fn reports_per_day(o: &serde_json::Map<String, Value>, p: &str) -> Checked<u64> {
    let interval = within_int(&join(p, "report_interval_min"), field(o, "report_interval_min", p)?, 1, 1_440, "report interval")?;
    if 1_440 % interval != 0 {
        return Err(InputError::new(Code::Inconsistent, &join(p, "report_interval_min"), "the report interval must divide 1440 minutes"));
    }
    Ok(1_440 / interval)
}

/// Runs a `daily_capacity_screen` scenario.
pub fn run(inputs: &Value, env: &mut Envelope) -> Checked<Value> {
    if inputs.get("regions").is_some() {
        return crate::contention::run(inputs, env);
    }
    let p = "inputs";
    let o = keys(
        inputs,
        p,
        &[
            "vessels",
            "report_interval_min",
            "loss_percent",
            "capacity_sources",
            "selected_source",
            "margin_comparison",
            "options",
            "timing",
            "cost",
            "package_price_sweep",
        ],
    )?;
    let vessels = within_int(&join(p, "vessels"), field(o, "vessels", p)?, 1, 100_000_000, "vessels")?;
    let reports = reports_per_day(o, p)?;
    let loss = match field::<Nullable<f64>>(o, "loss_percent", p)?.0 {
        None => None,
        Some(v) => {
            Some(exact(&join(p, "loss_percent"), within(&join(p, "loss_percent"), v, 0.0, 40.0, "loss (validated envelope 0-40 %)")?)?)
        }
    };
    let sources: Vec<SourceIn> = list(o, "capacity_sources", p, 0, 8)?;
    unique(&join(p, "capacity_sources"), sources.iter().map(|s| s.id.as_str()))?;
    for (i, s) in sources.iter().enumerate() {
        within(&format!("{p}.capacity_sources[{i}].msgs_per_sat_per_day"), s.msgs_per_sat_per_day, 1e-6, 1.0e10, "rating")?;
    }
    let selected: Nullable<String> = field(o, "selected_source", p)?;
    let comparison: MarginComparison = field(o, "margin_comparison", p)?;
    let options: Vec<OptionIn> = list(o, "options", p, 1, 16)?;
    let timing: Option<TimingIn> = field::<Nullable<TimingIn>>(o, "timing", p)?.0;
    let cost: Option<CostIn> = field::<Nullable<CostIn>>(o, "cost", p)?.0;
    if let Some(c) = &cost {
        c.check(&join(p, "cost"))?;
    }
    let sweep: Option<SweepIn> = field::<Nullable<SweepIn>>(o, "package_price_sweep", p)?.0;
    if sweep.is_some() && cost.is_none() {
        return Err(InputError::new(Code::Inconsistent, &join(p, "package_price_sweep"), "a price sweep needs `cost`"));
    }
    let mut configs: Vec<Option<WalkerConfig>> = Vec::new();
    for (i, opt) in options.iter().enumerate() {
        let at = format!("{p}.options[{i}]");
        within_int(&join(&at, "satellites"), u64::from(opt.satellites), 1, 100_000, "satellites")?;
        let config = match &opt.walker.0 {
            None => None,
            Some(w) => {
                let c = w.config(&join(&at, "walker"), env)?;
                if c.satellites != opt.satellites || opt.planes.0 != Some(c.planes) {
                    return Err(InputError::new(
                        Code::Inconsistent,
                        &join(&at, "walker"),
                        "walker satellites and planes must equal the option's",
                    ));
                }
                Some(c)
            }
        };
        if let Some(planes) = opt.planes.0 {
            if planes == 0 || opt.satellites % planes != 0 {
                return Err(InputError::new(Code::Inconsistent, &join(&at, "planes"), "planes must divide the satellites"));
            }
        }
        configs.push(config);
    }
    let demand = Ratio::integer(i128::from(vessels)).checked_mul(Ratio::integer(i128::from(reports))).ok_or_else(|| overflow(p))?;
    let binding = bind(&sources, selected.0.as_deref(), loss, p)?;

    // Timing case.
    let mut timing_rows: Vec<Option<Value>> = vec![None; options.len()];
    let mut timing_ok: Vec<Option<bool>> = vec![None; options.len()];
    let mut timing_text = "no timing input";
    if let Some(t) = &timing {
        let at = join(p, "timing");
        timing_text = "evaluated";
        let mask = within(&join(&at, "elevation_mask_deg"), t.elevation_mask_deg, 0.0, 60.0, "elevation mask")?.to_radians();
        within(&join(&at, "longitude_deg"), t.longitude_deg, -180.0, 180.0, "longitude")?;
        if t.latitudes_deg.is_empty() || t.latitudes_deg.len() > 37 {
            return Err(InputError::new(Code::Range, &join(&at, "latitudes_deg"), "1 to 37 latitudes"));
        }
        let mut sites: Vec<Site> = Vec::new();
        for (i, lat) in t.latitudes_deg.iter().enumerate() {
            let lat = within(&format!("{at}.latitudes_deg[{i}]"), *lat, -90.0, 90.0, "latitude")?;
            sites.push(site_deg(lat, t.longitude_deg).ok_or_else(|| InputError::new(Code::Range, &at, "angle not finite"))?);
        }
        let horizon_s = within(&join(&at, "horizon_h"), t.horizon_h, 0.25, 720.0, "horizon")? * 3_600.0;
        let step = within(&join(&at, "sample_step_s"), t.sample_step_s, 1.0, 3_600.0, "sample step")?;
        let access_step = within(&join(&at, "access_step_s"), t.access_step_s, 1.0, 120.0, "access step")?;
        let q = within(&join(&at, "wait_quantile"), t.wait_quantile, 0.5, 0.999, "wait quantile")?;
        let limit_s = within(&join(&at, "wait_limit_min"), t.wait_limit_min, 0.01, 10_000.0, "wait limit")? * 60.0;
        let total: usize = configs.iter().flatten().map(|c| c.satellites as usize).sum();
        check_budget(env, &at, total, sites.len(), horizon_s + crate::constants::LOOKAHEAD_S, access_step);
        env.close()?;
        for (i, config) in configs.iter().enumerate() {
            let Some(config) = config else { continue };
            let (waits, unresolved) = waits_at(config, &sites, mask, horizon_s, step, access_step, q);
            let worst = waits.iter().enumerate().max_by(|a, b| a.1 .0.total_cmp(&b.1 .0)).map(|(k, w)| (k, w.0));
            let worst_sampled = waits.iter().try_fold(0.0f64, |acc, w| w.1.map(|v| acc.max(v)));
            let (wk, we) = worst.unwrap_or((0, 0.0));
            let ok = quantile_decision(we, worst_sampled, limit_s, t.comparison.core());
            timing_ok[i] = ok;
            timing_rows[i] = Some(json!({
                "walker": walker_text(config),
                "per_latitude": t.latitudes_deg.iter().zip(&waits).map(|(lat, w)| json!({
                    "lat_deg": lat, "wait_exact_min": w.0 / 60.0, "wait_sampled_min": w.1.map(|v| v / 60.0),
                })).collect::<Vec<_>>(),
                "worst_latitude_deg": t.latitudes_deg.get(wk), "worst_exact_min": we / 60.0,
                "worst_sampled_min": worst_sampled.map(|v| v / 60.0), "ok": ok, "unresolved_touches": unresolved,
            }));
        }
    }

    let mut rows = Vec::new();
    let mut capacity_ok_list = Vec::new();
    let mut meets_list = Vec::new();
    for (i, opt) in options.iter().enumerate() {
        let capacity = match &binding.bound {
            Some((_, _, per_sat)) => Some(per_sat.checked_mul(Ratio::integer(i128::from(opt.satellites))).ok_or_else(|| overflow(p))?),
            None => None,
        };
        let margin = match capacity {
            Some(c) => Some(c.checked_sub(demand).ok_or_else(|| overflow(p))?),
            None => None,
        };
        let capacity_ok = margin.and_then(|m| m.compare(Ratio::integer(0))).map(|order| match comparison {
            MarginComparison::Inclusive => order != Ordering::Less,
            MarginComparison::Strict => order == Ordering::Greater,
        });
        let timing_status = match (&timing, &configs[i]) {
            (None, _) => "no_timing_input",
            (Some(_), None) => "no_timing_case",
            (Some(_), Some(_)) => match timing_ok[i] {
                Some(true) => "meets",
                Some(false) => "fails",
                None => "undetermined",
            },
        };
        let (meets, reason) = match (capacity_ok, timing_ok[i]) {
            (None, _) => (None, "no capacity source is bound".to_string()),
            (Some(false), _) => (Some(false), "daily capacity margin does not clear the demand".to_string()),
            (Some(true), Some(true)) => (Some(true), "daily capacity margin and next-pass wait both clear".to_string()),
            (Some(true), Some(false)) => (Some(false), "next-pass wait fails at the worst latitude".to_string()),
            (Some(true), None) => (None, format!("capacity clears but timing is {}", timing_status.replace('_', " "))),
        };
        let planes = opt.planes.0;
        let cost_value = match (&cost, planes) {
            (Some(c), Some(pl)) => c.cost(opt.satellites, pl).json(),
            _ => Value::Null,
        };
        capacity_ok_list.push(capacity_ok);
        meets_list.push(meets);
        rows.push(json!({
            "satellites": opt.satellites, "planes": planes, "phasing": configs[i].map(|c| c.phasing),
            "capacity": capacity.map(ratio_json), "margin": margin.map(ratio_json), "capacity_ok": capacity_ok,
            "timing": timing_rows[i], "timing_status": timing_status, "meets": meets, "meets_reason": reason,
            "cost": cost_value,
        }));
    }
    let smallest = options
        .iter()
        .zip(&meets_list)
        .filter(|(_, m)| **m == Some(true))
        .min_by_key(|(o, _)| o.satellites)
        .map(|(o, _)| json!({"satellites": o.satellites, "planes": o.planes.0}));
    let threshold = match (&sweep, &cost) {
        (Some(s), Some(c)) => Some(price_sweep(s, c, &options, &capacity_ok_list, &meets_list, &join(p, "package_price_sweep"))?),
        _ => None,
    };
    Ok(json!({
        "basis": "screening",
        "demand": {"exact": demand.exact_text(), "value": demand.to_f64(), "unit": "messages/day",
                   "formula": format!("{vessels} vessels x {reports} reports/day")},
        "loss_percent": loss.map(Ratio::exact_text),
        "binding": binding.value,
        "timing": timing_text,
        "options": rows,
        "smallest_meeting": smallest,
        "cost_threshold": threshold,
        "excludes": ["queueing", "retries", "access", "ground network", "delivery", "price beyond the illustrative inputs"],
        "assumptions": [
            "Demand is vessels times reports per day, spread evenly over the day.",
            "Capacity is satellites times the per-satellite daily rating on its stated basis: a gross rating is reduced by the stated loss; a net rating holds only at its own operating point.",
            "Timing is next-pass geometry at the listed latitudes on one meridian: spherical Earth, circular orbits, first-order J2 secular rates.",
        ],
        "limits": [
            "A daily average never implies continuous throughput or an inter-receipt gap bound.",
            "Next-pass wait is geometry only; it is not delivery to the server.",
            "Prices are illustrative inputs, never quotes.",
        ],
    }))
}

fn price_sweep(
    s: &SweepIn,
    c: &CostIn,
    options: &[OptionIn],
    capacity_ok: &[Option<bool>],
    meets: &[Option<bool>],
    path: &str,
) -> Checked<Value> {
    if s.prices_eur.is_empty() || s.prices_eur.len() > 32 {
        return Err(InputError::new(Code::Range, &join(path, "prices_eur"), "1 to 32 prices"));
    }
    if !options.iter().any(|o| o.planes.0 == Some(s.planes)) {
        return Err(InputError::new(Code::Inconsistent, &join(path, "planes"), "no option uses the swept plane count"));
    }
    let target = options
        .iter()
        .enumerate()
        .filter(|(i, o)| o.planes.0 == Some(s.planes) && capacity_ok[*i] == Some(true))
        .min_by_key(|(_, o)| o.satellites);
    let Some(target) = target else {
        return Ok(json!({"rows": [], "crossover_price_eur": null,
            "statement": "no option with the swept plane count clears daily capacity (or no capacity is bound); no cost crossover is stated"}));
    };
    let reference = options
        .iter()
        .enumerate()
        .filter(|(i, o)| o.planes.0.is_some_and(|pl| pl != s.planes) && meets[*i] == Some(true))
        .min_by_key(|(_, o)| c.cost(o.satellites, o.planes.0.unwrap_or(1)).total_eur);
    let Some((_, reference)) = reference else {
        return Ok(json!({"rows": [], "crossover_price_eur": null,
            "statement": "no option with another plane count meets the screen; no cost crossover is stated"}));
    };
    let ref_planes = reference.planes.0.unwrap_or(1);
    let ref_cost = c.cost(reference.satellites, ref_planes);
    let (ti, t) = target;
    let build = u128::from(t.satellites) * u128::from(c.build_per_satellite_eur);
    let per_plane = u128::from(s.planes) * u128::from(c.launch_per_plane_eur);
    let crossover = ref_cost.total_eur.checked_sub(build);
    let mut rows = Vec::new();
    for price in &s.prices_eur {
        let swept = CostIn {
            build_per_satellite_eur: c.build_per_satellite_eur,
            launch_per_plane_eur: c.launch_per_plane_eur,
            plane_packages: vec![crate::input::PackageIn { planes: s.planes, price_eur: *price }],
        };
        let tc = swept.cost(t.satellites, s.planes);
        rows.push(json!({
            "price_eur": price,
            "target": {"satellites": t.satellites, "planes": s.planes, "total_eur": tc.total_eur as f64, "launch_basis": tc.launch_basis},
            "reference": {"satellites": reference.satellites, "planes": ref_planes, "total_eur": ref_cost.total_eur as f64},
            "cheaper": match tc.total_eur.cmp(&ref_cost.total_eur) {
                Ordering::Less => "target", Ordering::Equal => "equal", Ordering::Greater => "reference" },
        }));
    }
    let service = match meets[ti] {
        Some(true) => "both options clear this screen, which still does not establish equal delivered service",
        Some(false) => "the target option fails this screen",
        None => "equal service is not established: the target option has no conclusive timing case",
    };
    let statement = match crossover {
        Some(x) if x < per_plane => format!(
            "{} satellites in {} planes cost less than {} in {} planes when the {}-plane package is below EUR {x}, equal at EUR {x}, more above; conditional: {service}.",
            t.satellites, s.planes, reference.satellites, ref_planes, s.planes
        ),
        Some(x) => format!("per-plane launch (EUR {per_plane}) already undercuts the EUR {x} crossover; the package price does not decide; conditional: {service}."),
        None => "the target's build cost alone exceeds the reference total; no crossover".to_string(),
    };
    Ok(json!({"rows": rows, "crossover_price_eur": crossover.map(|x| x as f64), "statement": statement,
              "assumption": "illustrative example prices, not quotes; a fee-only change leaves the service review unchanged"}))
}
