//! One orbit under each model: mean elements with secular rates, or a table of an integrated path.

use crate::ground::Earth;
use crate::input::{Answer, Fields};
use crate::numerical::{self, Forces, Table};
use crate::sky::{cross, norm, plus, turn, unit, Epoch, Sun, DAY, J2, J4, MU, RADIUS, SPIN, V3, YEAR_DAYS};
use std::cell::OnceCell;
use std::f64::consts::{PI, TAU};

/// How the orbit moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Model {
    /// A fixed ellipse.
    TwoBody,
    /// First-order secular rates of J2.
    J2,
    /// Secular rates of J2, J2 squared and J4 (Brouwer, 1959).
    J4,
    /// Integrated.
    Numerical,
}

/// The names of the models that have a closed form.
pub const QUICK: [(&str, Model); 3] = [("j2", Model::J2), ("two_body", Model::TwoBody), ("j4", Model::J4)];
const ALL: [(&str, Model); 4] = [QUICK[0], QUICK[1], QUICK[2], ("numerical", Model::Numerical)];

/// Mean elements at the epoch: km and rad.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Elements {
    /// Semi-major axis.
    pub a: f64,
    /// Eccentricity.
    pub e: f64,
    /// Inclination.
    pub i: f64,
    /// Ascending node.
    pub node: f64,
    /// Argument of the perigee.
    pub perigee: f64,
    /// Mean anomaly.
    pub anomaly: f64,
}

/// Secular rates, rad/s.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rates {
    /// Of the ascending node.
    pub node: f64,
    /// Of the perigee.
    pub perigee: f64,
    /// Of the mean anomaly.
    pub anomaly: f64,
}

impl Rates {
    /// Rate of the mean argument of latitude.
    pub fn u(&self) -> f64 {
        self.perigee + self.anomaly
    }
}

impl Elements {
    /// Mean motion without perturbation, rad/s.
    pub fn motion(&self) -> f64 {
        (MU / self.a.powi(3)).sqrt()
    }

    /// The parts of the secular rates by order: J2, then J2 squared with J4 (Brouwer, Astronomical Journal 64, 1959).
    pub fn orders(&self) -> [Rates; 2] {
        let n = self.motion();
        let h2 = 1.0 - self.e * self.e;
        let h = h2.sqrt();
        let g2 = 0.5 * J2 * (RADIUS / self.a).powi(2) / (h2 * h2);
        let g4 = -0.375 * J4 * (RADIUS / self.a).powi(4) / h2.powi(4);
        let c = self.i.cos();
        let c2 = c * c;
        let c4 = c2 * c2;
        let first =
            Rates { node: -3.0 * n * g2 * c, perigee: 1.5 * n * g2 * (5.0 * c2 - 1.0), anomaly: 1.5 * n * g2 * h * (3.0 * c2 - 1.0) };
        let g22 = g2 * g2;
        let second = Rates {
            node: n
                * (0.375 * g22 * ((-5.0 + 12.0 * h + 9.0 * h2) * c + (-35.0 - 36.0 * h - 5.0 * h2) * c * c2)
                    + 1.25 * g4 * (5.0 - 3.0 * h2) * c * (3.0 - 7.0 * c2)),
            perigee: n
                * (0.09375
                    * g22
                    * (-35.0 + 24.0 * h + 25.0 * h2 + (90.0 - 192.0 * h - 126.0 * h2) * c2 + (385.0 + 360.0 * h + 45.0 * h2) * c4)
                    + 0.3125 * g4 * (21.0 - 9.0 * h2 + (-270.0 + 126.0 * h2) * c2 + (385.0 - 189.0 * h2) * c4)),
            anomaly: n
                * h
                * (0.09375
                    * g22
                    * (-15.0 + 16.0 * h + 25.0 * h2 + (30.0 - 96.0 * h - 90.0 * h2) * c2 + (105.0 + 144.0 * h + 25.0 * h2) * c4)
                    + 0.9375 * g4 * self.e * self.e * (3.0 - 30.0 * c2 + 35.0 * c4)),
        };
        [first, second]
    }

    /// Secular rates under a model. The integrated orbit is close to those of [`Model::J4`].
    pub fn rates(&self, model: Model) -> Rates {
        let still = Rates { node: 0.0, perigee: 0.0, anomaly: self.motion() };
        let add = |a: Rates, b: Rates| Rates { node: a.node + b.node, perigee: a.perigee + b.perigee, anomaly: a.anomaly + b.anomaly };
        let [first, second] = self.orders();
        match model {
            Model::TwoBody => still,
            Model::J2 => add(still, first),
            Model::J4 | Model::Numerical => add(add(still, first), second),
        }
    }

    /// The same orbit with the inclination that turns its node once a year.
    pub fn synchronous(mut self, model: Model) -> Answer<Self> {
        let model = if model == Model::TwoBody { Model::J2 } else { model };
        let (mut low, mut high) = (0.5 * PI, PI);
        let year = TAU / (YEAR_DAYS * DAY);
        let short = |i: f64| Self { i, ..self }.rates(model).node < year;
        if short(high) {
            return Err(format!(
                "No inclination makes an orbit at altitude_km {:.0} Sun-synchronous: give inclination_deg.",
                self.a - RADIUS
            ));
        }
        for _ in 0..60 {
            let middle = 0.5 * (low + high);
            *(if short(middle) { &mut low } else { &mut high }) = middle;
        }
        self.i = 0.5 * (low + high);
        Ok(self)
    }
}

/// Eccentric anomaly.
pub fn kepler(mean: f64, e: f64) -> f64 {
    let m = mean.sin().atan2(mean.cos());
    let mut x = if e > 0.8 { PI.copysign(m) } else { m + e * m.sin() };
    for _ in 0..30 {
        let (s, c) = x.sin_cos();
        let step = (x - e * s - m) / (1.0 - e * c);
        x -= step;
        if step.abs() < 1e-14 {
            break;
        }
    }
    x
}

/// Where a satellite is at any moment.
#[derive(Clone, Debug)]
pub struct Path {
    kind: Kind,
    greenwich: f64,
}

#[derive(Clone, Debug)]
enum Kind {
    Mean { at: Elements, rates: Rates, cos_i: f64, sin_i: f64 },
    Table(Table),
}

impl Path {
    /// A path in closed form.
    pub fn mean(at: Elements, rates: Rates, epoch: &Epoch) -> Self {
        let (sin_i, cos_i) = at.i.sin_cos();
        Self { kind: Kind::Mean { at, rates, cos_i, sin_i }, greenwich: epoch.greenwich() }
    }

    /// Greenwich at `t`, rad.
    #[inline]
    pub fn greenwich(&self, t: f64) -> f64 {
        self.greenwich + SPIN * t
    }

    /// Position in axes turned about the pole by `angle`.
    #[inline]
    fn turned(&self, t: f64, angle: f64) -> V3 {
        match &self.kind {
            Kind::Table(table) => turn(table.at(t).0, angle),
            Kind::Mean { at, rates, cos_i, sin_i } => {
                let (r, u) = if at.e > 0.0 {
                    let (sx, cx) = kepler(at.anomaly + rates.anomaly * t, at.e).sin_cos();
                    let true_anomaly = ((1.0 - at.e * at.e).sqrt() * sx).atan2(cx - at.e);
                    (at.a * (1.0 - at.e * cx), at.perigee + rates.perigee * t + true_anomaly)
                } else {
                    (at.a, at.perigee + at.anomaly + rates.u() * t)
                };
                let ((su, cu), (sn, cn)) = (u.sin_cos(), (at.node + rates.node * t - angle).sin_cos());
                [r * (cn * cu - sn * su * cos_i), r * (sn * cu + cn * su * cos_i), r * su * sin_i]
            }
        }
    }

    /// Position in inertial axes, km.
    #[inline]
    pub fn eci(&self, t: f64) -> V3 {
        self.turned(t, 0.0)
    }

    /// Forward, left and up in inertial axes: along the motion, along the normal of the orbit, away from the Earth.
    pub fn axes(&self, t: f64) -> [V3; 3] {
        match &self.kind {
            Kind::Table(table) => axes(table.at(t)),
            Kind::Mean { at, rates, cos_i, sin_i } => {
                let (sn, cn) = (at.node + rates.node * t).sin_cos();
                let (left, up) = ([sn * sin_i, -cn * sin_i, *cos_i], unit(self.eci(t)));
                [cross(left, up), left, up]
            }
        }
    }

    /// Position (km) and velocity (km/s) in inertial axes.
    pub fn state(&self, t: f64) -> (V3, V3) {
        match &self.kind {
            Kind::Table(table) => table.at(t),
            Kind::Mean { .. } => {
                let (a, b) = (self.eci(t - 0.05), self.eci(t + 0.05));
                (self.eci(t), plus(b, -1.0, a).map(|x| x * 10.0))
            }
        }
    }

    /// Position in Earth-fixed axes, km.
    #[inline]
    pub fn ecef(&self, t: f64) -> V3 {
        self.turned(t, self.greenwich(t))
    }

    /// Of a circular path: its radius, and how fast at the most the satellite moves over the turning Earth and its plane does, rad/s.
    pub fn circle(&self) -> Option<(f64, f64, f64)> {
        match &self.kind {
            Kind::Mean { at, rates, .. } if at.e <= 0.0 => {
                let plane = (rates.node - SPIN).abs();
                Some((at.a, rates.u().abs() + plane, plane))
            }
            _ => None,
        }
    }

    /// The normal of the plane in Earth-fixed axes, of a path in closed form.
    #[inline]
    pub fn normal(&self, t: f64) -> V3 {
        match &self.kind {
            Kind::Mean { at, rates, cos_i, sin_i } => {
                let (sn, cn) = (at.node + rates.node * t - self.greenwich(t)).sin_cos();
                [sn * sin_i, -cn * sin_i, *cos_i]
            }
            Kind::Table(_) => turn(self.axes(t)[1], self.greenwich(t)),
        }
    }

    /// The same as [`Path::ecef`] at `count` moments after `from`, and at `from`, each part of them once somebody looks there.
    pub fn way(&self, from: f64, step: f64, count: usize) -> Way<'_> {
        let turns = match &self.kind {
            Kind::Mean { rates, .. } => [rates.u(), rates.node - SPIN].map(|rate| (rate * step).sin_cos()),
            Kind::Table(_) => [(0.0, 1.0); 2],
        };
        Way { path: self, from, step, count, turns, parts: (0..=count / Way::PART).map(|_| OnceCell::new()).collect() }
    }
}

/// Where a satellite is at even steps. Over one place on the ground most of a season is never looked at.
#[derive(Debug)]
pub struct Way<'a> {
    path: &'a Path,
    from: f64,
    step: f64,
    count: usize,
    /// Sine and cosine of what both angles grow by in a step.
    turns: [(f64, f64); 2],
    parts: Vec<OnceCell<Vec<[V3; 2]>>>,
}

impl Way<'_> {
    const PART: usize = 8;

    /// At `from + k step`, in Earth-fixed axes, and the normal of its plane.
    #[inline]
    pub fn at(&self, k: usize) -> [V3; 2] {
        self.parts[k / Self::PART].get_or_init(|| self.part(k - k % Self::PART))[k % Self::PART]
    }

    /// No two moments that follow each other are further apart than this, km.
    pub fn stride(&self) -> f64 {
        let apart = |k: usize| norm(plus(self.at(k)[0], -1.0, self.at(k - 1)[0]));
        self.path.circle().map_or_else(|| (1..=self.count).map(apart).fold(0.0, f64::max), |(radius, over, _)| radius * over * self.step)
    }

    /// On a circle both angles grow evenly, so the next position is a product and no sine: five times as fast, and right to a
    /// millionth of a millimetre after a part.
    fn part(&self, first: usize) -> Vec<[V3; 2]> {
        let (at, steps) = (|k: usize| self.from + k as f64 * self.step, first..=self.count.min(first + Self::PART - 1));
        let (circle, rates, cos_i, sin_i) = match &self.path.kind {
            Kind::Mean { at, rates, cos_i, sin_i } if at.e <= 0.0 => (at, rates, cos_i, sin_i),
            _ => return steps.map(|k| [self.path.ecef(at(k)), self.path.normal(at(k))]).collect(),
        };
        let on = |(s, c): (f64, f64), (ds, dc): (f64, f64)| (s * dc + c * ds, c * dc - s * ds);
        let mut along = (circle.perigee + circle.anomaly + rates.u() * at(first)).sin_cos();
        let mut about = (circle.node + rates.node * at(first) - self.path.greenwich(at(first))).sin_cos();
        let next = |_| {
            let ((su, cu), (sn, cn)) = (along, about);
            (along, about) = (on(along, self.turns[0]), on(about, self.turns[1]));
            let there = [cn * cu - sn * su * cos_i, sn * cu + cn * su * cos_i, su * sin_i];
            [there.map(|x| circle.a * x), [sn * sin_i, -cn * sin_i, *cos_i]]
        };
        steps.map(next).collect()
    }
}

/// The orbit that a caller describes.
#[derive(Clone, Debug)]
pub struct Orbit {
    /// The start.
    pub epoch: Epoch,
    /// Mean elements then.
    pub at: Elements,
    /// How it moves.
    pub model: Model,
    /// What pulls on it, for the integrated path.
    pub forces: Forces,
    /// The shape of the Earth.
    pub earth: Earth,
}

impl Orbit {
    /// Reads the inputs that every function shares.
    pub fn read(f: &Fields, quick_only: bool) -> Answer<Self> {
        let epoch = Epoch::parse(f.text("epoch")?.ok_or("epoch is missing.")?, "epoch")?;
        let a = RADIUS + f.num("altitude_km", 100.0, 400_000.0)?;
        let e = f.or("eccentricity", 0.0, 0.0, 0.95)?;
        if a * (1.0 - e) < RADIUS + 80.0 {
            return Err(format!("eccentricity {e} brings the perigee to {:.0} km, below 80 km.", a * (1.0 - e) - RADIUS));
        }
        let model = f.choice("model", if quick_only { &QUICK } else { &ALL })?;
        let node = match (f.maybe("raan_deg", -360.0, 360.0)?, f.maybe("ltan_h", 0.0, 24.0)?) {
            (Some(_), Some(_)) => return Err("Give raan_deg or ltan_h, not both.".into()),
            (None, Some(hours)) => epoch.node_at(hours),
            (node, None) => node.unwrap_or(0.0).to_radians(),
        };
        let perigee = f.or("arg_perigee_deg", 0.0, -360.0, 360.0)?.to_radians();
        let anomaly = f.or("phase_deg", 0.0, -360.0, 360.0)?.to_radians() - perigee;
        let mut at = Elements { a, e, i: 0.0, node, perigee, anomaly };
        at = match f.maybe("inclination_deg", 0.0, 180.0)? {
            Some(i) => Elements { i: i.to_radians(), ..at },
            None => at.synchronous(model)?,
        };
        let forces = if quick_only { Forces::default() } else { Forces::read(f, model)? };
        Ok(Self { epoch, at, model, forces, earth: f.choice("earth", &Earth::NAMES)? })
    }

    /// The path from the epoch to `until` seconds later. A path in closed form goes on for ever, both ways.
    pub fn path(&self, model: Model, until: f64) -> Answer<Path> {
        if model != Model::Numerical {
            return Ok(Path::mean(self.at, self.at.rates(model), &self.epoch));
        }
        let table = numerical::integrate(&self.at, &self.forces, &self.epoch, until)?;
        Ok(Path { kind: Kind::Table(table), greenwich: self.epoch.greenwich() })
    }

    /// Time from one ascending node to the next, s.
    pub fn period(&self) -> f64 {
        TAU / self.at.rates(self.model).u()
    }

    /// The Sun over a period.
    pub fn sun(&self, from: f64, to: f64) -> Sun {
        Sun::over(&self.epoch, from, to)
    }
}

/// Forward, left and up of a satellite, from its position and velocity.
pub fn axes((r, v): (V3, V3)) -> [V3; 3] {
    let up = unit(r);
    let left = unit(cross(r, v));
    [cross(left, up), left, up]
}
