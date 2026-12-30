//! Small laws of the rocket and of the link. Heights over a sphere of the equatorial radius.

use crate::input::{Answer, Fields};
use crate::search::peak;
use crate::sky::{DAY, G0, MU, RADIUS};
use serde_json::{json, Value};
use std::f64::consts::{FRAC_PI_2, PI};

type Law = fn(&Fields) -> Answer<Value>;

/// Picks the law and refuses inputs that it does not read.
pub fn rocket(f: &Fields) -> Answer<Value> {
    let laws: [(&str, Law); 5] =
        [("propellant", propellant), ("hohmann", hohmann), ("spiral", spiral), ("dispose", dispose), ("link", link)];
    if f.get("law").is_none() {
        return Err("law is missing: \"propellant\", \"hohmann\", \"spiral\", \"dispose\" or \"link\".".into());
    }
    let out = f.choice("law", &laws)?(f)?;
    f.done()?;
    Ok(out)
}

/// Exactly one of the inputs, by its place in the list.
fn one_of(f: &Fields, keys: &[(&'static str, f64, f64)]) -> Answer<(usize, f64)> {
    let mut given = Vec::new();
    for (k, (key, low, high)) in keys.iter().enumerate() {
        given.extend(f.maybe(key, *low, *high)?.map(|v| (k, v)));
    }
    match given[..] {
        [one] => Ok(one),
        _ => Err(format!("Give exactly one of {}.", keys.iter().map(|k| k.0).collect::<Vec<_>>().join(", "))),
    }
}

fn propellant(f: &Fields) -> Answer<Value> {
    let exhaust = f.num("isp_s", 1.0, 1e6)? * G0;
    let mass = one_of(f, &[("dry_kg", 1e-6, 1e9), ("wet_kg", 1e-6, 1e9)])?;
    let push = one_of(f, &[("delta_v_m_s", 0.0, 1e6), ("propellant_kg", 0.0, 1e9)])?;
    let (dry, used) = match (mass, push) {
        ((0, dry), (0, dv)) => (dry, dry * (dv / exhaust).exp_m1()),
        ((0, dry), (_, used)) => (dry, used),
        ((_, wet), (0, dv)) => (wet * (-dv / exhaust).exp(), -wet * (-dv / exhaust).exp_m1()),
        ((_, wet), (_, used)) => (wet - used, used),
    };
    if dry <= 0.0 {
        return Err("propellant_kg must be less than wet_kg.".into());
    }
    let dv = if push.0 == 0 { push.1 } else { exhaust * (used / dry).ln_1p() };
    Ok(json!({"delta_v_m_s": dv, "propellant_kg": used, "dry_kg": dry, "wet_kg": dry + used}))
}

fn heights(f: &Fields) -> Answer<[f64; 3]> {
    let height = |key| Ok::<_, String>(RADIUS + f.num(key, 80.0, 1e7)?);
    Ok([height("from_km")?, height("to_km")?, f.or("plane_change_deg", 0.0, 0.0, 180.0)?.to_radians()])
}

/// Speed, m/s, at radius `r` on an orbit of semi-major axis `a`.
fn speed(r: f64, a: f64) -> f64 {
    (MU * (2.0 / r - 1.0 / a)).sqrt() * 1000.0
}

/// The change between two speeds with an angle between them.
fn change(a: f64, b: f64, angle: f64) -> f64 {
    // This form keeps its digits when both speeds are close.
    ((a - b).powi(2) + 4.0 * a * b * (0.5 * angle).sin().powi(2)).sqrt()
}

fn hohmann(f: &Fields) -> Answer<Value> {
    let [r1, r2, turn] = heights(f)?;
    let a = 0.5 * (r1 + r2);
    let burns = |share: f64| [change(speed(r1, r1), speed(r1, a), share * turn), change(speed(r2, a), speed(r2, r2), (1.0 - share) * turn)];
    let total = |share: f64| burns(share).iter().sum::<f64>();
    let share = if turn > 0.0 {
        // The best of a hundred, then the best around it: a large turn can have two good shares.
        let best = (0..=100).map(|k| f64::from(k) / 100.0).min_by(|a, b| total(*a).total_cmp(&total(*b))).unwrap_or(0.0);
        let (low, high) = ((best - 0.01).max(0.0), (best + 0.01).min(1.0));
        // `peak` stops at a width of 0.01: stretch the share so that this is a millionth.
        peak(&|x| -total(x * 1e-4), low * 1e4, high * 1e4).0 * 1e-4
    } else {
        0.0
    };
    let [first, second] = burns(share);
    Ok(json!({"first_m_s": first, "second_m_s": second, "delta_v_m_s": first + second,
        "first_turn_deg": (share * turn).to_degrees(), "hours": PI * (a.powi(3) / MU).sqrt() / 3600.0}))
}

/// Circle to circle under a small steady push (Edelbaum, 1961). From 114.6 degrees on, it is best to spiral out and back.
fn spiral(f: &Fields) -> Answer<Value> {
    let [r1, r2, turn] = heights(f)?;
    let (v1, v2) = (speed(r1, r1), speed(r2, r2));
    let dv = if turn >= 2.0 { v1 + v2 } else { change(v1, v2, FRAC_PI_2 * turn) };
    let mut out = json!({"delta_v_m_s": dv});
    if let Some(push) = f.maybe("accel_m_s2", 1e-12, 100.0)? {
        out["days"] = (dv / push / DAY).into();
    } else if let Some(newton) = f.maybe("thrust_n", 1e-9, 1e6)? {
        let (exhaust, wet) = (f.num("isp_s", 1.0, 1e6)? * G0, f.num("wet_kg", 1e-6, 1e9)?);
        let used = -wet * (-dv / exhaust).exp_m1();
        out["propellant_kg"] = used.into();
        out["days"] = (used * exhaust / newton / DAY).into();
    }
    Ok(out)
}

fn dispose(f: &Fields) -> Answer<Value> {
    let r = RADIUS + f.num("altitude_km", 80.0, 1e7)?;
    let perigee = RADIUS + f.num("perigee_km", -6_000.0, r - RADIUS)?;
    Ok(json!({"delta_v_m_s": speed(r, r) - speed(r, 0.5 * (r + perigee))}))
}

fn link(f: &Fields) -> Answer<Value> {
    let r = RADIUS + f.num("altitude_km", 1.0, 1e7)?;
    let ratio = RADIUS / r;
    let far = ratio.acos();
    let given = one_of(f, &[("elevation_deg", 0.0, 90.0), ("look_deg", 0.0, 90.0), ("ground_km", 0.0, 21_000.0)])?;
    // The angle at the centre of the Earth between the satellite and the place.
    let angle = match given {
        (0, elevation) => (ratio * elevation.to_radians().cos()).acos() - elevation.to_radians(),
        (1, look) => {
            let edge = look.to_radians().sin() / ratio;
            if edge > 1.0 {
                return Err(format!("look_deg must be at most {:.3}: beyond it the line misses the Earth.", ratio.asin().to_degrees()));
            }
            edge.asin() - look.to_radians()
        }
        (_, ground) if ground / RADIUS <= far => ground / RADIUS,
        _ => return Err(format!("ground_km must be at most {:.1}: beyond it the satellite is below the horizon.", far * RADIUS)),
    };
    let elevation = (angle.cos() - ratio).atan2(angle.sin());
    let look = FRAC_PI_2 - angle - elevation;
    let (tilt, around) = (f.or("tilt_deg", 0.0, 0.0, 180.0)?.to_radians(), f.or("around_deg", 0.0, -360.0, 360.0)?.to_radians());
    let off = (tilt.cos() * look.cos() + tilt.sin() * look.sin() * around.cos()).clamp(-1.0, 1.0).acos();
    Ok(json!({"elevation_deg": elevation.to_degrees(), "look_deg": look.to_degrees(), "off_axis_deg": off.to_degrees(),
        "ground_km": angle * RADIUS, "footprint_km": angle * RADIUS, "earth_angle_deg": angle.to_degrees(),
        "range_km": (r * r + RADIUS * RADIUS - 2.0 * r * RADIUS * angle.cos()).sqrt()}))
}
