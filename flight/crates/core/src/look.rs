//! What an instrument on a satellite sees of the Sun, the Moon and the Earth, when it is fixed to a body that follows its orbit.

use crate::input::{row, Answer, Fields};
use crate::orbit::Orbit;
use crate::search::{length, parallel, peak, rest, union, windows, Span};
use crate::sky::{dot, moon, norm, plus, unit, AU, DAY, RADIUS, V3};
use serde_json::{json, Value};

const SUN_KM: f64 = 695_700.0;
const MOON_KM: f64 = 1_737.4;
const HOUR: f64 = 3600.0;

/// One day: the time in which the Sun disturbs, the Moon, one of the two, and the least room to each with its moment.
struct Day {
    spans: [Vec<Span>; 2],
    least: [(f64, f64); 2],
}

/// See the Python layer for the names of the inputs and results.
pub fn look(f: &Fields) -> Answer<Value> {
    let orbit = Orbit::read(f, true)?;
    let days = f.num("days", 1.0, 400.0)?.floor() as usize;
    let step = f.or("step_s", 60.0, 1.0, 300.0)?;
    let axis = unit(row::<3>(f.get("axis").ok_or("axis is missing: [forward, left, up].")?, "axis")?);
    let keep =
        [f.or("sun_deg", 0.0, 0.0, 180.0)?, f.or("moon_deg", 0.0, 0.0, 180.0)?, f.or("earth_deg", 0.0, 0.0, 180.0)?].map(f64::to_radians);
    f.done()?;
    if !axis.iter().all(|x| x.is_finite()) {
        return Err("axis must not be zero.".into());
    }
    let path = orbit.path(orbit.model, 0.0)?;
    let period = days as f64 * DAY;
    let sun = orbit.sun(0.0, period);
    let moons: Vec<V3> = (0..=days * 24 + 1).map(|k| moon(orbit.epoch.j2000(k as f64 * HOUR))).collect();
    // Room between the edge of a body and the angle that it has to keep from the axis of the instrument.
    let room = |body: usize, t: f64| {
        let r = path.eci(t);
        let (at, radius) = if body == 0 {
            (sun.at(t).map(|x| x * AU), SUN_KM)
        } else {
            let k = (t / HOUR) as usize;
            (plus(moons[k], t / HOUR - k as f64, plus(moons[k + 1], -1.0, moons[k])), MOON_KM)
        };
        let line = plus(at, -1.0, r);
        let [ahead, left, up] = path.axes(t);
        let eye = plus(plus(ahead.map(|x| x * axis[0]), axis[1], left), axis[2], up);
        let far = norm(line);
        (dot(eye, line) / far).clamp(-1.0, 1.0).acos() - (radius / far).asin() - keep[body]
    };
    // The Sun disturbs nobody from behind the Earth. The Moon is taken as if it did.
    let disturbs = |body: usize, t: f64| {
        let inside = -room(body, t);
        if body == 0 {
            inside.min(orbit.earth.light(path.eci(t), sun.at(t)))
        } else {
            inside
        }
    };
    let count = (DAY / step).ceil() as usize;
    let step = DAY / count as f64;
    let all: Vec<Day> = parallel(days, |d| {
        let from = d as f64 * DAY;
        let each = [0, 1].map(|body| {
            let samples: Vec<f64> = (0..=count).map(|k| disturbs(body, from + k as f64 * step)).collect();
            let spans = if keep[body] > 0.0 { windows(from, step, &samples, |t| disturbs(body, t)) } else { vec![] };
            let near =
                (0..=count).map(|k| (k, room(body, from + k as f64 * step))).fold((0, f64::MAX), |a, b| if b.1 < a.1 { b } else { a }).0;
            let (a, b) = (from + near.saturating_sub(1) as f64 * step, (from + (near + 1) as f64 * step).min(period));
            let (at, top) = peak(&|t| -room(body, t), a, b);
            (spans, (-top, at))
        });
        let [(a, x), (b, y)] = each;
        Day { spans: [a, b], least: [x, y] }
    });
    let share: Vec<f64> = all
        .iter()
        .enumerate()
        .map(|(d, day)| {
            let busy = union(day.spans.iter().flatten().copied().collect());
            length(&rest([d as f64 * DAY, (d + 1) as f64 * DAY], &busy)) / DAY
        })
        .collect();
    let body = |k: usize| {
        let (least, at) = all.iter().map(|d| d.least[k]).fold((f64::MAX, 0.0), |a, b| if b.0 < a.0 { b } else { a });
        json!({"room_deg": least.to_degrees(), "at_s": at, "hours": all.iter().map(|d| length(&d.spans[k])).sum::<f64>() / HOUR})
    };
    let earth = (-axis[2]).clamp(-1.0, 1.0).acos() - (RADIUS / orbit.at.a).asin() - keep[2];
    let worst = (0..days).fold(0, |a, b| if share[b] < share[a] { b } else { a });
    Ok(json!({"sun": body(0), "moon": body(1), "earth_deg": earth.to_degrees(), "clear_share": share.iter().sum::<f64>() / days as f64,
        "worst_day": worst, "by_day": share}))
}
