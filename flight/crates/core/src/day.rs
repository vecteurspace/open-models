//! One satellite in service: reads what it carries and whom it talks to, finds the light, the passes and the images, has them
//! stepped together, and names the results.

use crate::ground::{Earth, Place, Sight};
use crate::input::{number, row, Answer, Fields};
use crate::orbit::{Orbit, Path};
use crate::passes::{scan, sunlit, Daylight, Seen};
use crate::search::{both, length, peak, rest, Span};
use crate::service::{serve, Contact, Image, Outcome, Power, Task};
use crate::sky::{dot, Sun, DAY};
use serde_json::{json, Map, Value};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

struct Station {
    name: String,
    seen: Seen,
    /// Mbit/s by elevation, straight between the rows and level beyond them.
    rate: Vec<[f64; 2]>,
    booked: Vec<Span>,
}

struct Pass {
    station: usize,
    span: Span,
    highest: [f64; 2],
}

struct Target {
    name: String,
    look: f64,
}

fn named(f: &Fields) -> Answer<(String, [f64; 2])> {
    let name = f.text("name")?.ok_or_else(|| format!("{} is missing.", f.name("name")))?.to_owned();
    Ok((name, [f.num("lat", -90.0, 90.0)?, f.num("lon", -360.0, 360.0)?]))
}

fn station(f: &Fields, earth: Earth) -> Answer<Station> {
    let (name, at) = named(f)?;
    let place = Place::new(earth, at, f.or("alt_m", 0.0, -500.0, 9_000.0)? / 1000.0);
    let sight = Sight::new(f.or("mask_deg", 5.0, 0.0, 89.0)?, 0.0, None)?;
    let key = f.name("rate_mbps");
    let rate = match f.get("rate_mbps") {
        None => return Err(format!("{key} is missing.")),
        Some(Value::Array(rows)) if !rows.is_empty() => rows.iter().map(|r| row::<2>(r, &key)).collect::<Answer<Vec<_>>>()?,
        Some(one) => vec![[0.0, number(one, &key, 0.0, 1e6)?]],
    };
    if rate.windows(2).any(|w| w[1][0] <= w[0][0]) || rate.iter().any(|r| r[1] < 0.0) {
        return Err(format!("{key} must rise in elevation from row to row, with no rate below 0."));
    }
    let booked = f.rows::<2>("booked")?;
    if booked.iter().any(|b| b[1] <= b[0]) {
        return Err(format!("{} must hold [from, to] with to after from.", f.name("booked")));
    }
    f.done()?;
    Ok(Station { name, seen: (place, sight), rate, booked: crate::search::union(booked) })
}

fn level(rows: &[[f64; 2]], x: f64) -> f64 {
    let k = rows.partition_point(|r| r[0] < x);
    match (k.checked_sub(1).map(|j| rows[j]), rows.get(k)) {
        (Some(a), Some(b)) => a[1] + (b[1] - a[1]) * (x - a[0]) / (b[0] - a[0]),
        (Some(a), None) => a[1],
        (None, b) => b.map_or(0.0, |b| b[1]),
    }
}

/// One radio: it stays with the station it has, then takes the one that it sees longest.
fn contacts(passes: &[Pass]) -> Vec<(Contact, usize)> {
    let (mut out, mut t) = (Vec::new(), 0.0);
    loop {
        let seen = passes.iter().enumerate().filter(|(_, p)| p.span[0] <= t && p.span[1] > t);
        if let Some((k, p)) = seen.max_by(|a, b| a.1.span[1].total_cmp(&b.1.span[1])) {
            out.push((Contact { span: [t, p.span[1]], station: p.station }, k));
            t = p.span[1];
        } else if let Some(next) = passes.iter().find(|p| p.span[0] > t) {
            t = next.span[0];
        } else {
            return out;
        }
    }
}

/// Reads the power of the satellite. None when it has neither an array nor a battery.
fn power(f: &Fields) -> Answer<(Power, bool, bool)> {
    let mut p = Power { array_w: 0.0, normal: None, loads_w: [0.0; 3], battery_wh: 0.0, efficiency: 1.0, start: 1.0 };
    let (array, battery) = (f.part("array")?, f.part("battery")?);
    let has = (array.is_some() || battery.is_some(), battery.is_some());
    if let Some(a) = array {
        p.array_w = a.num("power_w", 0.0, 1e7)?;
        let fixed = a.choice("tracking", &[("sun", false), ("fixed", true)])?;
        match (fixed, a.get("normal")) {
            (true, Some(v)) => {
                let n: [f64; 3] = row(v, "array.normal")?;
                if crate::sky::norm(n) < 1e-9 {
                    return Err("array.normal must have a length.".into());
                }
                p.normal = Some(crate::sky::unit(n));
            }
            (true, None) => return Err("array.normal is missing: [forward, left, up].".into()),
            (false, Some(_)) => return Err("array.normal needs tracking \"fixed\".".into()),
            (false, None) => {}
        }
        a.done()?;
    }
    if let Some(l) = f.part("loads")? {
        p.loads_w = [l.or("base_w", 0.0, 0.0, 1e7)?, l.or("payload_w", 0.0, 0.0, 1e7)?, l.or("radio_w", 0.0, 0.0, 1e7)?];
        l.done()?;
    }
    if let Some(b) = battery {
        p.battery_wh = b.num("wh", 1e-3, 1e8)?;
        p.efficiency = b.or("efficiency", 0.9, 0.1, 1.0)?;
        p.start = b.or("start", 1.0, 0.0, 1.0)?;
        b.done()?;
    }
    Ok((p, has.0, has.1))
}

/// What the camera could take: one image at each pass, in order, at the smallest look angle that is free.
struct Chances {
    images: Vec<Image>,
    targets: Vec<Target>,
    due: usize,
    busy: usize,
    short: usize,
}

fn chances(f: &Fields, orbit: &Orbit, path: &Path, period: f64) -> Answer<(Chances, Option<[f64; 2]>)> {
    let mut out = Chances { images: Vec::new(), targets: Vec::new(), due: 0, busy: 0, short: 0 };
    let targets = f.each("targets")?;
    let share = f.maybe("imaging_share", 0.0, 1.0)?;
    let camera = f.part("camera")?;
    if share.is_some() && !targets.is_empty() {
        return Err("Give targets or imaging_share, not both.".into());
    }
    let Some(camera) = camera else {
        return if share.is_none() && targets.is_empty() { Ok((out, None)) } else { Err("camera is missing.".into()) };
    };
    let (seconds, gb) = (camera.num("seconds", 1e-3, 1e5)?, camera.num("gb", 0.0, 1e6)?);
    let (most, least) = (camera.maybe("max_look_deg", 0.0, 90.0)?, camera.maybe("sun_min_deg", -90.0, 90.0)?);
    if let Some(share) = share {
        camera.done()?;
        return Ok((out, Some([share, gb / seconds])));
    }
    let side = camera.choice("side", &Sight::SIDES)?;
    let sight = Sight::new(0.0, camera.or("min_look_deg", 0.0, 0.0, 89.0)?, Some(most.ok_or("camera.max_look_deg is missing.")?))?
        .abeam(side, seconds);
    camera.done()?;
    let mut names = Vec::new();
    let mut seen: Vec<Seen> = Vec::new();
    for t in &targets {
        let (name, at) = named(t)?;
        t.done()?;
        names.push(name);
        seen.push((Place::new(orbit.earth, at, 0.0), sight));
    }
    let daylight = least.map(|h| Daylight { sun: orbit.sun(0.0, period), sin_least: h.to_radians().sin(), epoch: orbit.epoch });
    let mut all: Vec<(f64, Span, usize, f64)> = Vec::new();
    for (k, spans) in scan(std::slice::from_ref(path), &seen, [0.0, period], 30.0).remove(0).into_iter().enumerate() {
        let spans = daylight.as_ref().map_or_else(|| spans.clone(), |d| both(&spans, &d.spans(&seen[k].0, [0.0, period])));
        for span in spans {
            let (best, _) = peak(&|t| seen[k].0.cos_look(path.ecef(t)), span[0], span[1]);
            all.push((best, span, k, 0.0));
        }
    }
    all.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
    out.due = all.len();
    let mut free = 0.0;
    for (best, [from, to], k, _) in all {
        if to - from < seconds {
            out.short += 1;
            continue;
        }
        let start = (best - 0.5 * seconds).clamp(from, to - seconds).max(free);
        if start + seconds > to {
            out.busy += 1;
            continue;
        }
        free = start + seconds;
        out.images.push(Image { span: [start, free], gb });
        let look = seen[k].0.cos_look(path.ecef(start + 0.5 * seconds)).min(1.0).acos().to_degrees();
        out.targets.push(Target { name: names[k].clone(), look });
    }
    Ok((out, None))
}

/// Where the satellite is in these days, its light, passes and images: all that its loads, its battery and the size of its array
/// do not change. Whoever looks for the right battery asks for the same days again and again.
struct Ground {
    orbit: Orbit,
    period: f64,
    step: f64,
    stations: Vec<Station>,
    recorder: [f64; 2],
    path: Path,
    chances: Chances,
    even: Option<[f64; 2]>,
    sun: Sun,
    lit: Vec<Span>,
    passes: Vec<Pass>,
    used: Vec<Contact>,
    pass_of: Vec<usize>,
    /// How much of a fixed array the Sun sees, step by step.
    facing: OnceLock<Vec<f64>>,
}

/// The last ones asked for: 48 satellites of a fleet, and what stands beside them.
static KEPT: Mutex<VecDeque<(String, Arc<Ground>)>> = Mutex::new(VecDeque::new());
const MOST: usize = 64;

fn kept(f: &Fields) -> Answer<Arc<Ground>> {
    let key = f.without(&["loads", "battery", "array.power_w"]);
    let held = || KEPT.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((_, ground)) = held().iter().find(|(k, _)| *k == key) {
        return Ok(ground.clone());
    }
    let new = Arc::new(ground(f)?);
    let mut all = held();
    all.push_front((key, new.clone()));
    all.truncate(MOST);
    Ok(new)
}

#[cfg(test)]
pub fn forget() {
    KEPT.lock().unwrap_or_else(PoisonError::into_inner).clear();
}

fn ground(f: &Fields) -> Answer<Ground> {
    let orbit = Orbit::read(f, false)?;
    let period = f.num("days", 1e-3, 400.0)? * DAY;
    let step = f.or("step_s", 10.0, 0.1, 600.0)?;
    let stations = f.each("stations")?.iter().map(|s| station(s, orbit.earth)).collect::<Answer<Vec<_>>>()?;
    let recorder = f.part("recorder")?.map_or(Ok::<_, String>([f64::INFINITY, 0.0]), |r| {
        let gb = r.num("gb", 1e-6, 1e9)?;
        let start = r.or("start_gb", 0.0, 0.0, gb)?;
        r.done()?;
        Ok([gb, start])
    })?;
    let path = orbit.path(orbit.model, period)?;
    let (chances, even) = chances(f, &orbit, &path, period)?;
    f.done()?;

    let turn = orbit.period();
    let sun = orbit.sun(0.0, period);
    let lit = sunlit(&path, orbit.earth, &sun, [0.0, period], (turn / 96.0).min(600.0));
    let seen: Vec<Seen> = stations.iter().map(|s| s.seen).collect();
    let mut passes = Vec::new();
    for (k, spans) in scan(std::slice::from_ref(&path), &seen, [0.0, period], 30.0).remove(0).into_iter().enumerate() {
        for span in both(&spans, &rest([0.0, period], &stations[k].booked)) {
            let (at, sine) = peak(&|t| seen[k].0.sin_elevation(path.ecef(t)), span[0], span[1]);
            passes.push(Pass { station: k, span, highest: [sine.asin().to_degrees(), at] });
        }
    }
    passes.sort_unstable_by(|a, b| a.span[0].total_cmp(&b.span[0]));
    let (used, pass_of) = contacts(&passes).into_iter().unzip();
    Ok(Ground { orbit, period, step, stations, recorder, path, chances, even, sun, lit, passes, used, pass_of, facing: OnceLock::new() })
}

/// See the Python layer for the names of the inputs and results.
pub fn day(f: &Fields) -> Answer<Value> {
    let (power, powered, stored) = power(f)?;
    let ground = kept(f)?;
    let Ground { orbit, stations, recorder, path, chances, sun, lit, passes, used, pass_of, .. } = &*ground;
    let (period, even, turn) = (ground.period, ground.even, orbit.period());
    let rate = |c: &Contact, t: f64| match &stations[c.station].rate[..] {
        [one] => one[1],
        rows => level(rows, stations[c.station].seen.0.sin_elevation(path.ecef(t)).asin().to_degrees()),
    };
    let task = Task {
        period,
        step: ground.step,
        orbit: turn,
        lit,
        contacts: used,
        images: &chances.images,
        even,
        power,
        recorder: *recorder,
        sun,
    };
    let (mut known, mut seen) = (ground.facing.get().map(|all| all.iter()), Vec::new());
    let mut done = serve(&task, rate, |n, t| {
        known.as_mut().and_then(Iterator::next).copied().unwrap_or_else(|| {
            let ([ahead, left, up], sun) = (path.axes(t), sun.at(t));
            seen.push((n[0] * dot(ahead, sun) + n[1] * dot(left, sun) + n[2] * dot(up, sun)).max(0.0));
            seen[seen.len() - 1]
        })
    });
    ground.facing.get_or_init(|| seen);

    let mut results = Map::new();
    energy(&mut results, &done, turn, powered, stored);
    data(&mut results, &done, chances, even.is_some(), recorder[0].is_finite(), period);
    let per_station = links(&mut results, &done, stations, used, passes, period);
    results.insert("stations".into(), per_station);
    let dark = rest([0.0, period], lit);
    worst(&mut results, "eclipse_max_s", &dark);
    results.insert("sunlit_share".into(), (length(lit) / period).into());

    let mut gb = vec![0.0; passes.len()];
    for (sent, pass) in done.sent.iter().zip(pass_of) {
        gb[*pass] += sent[0];
    }
    let shown: Vec<Value> = passes
        .iter()
        .zip(gb)
        .map(|(p, gb)| {
            json!({"station": stations[p.station].name, "from_s": p.span[0], "to_s": p.span[1],
                "highest_deg": p.highest[0], "highest_s": p.highest[1], "gb": gb})
        })
        .collect();
    let images: Vec<Value> = done
        .pieces
        .iter()
        .filter_map(|p| {
            let target = &chances.targets[p.image?];
            Some(json!({"target": target.name, "at_s": p.at, "look_deg": target.look, "delivered_s": p.down.map(|d| d.0),
                "station": p.down.map(|d| stations[used[d.1].station].name.as_str())}))
        })
        .collect();
    let lanes = json!({"sunlit": lit, "passes": shown, "images": images, "battery": done.battery.take().map(|b| b.done()),
        "recorder": done.recorder.take().map(|r| r.done())});
    Ok(json!({"days": period / DAY, "period_s": turn, "results": results, "lanes": lanes}))
}

/// Puts the longest span under a key that ends in `_s`, and when it begins.
fn worst(out: &mut Map<String, Value>, key: &str, spans: &[Span]) {
    let longest = spans.iter().copied().reduce(|a, b| if b[1] - b[0] > a[1] - a[0] { b } else { a });
    out.insert(key.into(), longest.map_or(0.0, |s| s[1] - s[0]).into());
    out.insert(format!("{}_at_s", key.trim_end_matches("_s")), longest.map(|s| s[0]).into());
}

fn energy(out: &mut Map<String, Value>, done: &Outcome, turn: f64, powered: bool, stored: bool) {
    let when = |has: bool, value: Value| if has { value } else { Value::Null };
    let least = done.orbits.iter().copied().enumerate().reduce(|a, b| if b.1 < a.1 { b } else { a });
    let count = done.orbits.len();
    let [array, spilled, loads, losses, unserved, change] = done.energy;
    let rows = [
        ("battery_min", when(stored, done.lowest[0].into())),
        ("battery_min_s", when(stored, done.lowest[1].into())),
        ("battery_empty_s", when(stored, done.empty_s.into())),
        ("orbit_energy_wh", when(powered && count > 0, (done.orbits.iter().sum::<f64>() / count.max(1) as f64).into())),
        ("orbit_energy_min_wh", when(powered, least.map(|l| l.1).into())),
        ("orbit_energy_min_s", when(powered, least.map(|l| l.0 as f64 * turn).into())),
        (
            "energy",
            when(
                powered,
                json!({"array": array, "spilled": spilled, "loads": loads, "losses": losses, "unserved": unserved, "stored": change}),
            ),
        ),
    ];
    out.extend(rows.map(|(k, v)| (k.to_owned(), v)));
}

fn data(out: &mut Map<String, Value>, done: &Outcome, chances: &Chances, even: bool, bounded: bool, period: f64) {
    let image = |value: usize| if even { Value::Null } else { value.into() };
    let came = done.pieces.iter().filter_map(|p| p.down.map(|d| (d.0 - p.at, p.at)));
    let waits = done.pieces.iter().filter(|p| p.down.is_none()).map(|p| (period - p.at, p.at));
    let greatest = |a: (f64, f64), b: (f64, f64)| if b.0 > a.0 { b } else { a };
    let mut ages: Vec<f64> = came.clone().map(|c| c.0).collect();
    let oldest = waits.clone().reduce(greatest);
    let worst = came.reduce(greatest);
    let open = oldest.is_some_and(|o| worst.is_none_or(|w| o.0 > w.0));
    let worst = if open { oldest } else { worst };
    let p95 = (!ages.is_empty()).then(|| {
        let k = (0.95 * ages.len() as f64).ceil() as usize - 1;
        *ages.select_nth_unstable_by(k, f64::total_cmp).1
    });
    let taken = chances.images.len() - done.refused.len();
    let [made, down, left, refused] = done.data;
    let rows = [
        ("images_due", image(chances.due)),
        ("images_taken", image(taken)),
        ("images_delivered", image(done.pieces.iter().filter(|p| p.image.is_some() && p.down.is_some()).count())),
        ("images_waiting", image(done.pieces.iter().filter(|p| p.image.is_some() && p.down.is_none()).count())),
        ("images_no_room", image(done.refused.len())),
        ("images_busy", image(chances.busy)),
        ("images_short", image(chances.short)),
        ("delivery_worst_s", worst.map(|w| w.0).into()),
        ("delivery_worst_at_s", worst.map(|w| w.1).into()),
        ("delivery_worst_open", open.into()),
        ("delivery_p95_s", p95.into()),
        ("waiting_oldest_s", oldest.map(|o| o.0).into()),
        ("recorder_room_min_gb", if bounded { done.room[0].into() } else { Value::Null }),
        ("recorder_room_min_s", if bounded { done.room[1].into() } else { Value::Null }),
        ("data", json!({"taken": made, "delivered": down, "left": left, "refused": refused})),
    ];
    out.extend(rows.map(|(k, v)| (k.to_owned(), v)));
}

fn links(out: &mut Map<String, Value>, done: &Outcome, stations: &[Station], used: &[Contact], passes: &[Pass], period: f64) -> Value {
    let days = period / DAY;
    // For each station and then for all: contact, sending, GB.
    let mut sums = vec![[0.0; 3]; stations.len() + 1];
    for (c, sent) in used.iter().zip(&done.sent) {
        for k in [c.station, stations.len()] {
            let s = &mut sums[k];
            *s = [s[0] + c.span[1] - c.span[0], s[1] + sent[1], s[2] + sent[0]];
        }
    }
    let unused = |s: &[f64; 3]| (s[0] > 0.0).then(|| (1.0 - s[1] / s[0]).max(0.0));
    let row = |k: usize| {
        let s = &sums[k];
        [("contact_min_per_day", (s[0] / 60.0 / days).into()), ("gb_per_day", (s[2] / days).into()), ("unused_share", unused(s).into())]
    };
    let each = stations.iter().enumerate().map(|(k, s)| {
        let mut map: Map<String, Value> = row(k).map(|(k, v): (&str, Value)| (k.to_owned(), v)).into_iter().collect();
        map.insert("name".into(), s.name.clone().into());
        map.insert("passes".into(), passes.iter().filter(|p| p.station == k).count().into());
        map
    });
    let each = each.collect::<Vec<_>>().into();
    if stations.is_empty() {
        let none = ["contact_min_per_day", "gb_per_day", "contact_unused_share", "longest_silence_s", "longest_silence_at_s"];
        out.extend(none.map(|k| (k.to_owned(), Value::Null)));
        return each;
    }
    let [minutes, gb, share] = row(stations.len());
    out.extend([minutes, gb, ("contact_unused_share", share.1)].map(|(k, v)| (k.to_owned(), v)));
    let spans: Vec<Span> = used.iter().map(|c| c.span).collect();
    worst(out, "longest_silence_s", &rest([0.0, period], &spans));
    each
}
