//! The numbers of one orbit, its track, and how far the quick models drift from the integrated one.

use crate::input::{Answer, Fields};
use crate::numerical::Forces;
use crate::orbit::{axes, Model, Orbit, Path, QUICK};
use crate::search::{length, rest, windows};
use crate::sky::{cross, dot, norm, plus, unit, DAY, RADIUS, SPIN, V3};
use serde_json::{json, Value};
use std::f64::consts::{PI, TAU};

/// Period, node drift and drift of the argument of latitude, measured over a day of the integrated path.
fn measured(orbit: &Orbit, path: &Path, until: f64) -> Answer<(f64, f64)> {
    let height = |t: f64| path.eci(t)[2];
    let step = orbit.period() / 40.0;
    let samples: Vec<f64> = (0..=(until / step) as usize).map(|k| height(k as f64 * step)).collect();
    let north = windows(0.0, step, &samples, height);
    // The first span may have begun before the start, so its beginning is no crossing.
    let nodes: Vec<f64> = north.iter().map(|s| s[0]).filter(|&t| t > 0.0).collect();
    let [first, .., last] = nodes[..] else { return Err("inclination_deg is too close to the equator to measure a node.".into()) };
    let angle = |t: f64| {
        let r = path.eci(t);
        r[1].atan2(r[0])
    };
    let turned = (angle(last) - angle(first) + PI).rem_euclid(TAU) - PI;
    Ok(((last - first) / (nodes.len() - 1) as f64, turned / (last - first)))
}

/// See the Python layer for the names of the results.
pub fn orbit(f: &Fields) -> Answer<Value> {
    let orbit = Orbit::read(f, false)?;
    f.done()?;
    let (at, mut rates) = (orbit.at, orbit.at.rates(orbit.model));
    let mut period = TAU / rates.u();
    if orbit.model == Model::Numerical {
        let until = (16.0 * period).max(DAY);
        (period, rates.node) = measured(&orbit, &orbit.path(Model::Numerical, until)?, until)?;
        rates.anomaly = TAU / period - rates.perigee;
    }
    let path = Path::mean(at, rates, &orbit.epoch);

    // One orbit every six hours of the year that follows.
    let days = 365.25;
    let light = orbit.sun(0.0, (days + 1.0) * DAY + period);
    let mut beta = [f64::INFINITY, f64::NEG_INFINITY];
    let mut dark = [f64::INFINITY, f64::NEG_INFINITY];
    let (mut worst, mut total, count) = (0.0, 0.0, (days * 4.0) as usize + 1);
    let beta_at = |t: f64| {
        let ((sn, cn), (si, ci)) = ((at.node + rates.node * t).sin_cos(), at.i.sin_cos());
        dot([sn * si, -cn * si, ci], light.at(t)).asin().to_degrees()
    };
    for k in 0..count {
        let from = k as f64 * DAY / 4.0;
        let b = beta_at(from);
        beta = [beta[0].min(b), beta[1].max(b)];
        let lit = |t: f64| orbit.earth.light(path.eci(t), light.at(t));
        let step = period / 48.0;
        let samples: Vec<f64> = (0..=48).map(|j| lit(from + j as f64 * step)).collect();
        let shadow = length(&rest([from, from + period], &windows(from, step, &samples, lit)));
        total += shadow;
        if shadow > dark[1] {
            worst = from;
        }
        dark = [dark[0].min(shadow), dark[1].max(shadow)];
    }

    // Mean over an orbit, from the way made in each second of 360.
    let speed = |at: &dyn Fn(f64) -> V3| {
        let way = |k: u32| f64::from(k) * period / 360.0;
        (0..360).map(|k| norm(plus(at(way(k) + 0.5), -1.0, at(way(k) - 0.5)))).sum::<f64>() / 360.0
    };
    Ok(json!({
        "altitude_km": at.a - RADIUS, "semi_major_axis_km": at.a, "eccentricity": at.e,
        "inclination_deg": at.i.to_degrees(), "raan_deg": at.node.to_degrees().rem_euclid(360.0), "ltan_h": orbit.epoch.hours_at(at.node),
        "period_s": period, "keplerian_period_s": TAU / at.motion(), "revs_per_day": DAY / period,
        "speed_km_s": speed(&|t| path.eci(t)), "ground_speed_km_s": speed(&|t| unit(path.ecef(t)).map(|x| x * RADIUS)),
        "raan_rate_deg_day": rates.node.to_degrees() * DAY, "arg_perigee_rate_deg_day": rates.perigee.to_degrees() * DAY,
        "u_rate_deg_s": rates.u().to_degrees(), "track_shift_km": (SPIN - rates.node) * period * RADIUS,
        "beta_deg": beta_at(0.0), "beta_min_deg": beta[0], "beta_max_deg": beta[1],
        "eclipse_min_s": dark[0], "eclipse_max_s": dark[1], "eclipse_max_day": worst / DAY, "eclipse_max_date": orbit.epoch.text(worst),
        "sunlit_share": 1.0 - total / count as f64 / period,
    }))
}

/// See the Python layer.
pub fn track(f: &Fields) -> Answer<Value> {
    let orbit = Orbit::read(f, false)?;
    let from = f.or("from_s", 0.0, 0.0, 1e9)?;
    let duration = f.num("duration_s", 0.0, 1e9)?;
    let step = f.or("step_s", 60.0, 1e-3, 1e7)?;
    f.done()?;
    if duration / step > 5e6 {
        return Err("step_s is too small for duration_s: at most 5 million positions.".into());
    }
    let path = orbit.path(orbit.model, from + duration)?;
    let sun = orbit.sun(from, from + duration);
    let times: Vec<f64> = (0..=(duration / step + 1e-9) as usize).map(|k| from + k as f64 * step).collect();
    let mut out = json!({});
    let mut keep = |key: &str, value: &dyn Fn(f64) -> Value| out[key] = times.iter().map(|&t| value(t)).collect();
    let ground = |t: f64| orbit.earth.geodetic(path.ecef(t));
    keep("t_s", &|t| t.into());
    keep("eci_km", &|t| json!(path.state(t).0));
    keep("eci_km_s", &|t| json!(path.state(t).1));
    keep("ecef_km", &|t| json!(path.ecef(t)));
    keep("lat_deg", &|t| ground(t)[0].to_degrees().into());
    keep("lon_deg", &|t| ground(t)[1].to_degrees().into());
    keep("alt_km", &|t| ground(t)[2].into());
    keep("sunlit", &|t| i32::from(orbit.earth.light(path.eci(t), sun.at(t)) > 0.0).into());
    Ok(out)
}

/// Angle ahead along the track and angle between the nodes, rad, of a second satellite against a first; then how far it is out
/// of the first one's plane, above it, and away, and the radius of the first, km.
fn apart((r, v): (V3, V3), (q, w): (V3, V3)) -> ([f64; 2], [f64; 4]) {
    let [ahead, left, up] = axes((r, v));
    let off = [dot(q, left).abs(), (norm(q) - norm(r)).abs(), norm(plus(q, -1.0, r)), norm(r)];
    if left[2].abs() > 0.9998 {
        // Within a degree of the equator the node says nothing, and the planes stay close.
        return ([dot(q, ahead).atan2(dot(q, up)), 0.0], off);
    }
    let place = |r: V3, normal: V3| {
        let node = unit([-normal[1], normal[0], 0.0]);
        [dot(r, cross(normal, node)).atan2(dot(r, node)), node[1].atan2(node[0])]
    };
    let ([u, node], [u2, node2]) = (place(r, left), place(q, unit(cross(q, w))));
    ([u2 - u, node2 - node], off)
}

/// See the Python layer.
pub fn compare(f: &Fields) -> Answer<Value> {
    let mut orbit = Orbit::read(f, true)?;
    orbit.forces = Forces::parts(f.flag("sun_moon", false)?, f.part("drag")?)?;
    let mut days: Vec<f64> = f.list("days")?.iter().map(|v| crate::input::number(v, "days", 0.1, 400.0)).collect::<Answer<_>>()?;
    f.done()?;
    if days.is_empty() {
        days = vec![1.0, 7.0, 30.0];
    }
    days.sort_by(f64::total_cmp);
    let period = orbit.period();
    let last = days[days.len() - 1] * DAY;
    let truth = orbit.path(Model::Numerical, last)?;
    let mut rows = Vec::new();
    for (name, model) in [QUICK[1], QUICK[0], QUICK[2]] {
        let path = orbit.path(model, last)?;
        let (mut angles, mut t) = ([0.0; 2], 0.0);
        let step = period / 32.0;
        for &day in &days {
            let end = day * DAY;
            let (mut sum, mut far, mut count) = (0.0, [0.0_f64; 4], 0.0);
            while t <= end {
                let (now, off) = apart(truth.state(t), path.state(t));
                for (sum, new) in angles.iter_mut().zip(now) {
                    *sum += (new - *sum + PI).rem_euclid(TAU) - PI;
                }
                if t > end - period {
                    sum += angles[0] + angles[1] * orbit.at.i.cos();
                    count += 1.0;
                    far = [far[0].max(off[0]), far[1].max(off[1]), far[2].max(off[2]), off[3]];
                }
                t += step;
            }
            let along = sum / count;
            rows.push(json!({"model": name, "day": day, "distance_km": far[2], "along_km": along * far[3],
                "along_s": along * period / TAU, "cross_km": far[0], "radial_km": far[1]}));
        }
    }
    Ok(json!({"rows": rows}))
}
