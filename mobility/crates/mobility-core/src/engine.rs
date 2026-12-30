//! Orchestration: checks the tested envelope, flies the plan and the frontier, evaluates
//! requirements and handover orders, and writes the result document.

use crate::chemical::{self, ChemicalOutcome, ChemicalPlan, Engine};
use crate::constants::{self, geo_radius, DAY, EARTH_RADIUS, PERIGEE_FLOOR_ALTITUDE};
use crate::electric::{self, ElectricConfig, ElectricOutcome, ElectricStatus, PowerModel, Thruster};
use crate::orbit::Classical;
use crate::qlaw::QLaw;
use crate::rocket::{delta_v, propellant_for};
use crate::scenario::{FieldError, Scenario};
use crate::service::{self, Blocked, DeadlineRule, FeeStatus, Judged, Terms, Vehicle};
use crate::units::{Kg, Mps, Newtons, Out, Seconds};
use serde_json::{json, Value};

/// Result schema identifier.
pub const RESULT_SCHEMA: &str = "vecteur.mobility.result/2";

/// Numerical mass guard as a fraction of the separated mass. Propellant loads never stop a phase
/// (they are checked as requirements, which gives the propellant actually needed); the guard
/// only keeps the integration finite for designs that would burn half their separated mass.
pub const MASS_GUARD_FRACTION: f64 = 0.5;

/// Tested envelope and the model-error allowance inside it. Each value comes from numerical
/// comparisons in the development suite. These have been checked
/// against direct integration and published results, not against flight data.
pub mod envelope {
    /// Largest initial inclination, deg (Edelbaum case at 28.5 deg).
    pub const MAX_INCLINATION_DEG: f64 = 30.0;
    /// Largest initial apogee altitude, km.
    pub const MAX_APOGEE_ALTITUDE_KM: f64 = 70_000.0;
    /// Largest arc swept by one chemical burn, deg (V-BURN: the impulsive model then misses
    /// at most about 1 % of the burn's velocity change).
    pub const MAX_BURN_ARC_DEG: f64 = 15.0;
    /// Bound on the velocity change an impulsive burn misses at the largest arc, as a fraction
    /// of the burn (V-BURN measured 1.0 % at 15 deg by interpolation; 20 % margin).
    pub const BURN_LOSS_AT_MAX_ARC: f64 = 0.012;
    /// Largest electric acceleration, m/s^2 (V-AVG: averaged and direct integration agree
    /// within the averaging uncertainty below it, and drift apart above it).
    pub const MAX_ELECTRIC_ACCELERATION: f64 = 3.0e-4;
    /// Allowance for the orbit-averaging error of the electric time and propellant, as a
    /// fraction (V-AVG: the averaged result was optimistic by 0.1 to 1.4 % in the sampled cases).
    /// A sampled residual with margin, not a proven bound.
    pub const AVERAGING_UNCERTAINTY: f64 = 0.015;
    /// Largest integration step, days (resolution study: at 0.5 d and 96 nodes the arrival is
    /// within 0.1 day and 0.1 kg of the finest setting; at 1 d and 48 nodes it is not).
    pub const MAX_STEP_DAYS: f64 = 0.5;
    /// Fewest averaging nodes per revolution (resolution study, see `MAX_STEP_DAYS`).
    pub const MIN_NODES: u32 = 96;
    /// The numerical band around a computed arrival, as a multiple of its change under the
    /// refined integration (half the step, twice the nodes): the error estimate of a
    /// first-order discretisation, conservative for higher orders.
    pub const NUMERICAL_BAND_FACTOR: f64 = 2.0;
    /// Largest angle between apogee and the line of nodes when burns change the plane, deg.
    /// Inside it the plane reached is computed in three dimensions (chemical module); beyond it
    /// an apogee plane change wastes most of its velocity change and is not tested.
    pub const MAX_APOGEE_NODE_OFFSET_DEG: f64 = 5.0;
    /// Last year covered by the low-precision Sun formulas (decimal year).
    pub const SUN_MODEL_END_YEAR: f64 = 2051.0;

    /// Bound on the fraction of a burn's velocity change that the impulsive model misses, for
    /// a burn sweeping `arc_deg` (quadratic in the arc, anchored at the envelope edge).
    pub fn burn_loss_bound(arc_deg: f64) -> f64 {
        BURN_LOSS_AT_MAX_ARC * (arc_deg / MAX_BURN_ARC_DEG).powi(2)
    }
}

struct Check {
    id: &'static str,
    path: &'static str,
    value: f64,
    limit: f64,
    at_most: bool,
    note: String,
}

impl Check {
    fn inside(&self) -> bool {
        if self.at_most {
            self.value <= self.limit
        } else {
            self.value >= self.limit
        }
    }
    fn to_json(&self, out: &Out) -> Value {
        json!({
            "id": self.id,
            "path": self.path,
            "value": out.n(self.id, self.value),
            "limit": out.n(self.id, self.limit),
            "rule": if self.at_most { "<=" } else { ">=" },
            "inside": self.inside(),
            "note": self.note,
        })
    }
}

/// Plan and outcome of one transfer.
struct Transfer {
    /// Perigee radius of the initial orbit, flown until the first burn, m.
    start_perigee_radius: f64,
    chem: ChemicalOutcome,
    elec: ElectricOutcome,
    /// Under the pull of the Sun and the Moon: the lowest perigee of the wait, its radius, m, and its time, s.
    wait_low: Option<(f64, f64)>,
}

impl Transfer {
    fn converged(&self) -> bool {
        self.elec.status == ElectricStatus::Converged
    }
    fn arrival_day(&self) -> Option<f64> {
        self.converged().then_some(self.elec.t_end_s / DAY)
    }
    fn arrival_mass(&self) -> Option<f64> {
        self.converged().then_some(self.elec.m_end)
    }
    fn chemical_used(&self, m0: f64) -> f64 {
        m0 - self.chem.m_end
    }
    fn electric_used(&self) -> f64 {
        self.elec.m_start - self.elec.m_end
    }
    fn max_arc_deg(&self) -> f64 {
        self.chem.burns.iter().map(|b| b.arc.to_degrees()).fold(0.0, f64::max)
    }
    /// Lowest perigee altitude flown from the initial orbit to arrival, km.
    fn min_perigee_altitude_km(&self) -> f64 {
        let chem = self.chem.burns.iter().map(|b| b.perigee_after).fold(self.start_perigee_radius, f64::min);
        let wait = self.wait_low.map_or(f64::INFINITY, |(radius, _)| radius);
        let lowest = (chem.min(wait).min(self.elec.min_perigee_radius) - EARTH_RADIUS) / 1000.0;
        // A perigee given at the floor comes back from a (1 - e) some nanometres below it.
        let floor = PERIGEE_FLOOR_ALTITUDE / 1000.0;
        if (lowest - floor).abs() < 1e-6 {
            floor
        } else {
            lowest
        }
    }
    /// Why the perigee has a floor. When the Sun and the Moon pull it below, also the day and what to change.
    fn perigee_note(&self) -> String {
        let height = self.min_perigee_altitude_km();
        match self.wait_low {
            Some((radius, t)) if height < PERIGEE_FLOOR_ALTITUDE / 1000.0 => {
                let flown = self.elec.samples.iter().map(|s| (s.x.perigee_radius(), s.t_s));
                let (_, t) = flown.fold((radius, t), |low, s| if s.0 < low.0 { s } else { low });
                let (pull, change) = if t <= self.elec.t_start_s {
                    ("The Sun and the Moon lower the perigee", "Fire earlier, separate with a higher perigee")
                } else {
                    ("The Sun and the Moon help to lower the perigee", "Separate with a higher perigee")
                };
                format!("{pull} to {height:.0} km on day {:.0}. Drag is not modelled, so it must stay above this limit. {change}, or choose another date or node.", t / DAY)
            }
            _ => "Drag is not modelled; the perigee must stay above this altitude.".into(),
        }
    }
    /// What the transfer delivers, as judged against the requirements.
    fn outcome(&self, m0: f64) -> Outcome {
        Outcome {
            day: self.arrival_day(),
            mass: self.arrival_mass(),
            chem: self.chemical_used(m0),
            elec: self.electric_used(),
            min_perigee_km: self.min_perigee_altitude_km(),
        }
    }
    /// Model-error allowance of this transfer (`None` without arrival).
    fn bound(&self, engine: &Engine) -> Option<Bound> {
        self.converged().then(|| {
            let e = &self.elec;
            let chem_extra = self.chem.burns.iter().fold(0.0, |sum, b| {
                let missed = Mps(envelope::burn_loss_bound(b.arc.to_degrees()) * b.dv);
                sum + propellant_for(Kg(b.m_after), missed, engine.isp).0
            });
            let elec_extra = envelope::AVERAGING_UNCERTAINTY * self.electric_used();
            Bound {
                late_days: envelope::AVERAGING_UNCERTAINTY * (e.t_end_s - e.t_start_s) / DAY,
                chem_extra,
                elec_extra,
                low_kg: chem_extra + elec_extra,
            }
        })
    }
    fn checks(&self) -> Vec<Check> {
        vec![
            Check {
                id: "max_burn_arc_deg",
                path: "chemical_phase.burns",
                value: self.max_arc_deg(),
                limit: envelope::MAX_BURN_ARC_DEG,
                at_most: true,
                note: "Impulsive burns are checked against finite burns up to this arc; split the chemical phase into more burns.".into(),
            },
            Check {
                id: "max_electric_acceleration_m_s2",
                path: "electric_propulsion.thrust_per_thruster_mn",
                value: self.elec.max_acceleration,
                limit: envelope::MAX_ELECTRIC_ACCELERATION,
                at_most: true,
                note: "Orbit averaging is checked against direct integration up to this acceleration.".into(),
            },
            Check {
                id: "min_perigee_altitude_km",
                path: "initial_orbit.perigee_altitude_km",
                value: self.min_perigee_altitude_km(),
                limit: PERIGEE_FLOOR_ALTITUDE / 1000.0,
                at_most: false,
                note: self.perigee_note(),
            },
        ]
    }
}

struct Context<'a> {
    sc: &'a Scenario,
    initial: Classical,
    engine: Engine,
    m0: f64,
}

impl<'a> Context<'a> {
    fn new(sc: &'a Scenario) -> Self {
        let o = &sc.initial_orbit;
        let initial = Classical::from_apsides(
            EARTH_RADIUS + o.perigee_altitude_km * 1000.0,
            EARTH_RADIUS + o.apogee_altitude_km * 1000.0,
            o.inclination_deg.to_radians(),
            o.raan_deg.to_radians(),
            o.argument_of_perigee_deg.to_radians(),
        );
        let engine = Engine { thrust: Newtons(sc.chemical.thrust_n), isp: Seconds(sc.chemical.isp_s) };
        Self { sc, initial, engine, m0: sc.spacecraft.separated_mass_kg }
    }

    fn power(&self) -> PowerModel {
        let e = &self.sc.electric;
        PowerModel {
            array_bol_w: e.array_power_bol_w,
            epoch_days: self.sc.epoch.days_since_j2000(),
            loss_per_year: e.array_power_loss_per_year,
            bus_w: e.bus_power_w,
            per_thruster_w: e.input_power_per_thruster_w,
            installed: e.thrusters_installed,
        }
    }

    fn thruster(&self) -> Thruster {
        let e = &self.sc.electric;
        Thruster { thrust: Newtons(e.thrust_per_thruster_mn / 1000.0), isp: Seconds(e.isp_s), duty: e.duty_cycle }
    }

    fn electric_config(&self, step_days: f64, nodes: u32) -> ElectricConfig {
        let e = &self.sc.electric;
        let s = &self.sc.solver;
        ElectricConfig {
            power: self.power(),
            thruster: self.thruster(),
            steering: QLaw { w_a: e.weight_a, w_e: e.weight_e, w_i: e.weight_i, a_target: geo_radius() },
            coast_threshold: e.coast_effectivity_threshold,
            j2: s.j2,
            sun_moon: s.sun_moon,
            shadow: s.earth_shadow,
            nodes: nodes as usize,
            step_s: step_days * DAY,
            tol_a: s.tol_a_km * 1000.0,
            tol_e: s.tol_e,
            tol_i: s.tol_i_deg.to_radians(),
            t_limit_s: s.max_transfer_days * DAY,
            epoch_days: self.sc.epoch.days_since_j2000(),
            mass_floor: MASS_GUARD_FRACTION * self.m0,
        }
    }

    fn plan(&self) -> ChemicalPlan {
        let c = &self.sc.chemical;
        ChemicalPlan {
            target_perigee_radius: EARTH_RADIUS + c.target_perigee_altitude_km * 1000.0,
            target_inclination: c.target_inclination_deg.to_radians(),
            burns: c.burns,
            revolutions_before_first_burn: c.revolutions_before_first_burn,
            revolutions_between_burns: c.revolutions_between_burns,
        }
    }

    /// Frontier plan at chemical fraction `s`: same schedule, at least one burn when s > 0.
    fn fraction_plan(&self, s: f64) -> ChemicalPlan {
        let (rp, inc) = chemical::fraction_targets(&self.initial, s);
        let base = self.plan();
        ChemicalPlan { target_perigee_radius: rp, target_inclination: inc, burns: if s > 0.0 { base.burns.max(1) } else { 0 }, ..base }
    }

    fn transfer(&self, plan: &ChemicalPlan, step_days: f64, nodes: u32) -> Transfer {
        let chem = chemical::fly(&self.initial, plan, &self.engine, self.m0);
        let cfg = self.electric_config(step_days, nodes);
        let mut start = chem.orbit_end.to_equinoctial();
        // An orbit already inside the GEO tolerances arrives at the last burn, not after a delay.
        let delay = if cfg.within_tolerances(&start) { 0.0 } else { self.sc.electric.start_delay_days * DAY };
        let mut wait_low = None;
        if cfg.sun_moon {
            let (after, low) = electric::coast(&cfg, start, chem.end_t_s, chem.end_t_s + delay);
            (start, wait_low) = (after, Some(low));
        } else if cfg.j2 {
            start = chem.orbit_end.coasted(delay).to_equinoctial();
        }
        let elec = electric::fly(&cfg, start, chem.m_end, chem.end_t_s + delay);
        Transfer { start_perigee_radius: self.initial.a * (1.0 - self.initial.e), chem, elec, wait_low }
    }

    /// Envelope checks of the scenario itself.
    fn scenario_checks(&self) -> Vec<Check> {
        let sc = self.sc;
        let s = &sc.solver;
        let end_year = 2000.0 + (sc.epoch.days_since_j2000() + s.max_transfer_days) / constants::JULIAN_YEAR_DAYS;
        vec![
            Check {
                id: "initial_inclination_deg",
                path: "initial_orbit.inclination_deg",
                value: sc.initial_orbit.inclination_deg,
                limit: envelope::MAX_INCLINATION_DEG,
                at_most: true,
                note: "Plane-change steering is checked up to this inclination.".into(),
            },
            Check {
                id: "initial_apogee_altitude_km",
                path: "initial_orbit.apogee_altitude_km",
                value: sc.initial_orbit.apogee_altitude_km,
                limit: envelope::MAX_APOGEE_ALTITUDE_KM,
                at_most: true,
                note: if s.sun_moon {
                    "The averaged pull of the Sun and the Moon is checked against direct integration up to this apogee."
                } else {
                    "The averaged flight is checked against direct integration up to this apogee. The pull of the Sun and the Moon is left out, which can cost far more than the stated allowance: it moved the arrival of one slow transfer from day 314 to day 398. Set force_model.sun_moon to true to count it."
                }
                .into(),
            },
            Check {
                id: "sun_model_end_year",
                path: "epoch_utc",
                value: end_year,
                limit: envelope::SUN_MODEL_END_YEAR,
                at_most: true,
                note: "The low-precision Sun formulas are stated for 1950-2050.".into(),
            },
            Check {
                id: "step_days",
                path: "numerics.step_days",
                value: s.step_days,
                limit: envelope::MAX_STEP_DAYS,
                at_most: true,
                note: "Larger steps are outside the resolution study.".into(),
            },
            Check {
                id: "nodes_per_orbit",
                path: "numerics.nodes_per_orbit",
                value: f64::from(s.nodes_per_orbit),
                limit: f64::from(envelope::MIN_NODES),
                at_most: false,
                note: "Fewer averaging nodes are outside the resolution study.".into(),
            },
        ]
    }

    /// Envelope checks of one chemical plan (the scenario's own or a frontier point's).
    fn plan_checks(&self, plan: &ChemicalPlan) -> Vec<Check> {
        let mut checks = Vec::new();
        if plan.burns > 0 && plan.target_inclination < self.initial.i {
            let w = self.sc.initial_orbit.argument_of_perigee_deg;
            let offset = (w - 180.0).abs().min(w).min(360.0 - w);
            checks.push(Check {
                id: "apogee_node_offset_deg",
                path: "initial_orbit.argument_of_perigee_deg",
                value: offset,
                limit: envelope::MAX_APOGEE_NODE_OFFSET_DEG,
                at_most: true,
                note: "Apogee plane changes are tested with the apogee near the line of nodes; the plane reached is computed from the apogee position.".into(),
            });
        }
        checks
    }

    /// One plan judged as computed, refined, at its pessimistic bound and at the optimistic
    /// edge of its numerical band.
    fn decision(&self, tr: &Transfer, fine: &Transfer) -> Decision {
        let nominal = tr.outcome(self.m0);
        let refined = fine.outcome(self.m0);
        let band = match (nominal.day, refined.day, nominal.mass, refined.mass) {
            (Some(d0), Some(d1), Some(m0), Some(m1)) => Some(Band {
                days: envelope::NUMERICAL_BAND_FACTOR * (d1 - d0).abs(),
                kg: envelope::NUMERICAL_BAND_FACTOR * (m1 - m0).abs(),
                elec_kg: envelope::NUMERICAL_BAND_FACTOR * (refined.elec - nominal.elec).abs(),
            }),
            _ => None,
        };
        let bound = tr.bound(&self.engine);
        let pessimistic = nominal.shifted(bound.as_ref(), band.as_ref(), -1.0);
        let optimistic = nominal.shifted(None, band.as_ref(), 1.0);
        let states = [nominal, refined, pessimistic, optimistic];
        Decision { states, met: states.map(|o| self.judge(&o)), bound, band }
    }

    /// Which requirements an outcome meets, in [`REQUIREMENTS`] order. Exact comparisons.
    fn judge(&self, o: &Outcome) -> [bool; REQUIREMENT_COUNT] {
        let r = &self.sc.requirements;
        let sp = &self.sc.spacecraft;
        [
            o.mass.is_some_and(|m| m >= r.min_arrival_mass_kg),
            o.day.is_some_and(|d| r.rule.met(d, r.arrival_deadline_day)),
            o.chem <= sp.chemical_loaded_kg,
            o.elec <= sp.electric_loaded_kg,
            o.day.is_some(),
            o.min_perigee_km >= PERIGEE_FLOOR_ALTITUDE / 1000.0,
        ]
    }

    /// The vehicle the handovers fly with, from one outcome (`None` without arrival).
    fn vehicle(&self, o: &Outcome) -> Option<Vehicle> {
        let sp = &self.sc.spacecraft;
        Some(Vehicle {
            arrival_day: o.day?,
            mass: o.mass?,
            chemical_left: sp.chemical_loaded_kg - o.chem,
            electric_left: sp.electric_loaded_kg - o.elec,
            power: self.power(),
            thrust: self.thruster().thrust,
            electric_isp: Seconds(self.sc.electric.isp_s),
            duty: self.sc.electric.duty_cycle,
            chemical_isp: Seconds(self.sc.chemical.isp_s),
        })
    }
}

/// The electric phase of a scenario's own plan: configuration, start mass and start time as [`simulate`] flies it, and the orbit
/// that the last burn leaves. [`simulate`] first lets J2, and the Sun and the Moon when they are asked for, turn that orbit through
/// the wait. Used by the independent validation tools.
#[derive(Debug, Clone, PartialEq)]
pub struct ElectricProblem {
    /// Electric phase configuration.
    pub cfg: ElectricConfig,
    /// Elements after the last burn, before the wait.
    pub x0: crate::orbit::Equinoctial,
    /// Mass after the chemical phase, kg.
    pub m0: f64,
    /// Start time since separation, s.
    pub t0_s: f64,
}

/// The electric problem of a checked scenario (see [`ElectricProblem`]).
pub fn electric_problem(sc: &Scenario) -> ElectricProblem {
    let ctx = Context::new(sc);
    let tr = ctx.transfer(&ctx.plan(), sc.solver.step_days, sc.solver.nodes_per_orbit);
    let x0 = tr.chem.orbit_end.to_equinoctial();
    ElectricProblem {
        cfg: ctx.electric_config(sc.solver.step_days, sc.solver.nodes_per_orbit),
        x0,
        m0: tr.chem.m_end,
        t0_s: tr.elec.t_start_s,
    }
}

/// Requirements every transfer is judged against, in result order: id, quantity, unit.
const REQUIREMENTS: [(&str, &str, &str); 6] = [
    ("arrival_mass", "mass at GEO arrival", "kg"),
    ("arrival_deadline", "GEO arrival day since separation", "day"),
    ("chemical_propellant", "chemical propellant used", "kg"),
    ("electric_propellant", "electric propellant used to arrival", "kg"),
    ("transfer_converged", "day the GEO tolerances are reached", "day"),
    ("perigee_floor", "lowest perigee altitude flown from the initial orbit to arrival", "km"),
];
const REQUIREMENT_COUNT: usize = REQUIREMENTS.len();

/// What one transfer state delivers, as judged against the requirements.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Outcome {
    day: Option<f64>,
    mass: Option<f64>,
    chem: f64,
    elec: f64,
    min_perigee_km: f64,
}

/// Model-error allowance: how much later and lighter the arrival may be, and how much
/// more of each propellant the transfer may need (one-sided: the model is optimistic).
#[derive(Debug, Clone, Copy, PartialEq)]
struct Bound {
    late_days: f64,
    low_kg: f64,
    chem_extra: f64,
    elec_extra: f64,
}

/// Numerical band of one transfer: `NUMERICAL_BAND_FACTOR` times its change under refinement.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Band {
    days: f64,
    kg: f64,
    elec_kg: f64,
}

impl Outcome {
    /// This outcome moved by the model-error bound (always unfavourable) and by the numerical
    /// band in direction `sign` (+1 favourable: earlier, heavier, less propellant).
    fn shifted(&self, bound: Option<&Bound>, band: Option<&Band>, sign: f64) -> Outcome {
        let b = bound.map_or((0.0, 0.0, 0.0, 0.0), |b| (b.late_days, b.low_kg, b.chem_extra, b.elec_extra));
        let n = band.map_or((0.0, 0.0, 0.0), |n| (n.days, n.kg, n.elec_kg));
        Outcome {
            day: self.day.map(|d| d + b.0 - sign * n.0),
            mass: self.mass.map(|m| m - b.1 + sign * n.1),
            chem: self.chem + b.2,
            elec: self.elec + b.3 - sign * n.2,
            min_perigee_km: self.min_perigee_km,
        }
    }
}

/// One plan judged in four states: as computed; rerun at half the step and twice the nodes;
/// at the pessimistic bound (model-error allowance plus the numerical band, both unfavourable);
/// at the optimistic edge of the numerical band. A decision is settled only when all agree.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Decision {
    states: [Outcome; 4],
    met: [[bool; REQUIREMENT_COUNT]; 4],
    bound: Option<Bound>,
    band: Option<Band>,
}

impl Decision {
    fn nominal(&self) -> &Outcome {
        &self.states[0]
    }
    /// Requirement `j` has the same outcome in every state.
    fn settled(&self, j: usize) -> bool {
        self.met.iter().all(|m| m[j] == self.met[0][j])
    }
    /// How much later and lighter the pessimistic state arrives than the computed one.
    fn pessimistic_shift(&self) -> (f64, f64) {
        let b = self.bound.map_or((0.0, 0.0), |b| (b.late_days, b.low_kg));
        let n = self.band.map_or((0.0, 0.0), |n| (n.days, n.kg));
        (b.0 + n.0, b.1 + n.1)
    }
    /// Every requirement met in state `k`.
    fn all_met(&self, k: usize) -> bool {
        self.met[k].iter().all(|&m| m)
    }
    /// `yes` or `no` when every state agrees, `open` otherwise.
    fn verdict(&self) -> &'static str {
        match service::agreed((0..self.met.len()).map(|k| self.all_met(k))) {
            Some(true) => "yes",
            Some(false) => "no",
            None => "open",
        }
    }
    /// A requirement's outcome when settled, `None` otherwise.
    fn settled_met(&self, j: usize) -> Option<bool> {
        self.settled(j).then_some(self.met[0][j])
    }
    /// Sentences naming each requirement whose outcome changes between states.
    fn unsettled_reasons(&self, ctx: &Context) -> Vec<String> {
        (0..REQUIREMENT_COUNT)
            .filter(|&j| !self.settled(j))
            .map(|j| {
                let (late, low) = self.pessimistic_shift();
                let (early, heavy) = self.band.map_or((0.0, 0.0), |b| (b.days, b.kg));
                let flips: Vec<String> = (1..self.met.len())
                    .filter(|&k| self.met[k][j] != self.met[0][j])
                    .map(|k| match k {
                        1 => format!(
                            "under the refined integration (step {} d, {} nodes)",
                            0.5 * ctx.sc.solver.step_days,
                            2 * ctx.sc.solver.nodes_per_orbit
                        ),
                        2 => format!("at the pessimistic bound (arrival up to {late:.2} days later and {low:.2} kg lighter)"),
                        _ => format!("at the optimistic edge of the numerical band (arrival up to {early:.3} days earlier and {heavy:.3} kg heavier)"),
                    })
                    .collect();
                format!(
                    "The {} requirement is {} as computed but not {}.",
                    REQUIREMENTS[j].0,
                    if self.met[0][j] { "met" } else { "missed" },
                    flips.join(" nor ")
                )
                .replace(" but not under", " but changes under")
                .replace(" but not at", " but changes at")
            })
            .collect()
    }
}

/// Run a checked scenario and write the result document. `input_sha256` identifies the
/// scenario as the engine read it (see [`crate::simulate_json`]).
pub fn simulate(sc: &Scenario, input_sha256: &str, out: &Out) -> Value {
    let ctx = Context::new(sc);
    let plan = ctx.plan();
    let mut checks = ctx.scenario_checks();
    checks.extend(ctx.plan_checks(&plan));
    if checks.iter().any(|c| !c.inside()) {
        return unsupported(sc, input_sha256, &checks, out);
    }
    let tr = ctx.transfer(&plan, sc.solver.step_days, sc.solver.nodes_per_orbit);
    checks.extend(tr.checks());
    if checks.iter().any(|c| !c.inside()) {
        return unsupported(sc, input_sha256, &checks, out);
    }
    let fine = ctx.transfer(&plan, 0.5 * sc.solver.step_days, 2 * sc.solver.nodes_per_orbit);
    let decision = ctx.decision(&tr, &fine);
    json!({
        "schema": RESULT_SCHEMA,
        "status": "computed",
        "unsupported": [],
        "model": model_json(sc, input_sha256),
        "case": case_json(sc),
        "answer": answer(&ctx, &tr, &decision, out),
        "requirements": requirements(&ctx, &decision, out),
        "transfer": transfer_json(&ctx, &tr, out),
        "history": history_json(&ctx, &tr, out),
        "service": service_json(&ctx, &decision, out),
        "frontier": frontier_json(&ctx, out),
        "assumptions": assumptions(sc),
        "limits": limits(),
        "envelope": {"checks": checks.iter().map(|c| c.to_json(out)).collect::<Vec<_>>()},
    })
}

fn model_json(sc: &Scenario, input_sha256: &str) -> Value {
    json!({
        "package": "vecteur-mobility",
        "version": env!("CARGO_PKG_VERSION"),
        "engine": "mobility-core",
        "engine_build": crate::ENGINE_BUILD,
        "input_sha256": input_sha256,
        "electric_method": "orbit-averaged Gauss equations in modified equinoctial elements, Q-law steering, RK4",
        "chemical_method": "impulsive apogee burns along the straight apogee-velocity segment; plane reached computed about the apogee radius vector",
        "constants": constants::echo(sc.solver.sun_moon),
    })
}

fn case_json(sc: &Scenario) -> Value {
    json!({"id": sc.case.id, "title": sc.case.title, "origin": sc.case.origin, "epoch_utc": sc.epoch_text})
}

fn unsupported(sc: &Scenario, input_sha256: &str, checks: &[Check], out: &Out) -> Value {
    let failed: Vec<Value> = checks
        .iter()
        .filter(|c| !c.inside())
        .map(|c| {
            json!({
                "code": c.id,
                "path": c.path,
                "reason": format!("{} = {:.6} is outside the tested envelope ({} {}). {}",
                    c.id, c.value, if c.at_most { "<=" } else { ">=" }, c.limit, c.note),
            })
        })
        .collect();
    json!({
        "schema": RESULT_SCHEMA,
        "status": "unsupported",
        "unsupported": failed,
        "model": model_json(sc, input_sha256),
        "case": case_json(sc),
        "answer": Value::Null,
        "requirements": Value::Null,
        "transfer": Value::Null,
        "history": Value::Null,
        "service": Value::Null,
        "frontier": Value::Null,
        "assumptions": assumptions(sc),
        "limits": limits(),
        "envelope": {"checks": checks.iter().map(|c| c.to_json(out)).collect::<Vec<_>>()},
    })
}

fn requirements(ctx: &Context, d: &Decision, out: &Out) -> Vec<Value> {
    let r = &ctx.sc.requirements;
    let sp = &ctx.sc.spacecraft;
    let o = d.nominal();
    let floor_km = PERIGEE_FLOOR_ALTITUDE / 1000.0;
    let limit_days = ctx.sc.solver.max_transfer_days;
    // (value, limit, rule, margin) per requirement, in REQUIREMENTS order.
    let rows: [(Option<f64>, f64, &str, Option<f64>); REQUIREMENT_COUNT] = [
        (o.mass, r.min_arrival_mass_kg, ">=", o.mass.map(|m| m - r.min_arrival_mass_kg)),
        (o.day, r.arrival_deadline_day, r.rule.symbol(), o.day.map(|day| r.arrival_deadline_day - day)),
        (Some(o.chem), sp.chemical_loaded_kg, "<=", Some(sp.chemical_loaded_kg - o.chem)),
        (Some(o.elec), sp.electric_loaded_kg, "<=", Some(sp.electric_loaded_kg - o.elec)),
        (o.day, limit_days, "<=", o.day.map(|day| limit_days - day)),
        (Some(o.min_perigee_km), floor_km, ">=", Some(o.min_perigee_km - floor_km)),
    ];
    REQUIREMENTS
        .iter()
        .zip(rows)
        .enumerate()
        .map(|(j, ((id, quantity, unit), (value, limit, rule, margin)))| {
            json!({
                "id": id,
                "quantity": quantity,
                "unit": unit,
                "value": out.opt(id, value),
                "limit": out.n(id, limit),
                "rule": rule,
                "met": d.met[0][j],
                "margin": out.opt(id, margin),
                "settled": d.settled(j),
            })
        })
        .collect()
}

fn numerical_check(ctx: &Context, d: &Decision, out: &Out) -> Value {
    let [n, f, _, _] = d.states;
    let delta = |a: Option<f64>, b: Option<f64>| a.zip(b).map(|(x, y)| y - x);
    json!({
        "refined_step_days": out.n("refined_step_days", 0.5 * ctx.sc.solver.step_days),
        "refined_nodes_per_orbit": 2 * ctx.sc.solver.nodes_per_orbit,
        "arrival_day_change": out.opt("arrival_day_change", delta(n.day, f.day)),
        "arrival_mass_change_kg": out.opt("arrival_mass_change_kg", delta(n.mass, f.mass)),
        "band_days": out.opt("band_days", d.band.map(|b| b.days)),
        "band_kg": out.opt("band_kg", d.band.map(|b| b.kg)),
        "verdict_unchanged": d.all_met(1) == d.all_met(0),
    })
}

/// Pessimistic edge of the model-error allowance: how much later and lighter the arrival may
/// be, and whether the verdict survives at that bound.
fn uncertainty_json(d: &Decision, out: &Out) -> Value {
    if d.bound.is_none() {
        return Value::Null;
    }
    let (late, low) = d.pessimistic_shift();
    json!({
        "arrival_later_by_up_to_days": out.n("uncertainty.late", late),
        "arrival_mass_lower_by_up_to_kg": out.n("uncertainty.low", low),
        "verdict_at_bound": if d.all_met(2) { "yes" } else { "no" },
        "verdict_robust": d.all_met(2) == d.all_met(0),
        "basis": [
            format!("Numerical band: {} times the change under the refined integration (see numerical_check), both ways.", envelope::NUMERICAL_BAND_FACTOR),
            format!("Orbit averaging is taken as optimistic by up to {:.1} % of the electric time and propellant. With one revolution allowed on either side, 1,605 of 1,608 transfers flown step by step arrived inside this allowance. All steered with the weights 1, 1, 1 or 1, 0.5, 2 and without a coasting threshold. With others an arrival can lie far outside. A sampled allowance, not a proven bound.", 100.0 * envelope::AVERAGING_UNCERTAINTY),
            format!("Impulsive burns miss up to {:.1} % x (arc / {:.0} deg)^2 of each burn's velocity change (validation V-BURN).", 100.0 * envelope::BURN_LOSS_AT_MAX_ARC, envelope::MAX_BURN_ARC_DEG),
            "The allowance excludes other steering laws and forces outside the stated model. The comparisons do not bound the difference from an optimal trajectory.".to_string(),
        ],
    })
}

fn answer(ctx: &Context, tr: &Transfer, d: &Decision, out: &Out) -> Value {
    let r = &ctx.sc.requirements;
    let sp = &ctx.sc.spacecraft;
    let o = d.nominal();
    let question = format!(
        "Can the {:.0} kg spacecraft reach GEO with at least {:.0} kg {} day {}?",
        ctx.m0,
        r.min_arrival_mass_kg,
        if r.rule == DeadlineRule::StrictlyBefore { "strictly before" } else { "on or before" },
        r.arrival_deadline_day
    );
    let mut reasons = Vec::new();
    match (o.day, o.mass) {
        (Some(day), Some(mass)) => {
            let ok_mass = mass >= r.min_arrival_mass_kg;
            let ok_day = r.rule.met(day, r.arrival_deadline_day);
            reasons.push(format!(
                "Arrival mass {mass:.1} kg {} the {:.1} kg minimum (margin {:+.1} kg).",
                if ok_mass { "meets" } else { "misses" },
                r.min_arrival_mass_kg,
                mass - r.min_arrival_mass_kg
            ));
            reasons.push(format!(
                "Arrival on day {day:.2} {} {} day {} (margin {:+.2} days).",
                if ok_day { "is" } else { "is not" },
                if r.rule == DeadlineRule::StrictlyBefore { "strictly before" } else { "on or before" },
                r.arrival_deadline_day,
                r.arrival_deadline_day - day
            ));
        }
        _ => reasons.push(no_arrival_reason(&tr.elec)),
    }
    if o.chem > sp.chemical_loaded_kg {
        reasons.push(format!("Chemical propellant needed {:.1} kg exceeds the {:.1} kg loaded.", o.chem, sp.chemical_loaded_kg));
    }
    if o.elec > sp.electric_loaded_kg {
        reasons.push(format!("Electric propellant needed {:.1} kg exceeds the {:.1} kg loaded.", o.elec, sp.electric_loaded_kg));
    }
    let verdict = d.verdict();
    if verdict == "open" {
        reasons.extend(d.unsettled_reasons(ctx));
        reasons.push(format!(
            "The verdict is kept open: as computed it is {}, but the numerical check or the model-error allowance changes it, so neither yes nor no is claimed.",
            if d.all_met(0) { "yes" } else { "no" }
        ));
    }
    json!({
        "question": question,
        "verdict": verdict,
        "reasons": reasons,
        "arrival_day": out.opt("answer.arrival_day", o.day),
        "arrival_mass_kg": out.opt("answer.arrival_mass_kg", o.mass),
        "mass_margin_kg": out.opt("answer.mass_margin_kg", o.mass.map(|m| m - r.min_arrival_mass_kg)),
        "time_margin_days": out.opt("answer.time_margin_days", o.day.map(|day| r.arrival_deadline_day - day)),
        "numerical_check": numerical_check(ctx, d, out),
        "uncertainty": uncertainty_json(d, out),
    })
}

/// Why an electric phase that did not converge has no arrival.
fn no_arrival_reason(e: &ElectricOutcome) -> String {
    let day = e.t_end_s / DAY;
    match e.status {
        ElectricStatus::PowerInsufficient => {
            format!("The array cannot run one electric thruster after the bus load on day {day:.1}; there is no arrival.")
        }
        ElectricStatus::MassGuard if e.t_end_s <= e.t_start_s => format!(
            "The chemical phase leaves {:.1} kg, at or below the numerical guard ({:.0} % of the separated mass), so the electric phase cannot start; there is no arrival.",
            e.m_start,
            100.0 * MASS_GUARD_FRACTION
        ),
        ElectricStatus::MassGuard => format!(
            "The mass fell to the numerical guard ({:.0} % of the separated mass) on day {day:.1} before reaching GEO.",
            100.0 * MASS_GUARD_FRACTION
        ),
        ElectricStatus::StepBudgetExhausted => {
            format!("The integration step budget ran out on day {day:.1} before reaching GEO.")
        }
        ElectricStatus::NotConverged | ElectricStatus::Converged => {
            format!("The electric phase does not reach the GEO tolerances by day {day:.1}; there is no arrival.")
        }
    }
}

fn orbit_json(x: &Classical, out: &Out) -> Value {
    let rp = x.a * (1.0 - x.e);
    let ra = x.a * (1.0 + x.e);
    json!({
        "semi_major_axis_km": out.n("orbit.a", x.a / 1000.0),
        "eccentricity": out.n("orbit.e", x.e),
        "inclination_deg": out.n("orbit.i", x.i.to_degrees()),
        "perigee_altitude_km": out.n("orbit.rp", (rp - EARTH_RADIUS) / 1000.0),
        "apogee_altitude_km": out.n("orbit.ra", (ra - EARTH_RADIUS) / 1000.0),
        "period_hours": out.n("orbit.period", std::f64::consts::TAU * (x.a.powi(3) / constants::MU_EARTH).sqrt() / 3600.0),
    })
}

fn transfer_json(ctx: &Context, tr: &Transfer, out: &Out) -> Value {
    let burns: Vec<Value> = tr
        .chem
        .burns
        .iter()
        .map(|b| {
            json!({
                "index": b.index,
                "day": out.n("burn.day", b.t_s / DAY),
                "delta_v_m_s": out.n("burn.dv", b.dv),
                "mass_before_kg": out.n("burn.m0", b.m_before),
                "mass_after_kg": out.n("burn.m1", b.m_after),
                "propellant_kg": out.n("burn.prop", b.m_before - b.m_after),
                "duration_s": out.n("burn.duration", b.duration_s),
                "arc_deg": out.n("burn.arc", b.arc.to_degrees()),
                "perigee_altitude_after_km": out.n("burn.rp", (b.perigee_after - EARTH_RADIUS) / 1000.0),
                "inclination_after_deg": out.n("burn.i", b.inclination_after.to_degrees()),
                "period_after_hours": out.n("burn.period", b.period_after_s / 3600.0),
            })
        })
        .collect();
    let e = &tr.elec;
    let duration = e.t_end_s - e.t_start_s;
    let frac = |x: f64| if duration > 0.0 { x / duration } else { 0.0 };
    let xe = e.x_end;
    let sp = &ctx.sc.spacecraft;
    let arrival = if tr.converged() {
        json!({
            "day": out.n("arrival.day", e.t_end_s / DAY),
            "mass_kg": out.n("arrival.mass", e.m_end),
            "chemical_propellant_remaining_kg": out.n("arrival.chem", sp.chemical_loaded_kg - tr.chemical_used(ctx.m0)),
            "electric_propellant_remaining_kg": out.n("arrival.elec", sp.electric_loaded_kg - tr.electric_used()),
        })
    } else {
        Value::Null
    };
    json!({
        "initial_orbit": orbit_json(&ctx.initial, out),
        "chemical": {
            "delta_v_m_s": out.n("chem.dv", tr.chem.dv),
            "propellant_kg": out.n("chem.prop", tr.chemical_used(ctx.m0)),
            "end_day": out.n("chem.end", tr.chem.end_t_s / DAY),
            "max_burn_arc_deg": out.n("chem.arc", tr.max_arc_deg()),
            "orbit_after": orbit_json(&tr.chem.orbit_end, out),
            "burns": burns,
        },
        "electric": {
            "status": e.status.label(),
            "start_day": out.n("elec.start", e.t_start_s / DAY),
            "end_day": out.n("elec.end", e.t_end_s / DAY),
            "duration_days": out.n("elec.duration", duration / DAY),
            "delta_v_m_s": out.n("elec.dv", delta_v(Kg(e.m_start), Kg(e.m_end), Seconds(ctx.sc.electric.isp_s)).0),
            "propellant_kg": out.n("elec.prop", tr.electric_used()),
            "thrusting_hours": out.n("elec.thrusting", e.thrusting_s / 3600.0),
            "thruster_hours_total": out.n("elec.thruster_hours", e.thruster_s / 3600.0),
            "eclipse_fraction": out.n("elec.eclipse", frac(e.shadow_s)),
            "coast_fraction": out.n("elec.coast", frac(e.coast_s)),
            "revolutions": out.n("elec.revs", e.revolutions),
            "min_perigee_altitude_km": out.n("elec.min_rp", (e.min_perigee_radius - EARTH_RADIUS) / 1000.0),
            "thrusters_operating_min": e.thrusters_min,
            "thrusters_operating_max": e.thrusters_max,
            "max_acceleration_m_s2": out.n("elec.max_acc", e.max_acceleration),
            "final_elements": {
                "semi_major_axis_km": out.n("elec.a", xe.a() / 1000.0),
                "eccentricity": out.n("elec.e", xe.e()),
                "inclination_deg": out.n("elec.i", xe.i().to_degrees()),
            },
        },
        "arrival": arrival,
    })
}

fn history_json(ctx: &Context, tr: &Transfer, out: &Out) -> Value {
    struct Row {
        day: f64,
        phase: &'static str,
        mass: f64,
        x: Classical,
        thrust: f64,
        thrusters: u32,
    }
    let mut rows = vec![Row { day: 0.0, phase: "chemical", mass: ctx.m0, x: ctx.initial, thrust: 0.0, thrusters: 0 }];
    let mut before = ctx.initial;
    for b in &tr.chem.burns {
        let ra = before.a * (1.0 + before.e);
        let after = Classical {
            a: 0.5 * (ra + b.perigee_after),
            e: (ra - b.perigee_after) / (ra + b.perigee_after),
            i: b.inclination_after,
            ..before
        };
        rows.push(Row { day: b.t_s / DAY, phase: "chemical", mass: b.m_before, x: before, thrust: 0.0, thrusters: 0 });
        rows.push(Row { day: b.t_s / DAY, phase: "chemical", mass: b.m_after, x: after, thrust: 0.0, thrusters: 0 });
        before = after;
    }
    let samples = &tr.elec.samples;
    let stride = samples.len().div_ceil(1500).max(1);
    for (j, s) in samples.iter().enumerate() {
        if j % stride == 0 || j + 1 == samples.len() {
            let x = &s.x;
            let lon_peri = x.lon_perigee();
            let raan = x.raan();
            rows.push(Row {
                day: s.t_s / DAY,
                phase: "electric",
                mass: s.mass,
                x: Classical { a: x.a(), e: x.e(), i: x.i(), raan, argp: lon_peri - raan },
                thrust: s.thrust_fraction,
                thrusters: s.thrusters,
            });
        }
    }
    let col = |name: &str, f: &dyn Fn(&Row) -> f64| out.column(name, &rows.iter().map(f).collect::<Vec<_>>());
    json!({
        "day": col("history.day", &|r| r.day),
        "phase": rows.iter().map(|r| r.phase).collect::<Vec<_>>(),
        "mass_kg": col("history.mass", &|r| r.mass),
        "semi_major_axis_km": col("history.a", &|r| r.x.a / 1000.0),
        "eccentricity": col("history.e", &|r| r.x.e),
        "inclination_deg": col("history.i", &|r| r.x.i.to_degrees()),
        "perigee_altitude_km": col("history.rp", &|r| (r.x.a * (1.0 - r.x.e) - EARTH_RADIUS) / 1000.0),
        "apogee_altitude_km": col("history.ra", &|r| (r.x.a * (1.0 + r.x.e) - EARTH_RADIUS) / 1000.0),
        "thrust_fraction": col("history.thrust", &|r| r.thrust),
        "thrusters_operating": rows.iter().map(|r| r.thrusters).collect::<Vec<_>>(),
    })
}

fn blocked_label(b: Blocked) -> &'static str {
    match b {
        Blocked::TransferShort => "transfer_short",
        Blocked::RelocationPropellant => "relocation_propellant",
        Blocked::RelocationPower => "relocation_power",
        Blocked::EarlierHandover => "earlier_handover",
    }
}

fn blocked_reason(b: Blocked, e: &service::Event) -> String {
    match b {
        Blocked::TransferShort => "The vehicle as loaded does not reach GEO with this propellant, so no handover is flown.".to_string(),
        Blocked::RelocationPropellant => format!(
            "The relocation to this slot needs {:.2} kg of electric propellant and {:.2} kg is left, so it is not flown and the order stops here.",
            e.drift.map_or(f64::NAN, |h| h.propellant_kg),
            e.electric_left_kg
        ),
        Blocked::RelocationPower => "No electric thruster can run when the relocation to this slot should start, so it is not flown and the order stops here.".to_string(),
        Blocked::EarlierHandover => "An earlier handover in this order cannot be flown, so this one is not flown either.".to_string(),
    }
}

/// Names of the checked states after the computed one, in [`Decision::states`] order.
const CHECKED_STATES: [&str; 3] = ["refined", "pessimistic", "optimistic"];

/// Why the order or one of its events differs in the first checked state where it does.
fn differing_state(j: &Judged, differs: impl Fn(Option<&service::Plan>) -> bool, event: Option<usize>, terms: &Terms) -> Option<String> {
    let (k, state) = j.others.iter().enumerate().find(|(_, p)| differs(p.as_ref()))?;
    let name = CHECKED_STATES.get(k).copied().unwrap_or("checked");
    Some(match state {
        None => format!("in the {name} state the transfer does not arrive"),
        Some(p) => {
            let blocked = match event {
                Some(e) => p.events.get(e).and_then(|ev| ev.blocked.map(|b| (b, ev.customer))),
                None => p.events.iter().find_map(|ev| ev.blocked.map(|b| (b, ev.customer))),
            };
            match blocked {
                Some((b, c)) => {
                    format!("in the {name} state the handover to {} is not flown ({})", terms.customers[c].id, blocked_label(b))
                }
                None if !p.achievable() => format!("in the {name} state the reserve is not kept ({:.2} kg short)", -p.reserve_margin()),
                None => format!("in the {name} state the outcome differs"),
            }
        }
    })
}

/// One evaluated order. `shift` is how much later the pessimistic state and how much earlier
/// the optimistic state arrive than the computed one, days.
fn plan_json(terms: &Terms, j: &Judged, shift: (f64, f64), unit: &str, out: &Out) -> Value {
    let plan = &j.plan;
    let ids = |order: &[usize]| order.iter().map(|&k| terms.customers[k].id.clone()).collect::<Vec<_>>();
    let events: Vec<Value> = plan
        .events
        .iter()
        .enumerate()
        .map(|(k, ev)| {
            let c = &terms.customers[ev.customer];
            let drift = ev.drift.map_or(Value::Null, |h| {
                json!({
                    "from_longitude_deg": out.n("drift.from", h.from_deg),
                    "to_longitude_deg": out.n("drift.to", h.to_deg),
                    "angle_deg": out.n("drift.angle", crate::drift::separation_deg(h.from_deg, h.to_deg)),
                    "duration_days": out.n("drift.duration", h.relocation.duration_s / DAY),
                    "delta_v_m_s": out.n("drift.dv", h.relocation.dv),
                    "propellant_kg": out.n("drift.prop", h.propellant_kg),
                })
            });
            let fee = j.fees[k];
            let flown_on_time = |p: Option<&service::Plan>| p.map(|p| (p.events[k].blocked.is_none(), p.events[k].deadline_met));
            let reason = match (ev.blocked, j.deadline_met[k], fee) {
                (Some(b), _, _) => Some(blocked_reason(b, ev)),
                (None, None, _) => Some(match differing_state(j, |p| flown_on_time(p).is_none_or(|(flown, _)| !flown), Some(k), terms) {
                    Some(cause) => format!("Flown as computed, but {cause}, so whether this handover is flown on time is withheld."),
                    None => format!(
                        "The handover is {:.2} days {} the deadline as computed, but the arrival may be up to {:.2} days later or {:.3} days earlier (model-error allowance and numerical band), so whether the deadline holds is withheld.",
                        ev.handover_day.map_or(f64::NAN, |d| (c.deadline_day - d).abs()),
                        if ev.handover_day.is_some_and(|d| d <= c.deadline_day) { "before" } else { "after" },
                        shift.0,
                        shift.1
                    ),
                }),
                (None, Some(_), FeeStatus::Withheld) => Some(format!(
                    "Whether this order is achievable differs between the checked states ({}), so the fee is withheld.",
                    differing_state(j, |p| p.is_none_or(|p| p.achievable() != plan.achievable()), None, terms).unwrap_or_default()
                )),
                (None, Some(true), FeeStatus::Forfeited) => {
                    Some("Flown on time, but the order is not achievable (see the plan reason), so no fee in it is counted.".to_string())
                }
                _ => None,
            };
            json!({
                "customer": c.id,
                "flown": ev.blocked.is_none(),
                "blocked": ev.blocked.map(blocked_label),
                "slot_arrival_day": out.opt("event.slot", ev.slot_day),
                "handover_day": out.opt("event.handover", ev.handover_day),
                "deadline_day": out.n("event.deadline", c.deadline_day),
                "deadline_rule": c.rule.label(),
                "deadline_margin_days": out.opt("event.margin", ev.handover_day.map(|d| c.deadline_day - d)),
                "deadline_met": j.deadline_met[k],
                "fee": out.n("event.fee", c.fee),
                "fee_status": fee.label(),
                "fee_earned": out.n("event.fee_earned", if fee == FeeStatus::Earned { c.fee } else { 0.0 }),
                "cargo_mass_kg": out.n("event.cargo", c.cargo_kg),
                "mass_before_kg": out.n("event.m0", ev.mass_before),
                "mass_after_kg": out.n("event.m1", ev.mass_after),
                "drift": drift,
                "reason": reason,
            })
        })
        .collect();
    let earned = j.fees_with(terms, FeeStatus::Earned);
    let reason = match j.achievable {
        None => Some(format!(
            "Whether this order can be flown with its reserve differs between the checked states ({}); it is not recommended and its fees are withheld or forfeited.",
            differing_state(j, |p| p.is_none_or(|p| p.achievable() != plan.achievable()), None, terms).unwrap_or_default()
        )),
        Some(true) => None,
        Some(false) => Some(match plan.events.iter().find(|e| e.blocked.is_some()) {
            Some(e) => format!(
                "Not achievable: the handover to {} cannot be flown ({}). No fee is counted.",
                terms.customers[e.customer].id,
                e.blocked.map_or("", blocked_label)
            ),
            None => format!(
                "Not achievable: the reserve needs {:.2} kg of {} propellant after the last handover and {:.2} kg is left. No fee is counted.",
                plan.reserve_required,
                terms.reserve_propulsion.label(),
                plan.reserve_available
            ),
        }),
    };
    json!({
        "order": ids(&plan.order),
        "achievable": j.achievable,
        "reason": reason,
        "events": events,
        "reserve": {
            "propulsion": terms.reserve_propulsion.label(),
            "delta_v_m_s": out.n("reserve.dv", terms.reserve_dv),
            "required_propellant_kg": out.n("reserve.required", plan.reserve_required),
            "available_propellant_kg": out.n("reserve.available", plan.reserve_available),
            "margin_kg": out.n("reserve.margin", plan.reserve_margin()),
            "met": plan.reserve_margin() >= 0.0,
        },
        "relocation_propellant_sufficient": plan.relocation_propellant_ok,
        "money": {
            "unit": unit,
            "fees_earned": out.n("money.earned", earned),
            "fees_forfeited": out.n("money.forfeited", j.fees_with(terms, FeeStatus::Forfeited)),
            "fees_withheld": out.n("money.withheld", j.fees_with(terms, FeeStatus::Withheld)),
            "costs": out.n("money.costs", plan.costs),
            "balance": out.n("money.balance", j.balance(terms)),
            "break_even_gap": out.n("money.gap", (plan.costs - earned).max(0.0)),
        },
        "last_handover_day": out.opt("plan.last", plan.last_handover_day),
        "all_deadlines_met": j.all_deadlines_met(),
    })
}

fn service_json(ctx: &Context, d: &Decision, out: &Out) -> Value {
    let Some(sv) = &ctx.sc.service else {
        return Value::Null;
    };
    let sp = &ctx.sc.spacecraft;
    let o = d.nominal();
    let ids = |order: &[usize]| order.iter().map(|&j| sv.customers[j].id.clone()).collect::<Vec<_>>();
    let not_evaluated = |reason: String| {
        json!({
            "status": "not_evaluated",
            "reason": reason,
            "order": ids(&sv.order),
            "plan": Value::Null,
            "orders_evaluated": [],
            "best_order": Value::Null,
            "given_order_is_best": Value::Null,
        })
    };
    let Some(nominal) = ctx.vehicle(o) else {
        return not_evaluated("The transfer has no arrival, so no handover can be scheduled.".into());
    };
    if o.chem > sp.chemical_loaded_kg || o.elec > sp.electric_loaded_kg {
        return not_evaluated(format!(
            "The vehicle as loaded cannot reach GEO: the transfer needs {:.1} kg of chemical and {:.1} kg of electric propellant against {:.1} kg and {:.1} kg loaded, so no handover is flown and no fee is earned.",
            o.chem, o.elec, sp.chemical_loaded_kg, sp.electric_loaded_kg
        ));
    }
    let terms = Terms {
        station_acquisition_days: sv.station_acquisition_days,
        max_drift_rate: sv.max_drift_rate_deg_per_day.to_radians() / DAY,
        reserve_dv: sv.reserve_dv_m_s,
        reserve_propulsion: sv.reserve_propulsion,
        customers: sv.customers.clone(),
        mission_cost: sv.mission_cost,
        operations_cost_per_day: sv.operations_cost_per_day,
    };
    // The refined, pessimistic and optimistic states fly the same orders; a state without
    // arrival flies none.
    let others: Vec<Option<Vehicle>> = d.states[1..].iter().map(|s| ctx.vehicle(s)).collect();
    let all = ctx.sc.study.as_ref().is_some_and(|s| s.evaluate_all_orders);
    let orders = if all { service::permutations(terms.customers.len()) } else { vec![sv.order.clone()] };
    let judged: Vec<Judged> = orders.iter().map(|order| Judged::new(&terms, order, &nominal, &others)).collect();
    let given = Judged::new(&terms, &sv.order, &nominal, &others);
    let best = service::best(&terms, &judged).map(|j| judged[j].plan.order.clone());
    let shift = (d.pessimistic_shift().0, d.band.map_or(0.0, |b| b.days));
    json!({
        "status": "evaluated",
        "reason": if best.is_none() { Value::String("No evaluated order is achievable in every checked state, so none is recommended.".into()) } else { Value::Null },
        "order": ids(&sv.order),
        "plan": plan_json(&terms, &given, shift, &sv.money_unit, out),
        "orders_evaluated": judged.iter().map(|p| plan_json(&terms, p, shift, &sv.money_unit, out)).collect::<Vec<_>>(),
        "best_order": best.as_ref().map_or(Value::Null, |b| json!(ids(b))),
        "given_order_is_best": best.as_ref().map(|b| *b == sv.order),
    })
}

fn frontier_json(ctx: &Context, out: &Out) -> Value {
    let Some(study) = &ctx.sc.study else {
        return Value::Null;
    };
    let solver = &ctx.sc.solver;
    let points: Vec<Value> = study
        .chemical_fraction_points
        .iter()
        .map(|&s| {
            let plan = ctx.fraction_plan(s);
            let mut point = serde_json::Map::new();
            point.insert("chemical_fraction".into(), out.n("frontier.s", s));
            point.insert("target_perigee_altitude_km".into(), out.n("frontier.rp", (plan.target_perigee_radius - EARTH_RADIUS) / 1000.0));
            point.insert("target_inclination_deg".into(), out.n("frontier.i", plan.target_inclination.to_degrees()));
            point.insert("burns".into(), json!(plan.burns));
            let refused = |checks: &[Check]| {
                let failed: Vec<String> = checks
                    .iter()
                    .filter(|c| !c.inside())
                    .map(|c| {
                        format!(
                            "{} = {:.6} outside the tested envelope ({} {}). {}",
                            c.id,
                            c.value,
                            if c.at_most { "<=" } else { ">=" },
                            c.limit,
                            c.note
                        )
                    })
                    .collect();
                (!failed.is_empty()).then(|| failed.join(" "))
            };
            let mut status: &str = "unsupported";
            let mut reason = refused(&ctx.plan_checks(&plan));
            let mut computed = None;
            if reason.is_none() {
                let tr = ctx.transfer(&plan, solver.step_days, solver.nodes_per_orbit);
                reason = refused(&tr.checks());
                if reason.is_none() {
                    let fine = ctx.transfer(&plan, 0.5 * solver.step_days, 2 * solver.nodes_per_orbit);
                    let d = ctx.decision(&tr, &fine);
                    if tr.converged() {
                        status = "computed";
                        let unsettled = d.unsettled_reasons(ctx);
                        if !unsettled.is_empty() {
                            reason = Some(format!("Withheld where not settled: {}", unsettled.join(" ")));
                        }
                    } else {
                        status = tr.elec.status.label();
                        reason = Some(no_arrival_reason(&tr.elec));
                    }
                    computed = Some((tr, d));
                }
            }
            point.insert("status".into(), json!(status));
            point.insert("reason".into(), reason.map_or(Value::Null, Value::String));
            let shown = computed.as_ref().filter(|(tr, _)| tr.converged());
            let num = |name: &str, f: &dyn Fn(&Transfer, &Decision) -> f64| out.opt(name, shown.map(|(tr, d)| f(tr, d)));
            point.insert("chemical_delta_v_m_s".into(), num("frontier.cdv", &|tr, _| tr.chem.dv));
            point.insert(
                "electric_delta_v_m_s".into(),
                num("frontier.edv", &|tr, _| delta_v(Kg(tr.elec.m_start), Kg(tr.elec.m_end), Seconds(ctx.sc.electric.isp_s)).0),
            );
            point.insert("chemical_propellant_kg".into(), num("frontier.cp", &|_, d| d.nominal().chem));
            point.insert("electric_propellant_kg".into(), num("frontier.ep", &|_, d| d.nominal().elec));
            point.insert("inclination_after_burns_deg".into(), num("frontier.ia", &|tr, _| tr.chem.orbit_end.i.to_degrees()));
            point.insert("arrival_day".into(), num("frontier.day", &|_, d| d.nominal().day.unwrap_or(f64::NAN)));
            point.insert("arrival_mass_kg".into(), num("frontier.mass", &|_, d| d.nominal().mass.unwrap_or(f64::NAN)));
            let flag = |f: &dyn Fn(&Decision) -> Option<bool>| shown.and_then(|(_, d)| f(d)).map_or(Value::Null, Value::Bool);
            point.insert("within_loads".into(), flag(&|d| service::agreed(d.met.iter().map(|m| m[2] && m[3]))));
            point.insert("meets_mass".into(), flag(&|d| d.settled_met(0)));
            point.insert("meets_deadline".into(), flag(&|d| d.settled_met(1)));
            point.insert("meets_both".into(), flag(&|d| service::agreed((0..d.met.len()).map(|k| d.all_met(k)))));
            point.insert("settled".into(), shown.map_or(Value::Null, |(_, d)| Value::Bool((0..REQUIREMENT_COUNT).all(|j| d.settled(j)))));
            Value::Object(point)
        })
        .collect();
    Value::Array(points)
}

fn assumptions(sc: &Scenario) -> Vec<String> {
    let mut a = vec![
        "Day 0 is separation at perigee of the initial orbit at the stated epoch.".to_string(),
        "Gravity is two-body plus, when enabled, the secular J2 drift of node and perigee; drag, lunar and solar gravity and solar pressure are not modelled.".to_string(),
        "Chemical burns are impulsive at apogee and split equally along the straight segment in the apogee's horizontal velocity plane; each changes the speed and turns the velocity about the radius vector by the planned angle. The plane reached is computed from the apogee's position: off the line of nodes it is less inclined than planned only down to the apogee latitude, and the electric phase removes the rest. Finite-burn arcs are checked against the envelope, not corrected.".to_string(),
        "J2 drift during the chemical phase is neglected.".to_string(),
        "The electric phase uses the Gauss equations averaged over each revolution with Q-law steering on semi-major axis, eccentricity and inclination; node and perigee are free.".to_string(),
        "Electric thrust and specific impulse are constant at the stated operating point. Array output is P(t) = P_sep x (R_sep / R(t))^2 x (1 - loss x t / 365.25 d): the inverse square of the Earth-Sun distance relative to separation (low-precision Sun formulas) times a loss linear in time. The thrusters operating are the whole number that output supports after the bus load; the duty cycle scales thrust and flow uniformly.".to_string(),
        "Arrival is the first instant all three GEO tolerances hold; phasing to the first slot is folded into the station acquisition time.".to_string(),
        "Every decision is judged as computed, under the refined integration (half the step, twice the nodes), at the pessimistic edge (model-error allowance plus twice the refinement change) and at the optimistic edge of that numerical band; it is claimed only when all four agree, and is otherwise reported as open or withheld.".to_string(),
    ];
    if sc.solver.earth_shadow {
        a.push("No electric thrust inside the cylindrical Earth umbra; the penumbra is treated as sunlit.".to_string());
    } else {
        a.push("Earth shadow is disabled: electric thrust is available on the whole orbit.".to_string());
    }
    if !sc.solver.j2 {
        a.push("J2 is disabled.".to_string());
    }
    if sc.solver.sun_moon {
        a[1] = "Gravity is two-body plus, when enabled, the secular J2 drift of node and perigee, and the pull of the Sun and the Moon averaged over each revolution; drag and solar pressure are not modelled.".to_string();
        a[3] = "J2 drift and the pull of the Sun and the Moon are neglected during the chemical phase.".to_string();
    }
    if sc.service.is_some() {
        a.push("Relocations between slots use tangential electric thrust (double-integrator drift model); station acquisition uses no modelled propellant.".to_string());
        a.push("A handover is flown only if the vehicle as loaded arrived and each relocation before it had electric propellant and power; the order stops at the first one that cannot be flown (orders that skip a customer are not evaluated).".to_string());
        a.push("A fee is paid in full when its hard deadline holds and not at all otherwise, and is counted only in an order that flies every handover and keeps the reserve; costs are the fixed cost plus the daily cost to the last handover. Only orders achievable in every checked state are recommended.".to_string());
    }
    a
}

fn limits() -> Vec<String> {
    [
        "The electric time assumes Q-law feedback. The Pan example exceeds the electric acceleration limit and gives no correction for this transfer.",
        "No hardware qualification is implied: thruster throughput, cycling, radiation dose through the belts and thermal limits are not checked.",
        "Array degradation is a stated linear rate, not a radiation model; the array is assumed Sun-pointed with no eclipse transient.",
        "Station keeping beyond the stated reserve, collision avoidance and launcher injection dispersions are not modelled.",
        "Numerically checked against direct integration, closed forms and published results in sampled development comparisons. No flight validation. The model-error allowance is the largest residual of sampled cases with margin, not a proven bound.",
        "These are conceptual-design estimates; each result reports its own numerical resolution check.",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect()
}

/// Result document for invalid input.
pub fn invalid(errors: &[FieldError]) -> Value {
    json!({
        "schema": RESULT_SCHEMA,
        "status": "invalid",
        "errors": errors.iter().map(|e| json!({"code": e.code, "path": e.path, "message": e.message})).collect::<Vec<_>>(),
    })
}

/// Result document for an internal fault (a bug, never an answer).
pub fn internal_error(faults: &[String]) -> Value {
    json!({
        "schema": RESULT_SCHEMA,
        "status": "error",
        "errors": faults.iter().map(|f| json!({"code": "internal_fault", "path": "$", "message": format!("non-finite result value: {f}")})).collect::<Vec<_>>(),
    })
}
