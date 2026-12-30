//! How long a round orbit lasts in the air, and what it costs to hold it.

use crate::input::{number, Answer, Fields};
use crate::sky::{Epoch, DAY, G0, MU, RADIUS, SPIN};
use crate::trace::Trace;
use serde_json::{json, Value};

const YEAR: f64 = 365.25 * DAY;
/// A table with one date holds for ever: stop after a hundred years.
const LONGEST: f64 = 100.0 * YEAR;

/// Density by date and height.
struct Air {
    times: Vec<f64>,
    heights: Vec<f64>,
    /// Logarithms, one row for each date.
    logs: Vec<Vec<f64>>,
}

/// The interval of `list` around `x`, and how far along it. Beyond the ends it goes on when `on`, else it stays at the end.
fn between(list: &[f64], x: f64, on: bool) -> (usize, usize, f64) {
    if list.len() == 1 {
        return (0, 0, 0.0);
    }
    let k = list.partition_point(|&v| v <= x).clamp(1, list.len() - 1);
    let f = (x - list[k - 1]) / (list[k] - list[k - 1]);
    (k - 1, k, if on { f } else { f.clamp(0.0, 1.0) })
}

impl Air {
    fn read(f: &Fields, epoch: &Epoch) -> Answer<Self> {
        let numbers = |key: &'static str| f.list(key)?.iter().map(|v| number(v, &f.name(key), -1e6, 1e6)).collect::<Answer<Vec<f64>>>();
        let mut times: Vec<f64> = numbers("days")?.iter().map(|d| d * DAY).collect();
        for date in f.list("dates")? {
            let name = f.name("dates");
            let at = Epoch::parse(date.as_str().ok_or_else(|| format!("{name} must hold UTC dates."))?, &name)?;
            times.push((at.j2000(0.0) - epoch.j2000(0.0)) * DAY);
        }
        let heights = numbers("heights_km")?;
        let rising = |list: &[f64]| list.windows(2).all(|w| w[1] > w[0]);
        if times.is_empty() || !rising(&times) {
            return Err(format!("{} or {} must rise from row to row.", f.name("days"), f.name("dates")));
        }
        if heights.len() < 2 || !rising(&heights) {
            return Err(format!("{} must hold at least two rising heights.", f.name("heights_km")));
        }
        let name = f.name("kg_m3");
        let rows = f.list("kg_m3")?;
        let log = |v: &Value| v.as_f64().filter(|d| *d > 0.0).map(f64::ln).ok_or_else(|| format!("{name} must hold densities above 0."));
        let logs = rows.iter().map(|r| r.as_array().into_iter().flatten().map(log).collect()).collect::<Answer<Vec<Vec<f64>>>>()?;
        if logs.len() != times.len() || logs.iter().any(|r| r.len() != heights.len()) {
            return Err(format!("{name} must hold one row for each date and one density for each height."));
        }
        f.done()?;
        Ok(Self { times, heights, logs })
    }

    /// kg/m^3.
    fn at(&self, t: f64, height: f64) -> f64 {
        let (a, b, f) = between(&self.heights, height, true);
        let row = |k: usize| (self.logs[k][a] + f * (self.logs[k][b] - self.logs[k][a])).exp();
        let (c, d, g) = between(&self.times, t, false);
        row(c) + g * (row(d) - row(c))
    }
}

struct Thrust {
    newton: f64,
    exhaust: f64,
    propellant: f64,
    lower: bool,
    when: [f64; 2],
}

struct Craft {
    air: Air,
    cos_i: f64,
    /// Drag coefficient times area, m^2.
    drag_area: f64,
    start: f64,
    dry: f64,
    thrust: Option<Thrust>,
}

impl Craft {
    /// Drag, N, on a round orbit in air that turns with the Earth.
    fn drag(&self, t: f64, height: f64) -> f64 {
        let r = RADIUS + height;
        let v = (MU / r).sqrt();
        let against = v - SPIN * r * self.cos_i;
        0.5 * self.air.at(t, height) * self.drag_area * against * against * 1e6
    }

    /// Whether the engine works at this moment.
    fn burns(&self, t: f64, mass: f64) -> bool {
        mass > self.dry && self.thrust.as_ref().is_some_and(|p| (p.when[0]..p.when[1]).contains(&t))
    }

    /// Change of height, km/s, and of mass, kg/s.
    fn change(&self, t: f64, height: f64, mass: f64, burns: bool) -> [f64; 2] {
        let drag = self.drag(t, height);
        let r = RADIUS + height;
        let sink = |newton: f64| -2.0 * r * newton / mass / ((MU / r).sqrt() * 1000.0);
        match &self.thrust {
            Some(p) if burns => {
                if p.lower {
                    [sink(drag + p.newton), -p.newton / p.exhaust]
                } else {
                    [sink((drag - p.newton).max(0.0)), -drag.min(p.newton) / p.exhaust]
                }
            }
            _ => [sink(drag), 0.0],
        }
    }
}

/// See the Python layer for the names of the inputs and results.
pub fn decay(f: &Fields) -> Answer<Value> {
    let epoch = Epoch::parse(f.text("epoch")?.ok_or("epoch is missing.")?, "epoch")?;
    let start = f.num("altitude_km", 90.0, 3_000.0)?;
    let mass = f.num("mass_kg", 1e-3, 1e7)?;
    let until = f.or("until_km", 120.0, 80.0, start)?;
    let air = Air::read(&f.part("density")?.ok_or("density is missing.")?, &epoch)?;
    let thrust = f.part("thrust")?.map(|p| {
        let when = p.pair("days")?.unwrap_or([0.0, f64::INFINITY]);
        let out = Thrust {
            newton: p.num("newton", 0.0, 1e6)?,
            exhaust: p.num("isp_s", 1.0, 1e6)? * G0,
            propellant: p.num("propellant_kg", 0.0, mass * 0.999)?,
            lower: p.choice("use", &[("hold", false), ("lower", true)])?,
            when: when.map(|d| d * DAY),
        };
        p.done()?;
        Ok::<_, String>(out)
    });
    let thrust = thrust.transpose()?;
    let craft = Craft {
        air,
        cos_i: f.or("inclination_deg", 90.0, 0.0, 180.0)?.to_radians().cos(),
        drag_area: f.or("cd", 2.2, 0.0, 10.0)? * f.num("area_m2", 0.0, 1e5)?,
        start,
        dry: mass - thrust.as_ref().map_or(0.0, |p| p.propellant),
        thrust,
    };
    f.done()?;

    let first = craft.air.times[0];
    let last = if craft.air.times.len() > 1 { craft.air.times[craft.air.times.len() - 1] } else { LONGEST };
    if first > 0.0 && craft.air.times.len() > 1 || last <= 0.0 {
        return Err("density must begin at the epoch or before it, and end after it.".into());
    }
    let (mut t, mut h, mut m) = (0.0, start, mass);
    let mut track = Trace::new(0.0, h, 0.05);
    let mut held = 0.0;
    while h > until && t < last {
        let on = craft.burns(t, m);
        let [sink, burn] = craft.change(t, h, m, on);
        // Short enough for the air to stay nearly the same, and to stop where the propellant or its time ends.
        let mut dt = f64::min(DAY, 0.5 / sink.abs().max(1e-12)).min(last - t);
        if burn < 0.0 {
            dt = dt.min(((m - craft.dry) / -burn).max(1.0));
        }
        for edge in craft.thrust.iter().flat_map(|p| p.when) {
            if edge > t {
                dt = dt.min(edge - t);
            }
        }
        let mid = 0.5 * dt;
        let k2 = craft.change(t + mid, h + mid * sink, m + mid * burn, on);
        let k3 = craft.change(t + mid, h + mid * k2[0], m + mid * k2[1], on);
        let k4 = craft.change(t + dt, h + dt * k3[0], m + dt * k3[1], on);
        let step = (sink + 2.0 * (k2[0] + k3[0]) + k4[0]) / 6.0;
        if step >= 0.0 {
            held += dt;
        } else if h + dt * step < until {
            dt = (until - h) / step;
        }
        t += dt;
        h += dt * step;
        m = (m + dt * (burn + 2.0 * (k2[1] + k3[1]) + k4[1]) / 6.0).max(craft.dry);
        if m - craft.dry < 1e-9 * mass {
            m = craft.dry;
        }
        track.push(t / DAY, h);
    }
    let down = h <= until + 1e-9;

    // What it takes to stay at the first height, over the table, in even steps of five days at most.
    let count = (last / (5.0 * DAY)).ceil().max(1.0) as usize;
    let yearly = |k: usize| craft.drag((k as f64 + 0.5) * last / count as f64, craft.start) / mass * YEAR;
    let costs: Vec<f64> = (0..count).map(yearly).collect();
    Ok(json!({"days": down.then_some(t / DAY), "date": down.then(|| epoch.text(t)), "end_km": h, "track": track.done(),
        "hold_m_s_year": costs.iter().sum::<f64>() / count as f64, "hold_worst_m_s_year": costs.iter().copied().fold(0.0, f64::max),
        "propellant_used_kg": mass - m, "held_days": held / DAY}))
}
