//! Electric orbit raising as an orbit-averaged problem.
//!
//! The slow state (p, f, g, h, k, mass) moves with the rates of the Gauss equations averaged
//! over one Keplerian revolution at frozen elements (first-order averaging). The average is a
//! uniform rule in mean anomaly, i.e. uniform in time. At each node the Q-law sets the thrust
//! direction; the node thrusts only if it is sunlit (when the shadow is modelled) and its
//! relative effectivity reaches the coasting threshold. Duty cycle scales the thrust and the
//! mass flow uniformly. Secular J2 rotates the node and perigee; the pull of the Sun and the Moon,
//! when it is asked for, is averaged over the revolution as well. The array output is
//! P(t) = P_sep (R_sep / R(t))^2 (1 - loss t / year): the inverse square of the Earth-Sun
//! distance relative to separation times a loss linear in time; the thrusters that run are the
//! whole number the output supports after the bus load, each at its fixed operating point.
//!
//! Fourth-order Runge-Kutta integrates the averaged rates. The step is the stated maximum,
//! shortened so that no targeted element (a, e, i) moves by more than a fifth of its remaining
//! distance plus tolerance; near the target full-thrust steering would otherwise overshoot the
//! tolerance bands and chatter. The arrival instant inside the last step is located by
//! bisection on the step length.

use crate::constants::{DAY, JULIAN_YEAR_DAYS};
use crate::orbit::{eccentric_anomaly, true_anomaly, Equinoctial};
use crate::qlaw::{steer, QLaw};
use crate::rocket::mass_flow;
use crate::sun::{in_cylindrical_shadow, sun_and_moon, sun_direction, sun_distance_au};
use crate::units::{Newtons, Seconds};
use std::f64::consts::TAU;

/// Largest fraction of (remaining distance + tolerance) a targeted element may move per step.
pub const STEP_FRACTION: f64 = 0.2;
/// Shortest step, s.
pub const MIN_STEP_S: f64 = 1.0;
/// Most steps one electric phase may take before it is reported as not converged.
pub const STEP_BUDGET: usize = 200_000;
/// Distance to the mass guard at which a phase stops, kg (one milligram).
pub const MASS_FLOOR_TOLERANCE_KG: f64 = 1e-6;

/// Array power and the number of thrusters it can run.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PowerModel {
    /// Array power at separation (at that day's Earth-Sun distance), W.
    pub array_bol_w: f64,
    /// Separation epoch, days after J2000.0 (sets the Earth-Sun distance).
    pub epoch_days: f64,
    /// Linear loss fraction per Julian year.
    pub loss_per_year: f64,
    /// Housekeeping load served before propulsion, W.
    pub bus_w: f64,
    /// Input power of one operating thruster, W.
    pub per_thruster_w: f64,
    /// Thrusters installed.
    pub installed: u32,
}

impl PowerModel {
    /// Array power `t_s` seconds after separation, W: inverse square of the Earth-Sun distance
    /// relative to separation, times the linear loss.
    pub fn array_power(&self, t_s: f64) -> f64 {
        let distance = sun_distance_au(self.epoch_days) / sun_distance_au(self.epoch_days + t_s / DAY);
        let aged = 1.0 - self.loss_per_year * t_s / (DAY * JULIAN_YEAR_DAYS);
        (self.array_bol_w * distance * distance * aged).max(0.0)
    }

    /// Thrusters that the power left after the bus load can run at `t_s`.
    pub fn thrusters_operating(&self, t_s: f64) -> u32 {
        let spare = self.array_power(t_s) - self.bus_w;
        if spare < self.per_thruster_w {
            return 0;
        }
        // Float-to-integer `as` saturates; `spare` is finite and at least one thruster's worth.
        ((spare / self.per_thruster_w).floor() as u32).min(self.installed)
    }
}

/// One electric thruster operating point and how often it fires.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Thruster {
    /// Thrust of one thruster.
    pub thrust: Newtons,
    /// Specific impulse.
    pub isp: Seconds,
    /// Fraction of eligible time actually firing.
    pub duty: f64,
}

/// Everything the electric phase needs.
#[derive(Debug, Clone, PartialEq)]
pub struct ElectricConfig {
    /// Power model.
    pub power: PowerModel,
    /// Thruster operating point.
    pub thruster: Thruster,
    /// Steering law.
    pub steering: QLaw,
    /// Relative effectivity below which a node coasts (0 = never).
    pub coast_threshold: f64,
    /// Secular J2 on or off.
    pub j2: bool,
    /// Pull of the Sun and the Moon on or off.
    pub sun_moon: bool,
    /// Cylindrical shadow on or off.
    pub shadow: bool,
    /// Quadrature nodes per revolution.
    pub nodes: usize,
    /// Largest integration step, s.
    pub step_s: f64,
    /// Arrival tolerance on semi-major axis, m.
    pub tol_a: f64,
    /// Arrival tolerance on eccentricity.
    pub tol_e: f64,
    /// Arrival tolerance on inclination, rad.
    pub tol_i: f64,
    /// Stop time measured from separation, s.
    pub t_limit_s: f64,
    /// Separation epoch, days after J2000.0.
    pub epoch_days: f64,
    /// Numerical mass guard, kg: the phase stops if the mass reaches it (status `mass_guard`).
    /// Propellant loads are not stops; they are checked as requirements by the caller.
    pub mass_floor: f64,
}

impl ElectricConfig {
    /// True when all three arrival tolerances hold for elements `x`.
    pub fn within_tolerances(&self, x: &Equinoctial) -> bool {
        (x.a() - self.steering.a_target).abs() <= self.tol_a && x.e() <= self.tol_e && x.i() <= self.tol_i
    }
}

/// How the electric phase ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ElectricStatus {
    /// All arrival tolerances hold.
    Converged,
    /// The stop time came first.
    NotConverged,
    /// The array could not run a single thruster.
    PowerInsufficient,
    /// The mass reached the numerical guard before arrival.
    MassGuard,
    /// The step budget ran out before arrival or the stop time.
    StepBudgetExhausted,
}

impl ElectricStatus {
    /// Stable result label.
    pub fn label(self) -> &'static str {
        match self {
            Self::Converged => "converged",
            Self::NotConverged => "not_converged",
            Self::PowerInsufficient => "power_insufficient",
            Self::MassGuard => "mass_guard",
            Self::StepBudgetExhausted => "step_budget_exhausted",
        }
    }
}

/// One history row.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sample {
    /// Time since separation, s.
    pub t_s: f64,
    /// Mass, kg.
    pub mass: f64,
    /// Averaged elements.
    pub x: Equinoctial,
    /// Fraction of the preceding interval spent firing.
    pub thrust_fraction: f64,
    /// Thrusters the power supported at this instant.
    pub thrusters: u32,
}

/// Result of the electric phase.
#[derive(Debug, Clone, PartialEq)]
pub struct ElectricOutcome {
    /// End condition.
    pub status: ElectricStatus,
    /// Start time since separation, s.
    pub t_start_s: f64,
    /// End time since separation, s.
    pub t_end_s: f64,
    /// Mass at start, kg.
    pub m_start: f64,
    /// Mass at end, kg.
    pub m_end: f64,
    /// Elements at end.
    pub x_end: Equinoctial,
    /// Time spent firing, s.
    pub thrusting_s: f64,
    /// Thruster-seconds summed over operating thrusters.
    pub thruster_s: f64,
    /// Time in shadow, s.
    pub shadow_s: f64,
    /// Sunlit time spent coasting for low effectivity, s.
    pub coast_s: f64,
    /// Revolutions flown.
    pub revolutions: f64,
    /// Lowest perigee radius over the history, m.
    pub min_perigee_radius: f64,
    /// Fewest thrusters supported.
    pub thrusters_min: u32,
    /// Most thrusters supported.
    pub thrusters_max: u32,
    /// Largest firing acceleration (no duty factor), m/s^2.
    pub max_acceleration: f64,
    /// Integration steps taken.
    pub steps: usize,
    /// History, one row per step.
    pub samples: Vec<Sample>,
}

const STATE: usize = 11;
type State = [f64; STATE];

struct Node {
    gauss: [[f64; 3]; 5],
    dir: [f64; 3],
    size: f64,
    lit: bool,
}

struct Integrator<'a> {
    cfg: &'a ElectricConfig,
    mean_anomalies: Vec<f64>,
    nodes: Vec<Node>,
}

impl<'a> Integrator<'a> {
    fn new(cfg: &'a ElectricConfig) -> Self {
        let n = cfg.nodes as f64;
        let mean_anomalies = (0..cfg.nodes).map(|j| TAU * (j as f64 + 0.5) / n).collect();
        Self { cfg, mean_anomalies, nodes: Vec::with_capacity(cfg.nodes) }
    }

    /// Averaged rates at time `t` (s since separation), or `None` if no thruster can run.
    fn rates(&mut self, t: f64, y: &State) -> Option<State> {
        let cfg = self.cfg;
        let x = Equinoctial::from_array(&y[..5]);
        let mass = y[5];
        let operating = cfg.power.thrusters_operating(t);
        if operating == 0 {
            return None;
        }
        let firing = Newtons(f64::from(operating) * cfg.thruster.thrust.0 * cfg.thruster.duty);
        let acc = firing.0 / mass;
        let sun = cfg.shadow.then(|| sun_direction(cfg.epoch_days + t / DAY));
        let grad = cfg.steering.gradient(&x);
        let e = x.e();
        let lon_peri = x.lon_perigee();
        self.nodes.clear();
        let (mut lo, mut hi) = (f64::INFINITY, 0.0_f64);
        for &m in &self.mean_anomalies {
            let l = lon_peri + true_anomaly(eccentric_anomaly(m, e), e);
            let gauss = x.gauss_matrix(l);
            let (dir, size) = steer(&grad, &gauss);
            let lit = sun.is_none_or(|s| !in_cylindrical_shadow(x.position(l), s));
            lo = lo.min(size);
            hi = hi.max(size);
            self.nodes.push(Node { gauss, dir, size, lit });
        }
        let mut out = [0.0; STATE];
        let (mut on, mut dark, mut coast) = (0usize, 0usize, 0usize);
        for node in &self.nodes {
            if !node.lit {
                dark += 1;
                continue;
            }
            let effectivity = if hi - lo > 1e-12 * hi { (node.size - lo) / (hi - lo) } else { 1.0 };
            if effectivity < cfg.coast_threshold {
                coast += 1;
                continue;
            }
            on += 1;
            for (row, rate) in node.gauss.iter().zip(out.iter_mut()) {
                *rate += acc * (row[0] * node.dir[0] + row[1] * node.dir[1] + row[2] * node.dir[2]);
            }
        }
        let n = cfg.nodes as f64;
        for rate in out.iter_mut().take(5) {
            *rate /= n;
        }
        if cfg.j2 || cfg.sun_moon {
            for (rate, drift) in out.iter_mut().zip(drift(cfg, t, &x)) {
                *rate += drift;
            }
        }
        let on_fraction = on as f64 / n;
        out[5] = -on_fraction * mass_flow(firing, cfg.thruster.isp);
        out[6] = on_fraction * cfg.thruster.duty;
        out[7] = on_fraction * cfg.thruster.duty * f64::from(operating);
        out[8] = dark as f64 / n;
        out[9] = coast as f64 / n;
        out[10] = 1.0 / x.period();
        Some(out)
    }

    fn rk4(&mut self, t: f64, y: &State, k1: &State, h: f64) -> Option<State> {
        let k2 = self.rates(t + 0.5 * h, &axpy(y, k1, 0.5 * h))?;
        let k3 = self.rates(t + 0.5 * h, &axpy(y, &k2, 0.5 * h))?;
        let k4 = self.rates(t + h, &axpy(y, &k3, h))?;
        let mut next = *y;
        for j in 0..STATE {
            next[j] += h / 6.0 * (k1[j] + 2.0 * k2[j] + 2.0 * k3[j] + k4[j]);
        }
        Some(next)
    }

    fn arrived(&self, y: &State) -> bool {
        self.cfg.within_tolerances(&Equinoctial::from_array(&y[..5]))
    }

    /// Longest step that keeps each targeted element's move within the step fraction.
    fn step_limit(&self, y: &State, k: &State) -> f64 {
        let cfg = self.cfg;
        let x = Equinoctial::from_array(&y[..5]);
        let e2 = x.f * x.f + x.g * x.g;
        let e = e2.sqrt();
        let one = 1.0 - e2;
        let e_dot_vec = x.f * k[1] + x.g * k[2];
        let a_rate = (k[0] / one + 2.0 * x.p * e_dot_vec / (one * one)).abs();
        let e_rate = if e > 1e-12 { (e_dot_vec / e).abs() } else { k[1].hypot(k[2]) };
        let s = x.h.hypot(x.k);
        let s_rate = if s > 1e-12 { ((x.h * k[3] + x.k * k[4]) / s).abs() } else { k[3].hypot(k[4]) };
        let i_rate = 2.0 * s_rate / (1.0 + s * s);
        let limit = |distance: f64, tol: f64, rate: f64| {
            if rate > 0.0 {
                STEP_FRACTION * (distance + tol) / rate
            } else {
                f64::INFINITY
            }
        };
        limit((x.a() - cfg.steering.a_target).abs(), cfg.tol_a, a_rate).min(limit(e, cfg.tol_e, e_rate)).min(limit(
            x.i(),
            cfg.tol_i,
            i_rate,
        ))
    }
}

fn axpy(y: &State, k: &State, h: f64) -> State {
    let mut out = *y;
    for j in 0..STATE {
        out[j] += h * k[j];
    }
    out
}

/// Averaged rates of (p, f, g, h, k) without thrust, `t` seconds after separation.
fn drift(cfg: &ElectricConfig, t: f64, x: &Equinoctial) -> [f64; 5] {
    let mut out = if cfg.sun_moon { x.third_body_derivative(&sun_and_moon(cfg.epoch_days + t / DAY)) } else { [0.0; 5] };
    if cfg.j2 {
        for (rate, turn) in out.iter_mut().zip(x.j2_secular_derivative()) {
            *rate += turn;
        }
    }
    out
}

/// Follow the orbit without thrust from `t0_s` to `t1_s` after separation. Returns the orbit at the end and the lowest perigee
/// on the way: its radius, m, and its time, s.
pub fn coast(cfg: &ElectricConfig, x0: Equinoctial, t0_s: f64, t1_s: f64) -> (Equinoctial, (f64, f64)) {
    let steps = ((t1_s - t0_s) / cfg.step_s).ceil().max(1.0);
    let h = (t1_s - t0_s) / steps;
    let rate = |t: f64, y: &[f64; 5]| drift(cfg, t, &Equinoctial::from_array(y));
    let add = |y: &[f64; 5], k: &[f64; 5], h: f64| std::array::from_fn::<f64, 5, _>(|j| y[j] + h * k[j]);
    let (mut y, mut low) = (x0.to_array(), (x0.perigee_radius(), t0_s));
    for j in 0..steps as usize {
        let t = t0_s + h * j as f64;
        let k1 = rate(t, &y);
        let k2 = rate(t + 0.5 * h, &add(&y, &k1, 0.5 * h));
        let k3 = rate(t + 0.5 * h, &add(&y, &k2, 0.5 * h));
        let k4 = rate(t + h, &add(&y, &k3, h));
        y = std::array::from_fn(|i| y[i] + h / 6.0 * (k1[i] + 2.0 * k2[i] + 2.0 * k3[i] + k4[i]));
        let perigee = Equinoctial::from_array(&y).perigee_radius();
        if perigee < low.0 {
            low = (perigee, t + h);
        }
    }
    (Equinoctial::from_array(&y), low)
}

/// Fly the electric phase from elements `x0` and mass `m0` starting `t0_s` after separation.
pub fn fly(cfg: &ElectricConfig, x0: Equinoctial, m0: f64, t0_s: f64) -> ElectricOutcome {
    let mut integ = Integrator::new(cfg);
    let mut y: State = [0.0; STATE];
    y[..5].copy_from_slice(&x0.to_array());
    y[5] = m0;
    let mut t = t0_s;
    let sample = |t: f64, y: &State, fraction: f64| Sample {
        t_s: t,
        mass: y[5],
        x: Equinoctial::from_array(&y[..5]),
        thrust_fraction: fraction,
        thrusters: cfg.power.thrusters_operating(t),
    };
    let mut samples = Vec::new();
    let mut steps = 0usize;
    let status = loop {
        // Every ending records at least the start state, so the history, the lowest perigee and
        // the thruster counts are defined even for a phase that never steps (for example a
        // chemical phase that leaves the mass at the guard).
        let stop = if integ.arrived(&y) {
            Some(ElectricStatus::Converged)
        } else if t >= cfg.t_limit_s {
            Some(ElectricStatus::NotConverged)
        } else if y[5] - cfg.mass_floor <= MASS_FLOOR_TOLERANCE_KG {
            Some(ElectricStatus::MassGuard)
        } else if steps >= STEP_BUDGET {
            Some(ElectricStatus::StepBudgetExhausted)
        } else {
            None
        };
        if let Some(status) = stop {
            if samples.is_empty() {
                samples.push(sample(t, &y, 0.0));
            }
            break status;
        }
        let Some(k1) = integ.rates(t, &y) else {
            if samples.is_empty() {
                samples.push(sample(t, &y, 0.0));
            }
            break ElectricStatus::PowerInsufficient;
        };
        if samples.is_empty() {
            samples.push(sample(t, &y, k1[6]));
        }
        // Never step through the mass floor: the flow is nearly constant within a step.
        let to_floor = if k1[5] < 0.0 { (y[5] - cfg.mass_floor) / -k1[5] } else { f64::INFINITY };
        let h = cfg.step_s.min(integ.step_limit(&y, &k1)).min(to_floor).max(MIN_STEP_S).min(cfg.t_limit_s - t);
        let Some(mut next) = integ.rk4(t, &y, &k1, h) else {
            break ElectricStatus::PowerInsufficient;
        };
        steps += 1;
        let mut taken = h;
        if integ.arrived(&next) {
            // Earliest arrival inside this step, to one second.
            let (mut lo, mut hi) = (0.0, h);
            while hi - lo > 1.0 {
                let mid = 0.5 * (lo + hi);
                match integ.rk4(t, &y, &k1, mid) {
                    Some(trial) if integ.arrived(&trial) => {
                        hi = mid;
                        next = trial;
                    }
                    Some(_) => lo = mid,
                    None => break,
                }
            }
            taken = hi;
        }
        let fraction = (next[6] - y[6]) / taken;
        t += taken;
        y = next;
        samples.push(sample(t, &y, fraction));
    };
    let thrust_one = cfg.thruster.thrust.0;
    let first = samples.first().map_or(t0_s, |s| s.t_s);
    let min_perigee_radius = samples.iter().map(|s| s.x.perigee_radius()).fold(f64::INFINITY, f64::min);
    let thrusters_min = samples.iter().map(|s| s.thrusters).min().unwrap_or(0);
    let thrusters_max = samples.iter().map(|s| s.thrusters).max().unwrap_or(0);
    let max_acceleration = samples.iter().map(|s| f64::from(s.thrusters) * thrust_one / s.mass).fold(0.0, f64::max);
    ElectricOutcome {
        status,
        t_start_s: first,
        t_end_s: t,
        m_start: m0,
        m_end: y[5],
        x_end: Equinoctial::from_array(&y[..5]),
        thrusting_s: y[6],
        thruster_s: y[7],
        shadow_s: y[8],
        coast_s: y[9],
        revolutions: y[10],
        min_perigee_radius,
        thrusters_min,
        thrusters_max,
        max_acceleration,
        steps,
        samples,
    }
}
