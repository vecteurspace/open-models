//! The orbit integrated with the forces of the Earth's shape, the air, the Sun and the Moon.

use crate::input::{Answer, Fields};
use crate::orbit::{Elements, Model};
use crate::sky::{dot, moon, norm, plus, sun, Epoch, DAY, J2, J3, J4, MU, MU_MOON, MU_SUN, RADIUS, SPIN, V3};
use std::f64::consts::TAU;

/// What pulls beside the Earth.
#[derive(Clone, Copy, Debug, Default)]
pub struct Forces {
    /// The Sun and the Moon.
    pub sun_moon: bool,
    /// The air.
    pub drag: Option<Drag>,
}

/// Air whose density falls evenly with height, turning with the Earth.
#[derive(Clone, Copy, Debug)]
pub struct Drag {
    density: f64,
    height: f64,
    scale: f64,
    /// Drag coefficient times area over mass, m^2/kg.
    ballistic: f64,
}

impl Forces {
    /// Reads them. They belong to the integrated model alone.
    pub fn read(f: &Fields, model: Model) -> Answer<Self> {
        let sun_moon = f.flag("sun_moon", false)?;
        let drag = f.part("drag")?;
        if model != Model::Numerical && (sun_moon || drag.is_some()) {
            return Err(format!("{} needs model \"numerical\".", if sun_moon { "sun_moon" } else { "drag" }));
        }
        Self::parts(sun_moon, drag)
    }

    /// The same without a look at the model.
    pub fn parts(sun_moon: bool, drag: Option<Fields>) -> Answer<Self> {
        let drag = drag
            .map(|d| {
                let ballistic = d.or("cd", 2.2, 0.0, 10.0)? * d.num("area_m2", 0.0, 1e5)? / d.num("mass_kg", 1e-3, 1e7)?;
                let air = Drag {
                    density: d.num("density_kg_m3", 0.0, 1.0)?,
                    height: d.num("height_km", 0.0, 5_000.0)?,
                    scale: d.num("scale_km", 1.0, 1_000.0)?,
                    ballistic,
                };
                d.done()?;
                Ok::<_, String>(air)
            })
            .transpose()?;
        Ok(Self { sun_moon, drag })
    }

    /// Acceleration, km/s^2, with the Sun and the Moon at `bodies`.
    fn pull(&self, r: V3, v: V3, bodies: &[(f64, V3); 2]) -> V3 {
        let mut a = gravity(r);
        if self.sun_moon {
            for (mu, body) in bodies {
                let away = plus(*body, -1.0, r);
                a = plus(plus(a, mu / norm(away).powi(3), away), -mu / norm(*body).powi(3), *body);
            }
        }
        if let Some(d) = self.drag {
            let wind = [v[0] + SPIN * r[1], v[1] - SPIN * r[0], v[2]];
            let density = d.density * ((d.height - norm(r) + RADIUS) / d.scale).exp();
            // km/s twice and m^2/kg times kg/m^3 is 1/m: a thousand turns it into km/s^2.
            a = plus(a, -500.0 * density * d.ballistic * norm(wind), wind);
        }
        a
    }
}

/// The pull of the Earth with J2, J3 and J4, km/s^2.
pub fn gravity(r: V3) -> V3 {
    let r2 = dot(r, r);
    let q = RADIUS * RADIUS / r2;
    let s = r[2] / r2.sqrt();
    let s2 = s * s;
    let k = -MU / (r2 * r2.sqrt());
    let odd = 2.5 * J3 * q * RADIUS / r2.sqrt() * s;
    let j2 = 1.5 * J2 * q;
    let j4 = -1.875 * J4 * q * q;
    let side = 1.0 + j2 * (1.0 - 5.0 * s2) + odd * (3.0 - 7.0 * s2) + j4 * (1.0 - 14.0 * s2 + 21.0 * s2 * s2);
    let axis = 1.0 + j2 * (3.0 - 5.0 * s2) + odd * (6.0 - 7.0 * s2) + j4 * (5.0 - 70.0 / 3.0 * s2 + 21.0 * s2 * s2);
    let j3_axis = -1.5 * J3 * q * RADIUS;
    [k * r[0] * side, k * r[1] * side, k * (r[2] * axis + j3_axis)]
}

/// Energy in the field of [`gravity`], km^2/s^2 for each unit of mass.
pub fn energy(r: V3, v: V3) -> f64 {
    let d = norm(r);
    let (q, s) = (RADIUS / d, r[2] / d);
    let s2 = s * s;
    let shape =
        J2 * q * q * (1.5 * s2 - 0.5) + J3 * q.powi(3) * s * (2.5 * s2 - 1.5) + J4 * q.powi(4) * (4.375 * s2 * s2 - 3.75 * s2 + 0.375);
    0.5 * dot(v, v) - MU / d * (1.0 - shape)
}

/// Energy that belongs to mean elements, to the second order. By Euler's theorem on homogeneous functions each part of
/// Brouwer's mean Hamiltonian follows from its own rates: the parts are of degree -2, -6 and -10 in the momenta.
fn mean_energy(at: &Elements) -> f64 {
    let l = (MU * at.a).sqrt();
    let g = l * (1.0 - at.e * at.e).sqrt();
    let [first, second] = at.orders();
    let part = |r: crate::orbit::Rates| l * r.anomaly + g * r.perigee + g * at.i.cos() * r.node;
    -(0.5 * l * at.motion() + part(first) / 6.0 + part(second) / 10.0)
}

/// The true position and velocity that belong to mean elements: short waves of J2 for a nearly round orbit (as in SGP4,
/// Spacetrack Report 3), then the speed that gives the orbit its mean energy, so that its period is right to the second order.
pub fn osculating(at: &Elements) -> (V3, V3) {
    let (e, n) = (at.e, at.motion());
    let x = crate::orbit::kepler(at.anomaly, e);
    let h = (1.0 - e * e).sqrt();
    let p = at.a * h * h;
    let f = (h * x.sin()).atan2(x.cos() - e);
    let u = at.perigee + f;
    let (r, k2, c) = (at.a * (1.0 - e * x.cos()), 0.5 * J2 * RADIUS * RADIUS, at.i.cos());
    let (s2, c2, tilt) = ((2.0 * u).sin(), (2.0 * u).cos(), 1.0 - c * c);
    let small = k2 / (p * p);
    let radius = r * (1.0 - 1.5 * small * h * (3.0 * c * c - 1.0)) + 0.5 * k2 / p * tilt * c2;
    let arg = u - 0.25 * small * (7.0 * c * c - 1.0) * s2;
    let node = at.node + 1.5 * small * c * s2;
    let i = at.i + 1.5 * small * c * at.i.sin() * c2;
    let climb = (MU / p).sqrt() * e * f.sin() - k2 * n / p * tilt * s2;
    let along = (MU * p).sqrt() / r + k2 * n / p * (tilt * c2 + 1.5 * (3.0 * c * c - 1.0));
    let ((su, cu), (sn, cn), (si, ci)) = (arg.sin_cos(), node.sin_cos(), i.sin_cos());
    let up = [cn * cu - sn * su * ci, sn * cu + cn * su * ci, su * si];
    let ahead = [-cn * su - sn * cu * ci, -sn * su + cn * cu * ci, cu * si];
    let (r, v) = (up.map(|x| x * radius), plus(up.map(|x| x * climb), along, ahead));
    let speed2 = dot(v, v) + 2.0 * (mean_energy(at) - energy(r, v));
    (r, v.map(|x| x * (speed2 / dot(v, v)).sqrt()))
}

/// An integrated path, kept at even steps.
#[derive(Clone, Debug)]
pub struct Table {
    step: f64,
    knots: Vec<[V3; 3]>,
}

type State = [V3; 2];

/// One step of Gragg, Bulirsch and Stoer: the modified midpoint rule with 2, 4, 6, 8 and 10 parts, carried to parts without size.
fn leap(y: State, start: V3, h: f64, pull: &impl Fn(f64, V3, V3) -> V3) -> State {
    const PARTS: [usize; 5] = [2, 4, 6, 8, 10];
    let mut table = [[[0.0; 3]; 2]; 5];
    for (j, parts) in PARTS.iter().enumerate() {
        let d = h / *parts as f64;
        let mut old = y;
        let mut new = [plus(y[0], d, y[1]), plus(y[1], d, start)];
        for k in 1..*parts {
            let a = pull(k as f64 * d, new[0], new[1]);
            (old, new) = (new, [plus(old[0], 2.0 * d, new[1]), plus(old[1], 2.0 * d, a)]);
        }
        table[j] = new;
        for m in (0..j).rev() {
            let ratio = (*parts as f64 / PARTS[m] as f64).powi(2) - 1.0;
            let finer = table[m + 1];
            for (old, new) in table[m].iter_mut().zip(finer) {
                *old = plus(new, 1.0 / ratio, plus(new, -1.0, *old));
            }
        }
    }
    table[0]
}

/// Integrates from mean elements at the epoch to `until` seconds later.
pub fn integrate(at: &Elements, forces: &Forces, epoch: &Epoch, until: f64) -> Answer<Table> {
    let nearest = Elements { a: at.a * (1.0 - at.e), ..*at };
    let step = TAU / nearest.motion() / (48.0 * (1.0 + at.e).sqrt());
    let count = (until / step).ceil().max(1.0) as usize;
    let bodies = |t: f64| {
        let d = epoch.j2000(t);
        [(MU_SUN, sun(d)), (MU_MOON, moon(d))]
    };
    let (r, v) = osculating(at);
    let mut y = [r, v];
    let mut knots = Vec::with_capacity(count + 1);
    let mut here = bodies(0.0);
    for k in 0..=count {
        let t = k as f64 * step;
        let start = forces.pull(y[0], y[1], &here);
        knots.push([y[0], y[1], start]);
        if norm(y[0]) < RADIUS + 80.0 {
            return Err(format!("The orbit falls below 80 km on day {:.1}: raise altitude_km or shorten the period.", t / DAY));
        }
        let next = if forces.sun_moon { bodies(t + step) } else { here };
        let pull = |dt: f64, r: V3, v: V3| {
            let f = dt / step;
            let between = [0, 1].map(|b| (here[b].0, plus(here[b].1, f, plus(next[b].1, -1.0, here[b].1))));
            forces.pull(r, v, &between)
        };
        y = leap(y, start, step, &pull);
        here = next;
    }
    Ok(Table { step, knots })
}

impl Table {
    /// Position and velocity at `t`: the curve of fifth degree that has the kept positions, velocities and accelerations.
    pub fn at(&self, t: f64) -> (V3, V3) {
        let x = (t / self.step).max(0.0);
        let k = (x as usize).min(self.knots.len() - 2);
        let (s, h) = (x - k as f64, self.step);
        let ([p0, v0, a0], [p1, v1, a1]) = (self.knots[k], self.knots[k + 1]);
        let (mut r, mut v) = ([0.0; 3], [0.0; 3]);
        for i in 0..3 {
            let (c1, c2) = (h * v0[i], 0.5 * h * h * a0[i]);
            let gap = p1[i] - p0[i] - c1 - c2;
            let slope = h * v1[i] - c1 - 2.0 * c2;
            let bend = h * h * a1[i] - 2.0 * c2;
            let c3 = 10.0 * gap - 4.0 * slope + 0.5 * bend;
            let c4 = -15.0 * gap + 7.0 * slope - bend;
            let c5 = 6.0 * gap - 3.0 * slope + 0.5 * bend;
            r[i] = p0[i] + s * (c1 + s * (c2 + s * (c3 + s * (c4 + s * c5))));
            v[i] = (c1 + s * (2.0 * c2 + s * (3.0 * c3 + s * (4.0 * c4 + s * 5.0 * c5)))) / h;
        }
        (r, v)
    }
}

#[cfg(test)]
#[path = "../../../tests/numerical.rs"]
mod tests;
