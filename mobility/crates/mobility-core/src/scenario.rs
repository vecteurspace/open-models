//! Strict scenario reader: every key required, except `force_model.sun_moon`, which counts as false
//! when it is absent. Unknown keys refused, types and physical ranges checked, all problems reported
//! at once with their JSON path.

use crate::service::{Customer, DeadlineRule, Propulsion};
use crate::sun::Epoch;
use serde_json::{Map, Value};

/// Input schema identifier.
pub const SCHEMA: &str = "vecteur.mobility.scenario/1";

/// One input problem.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldError {
    /// Stable problem code: `invalid_json`, `wrong_type`, `missing_key`, `unknown_key`,
    /// `out_of_range`, `unsupported_value`, `bad_format`, `duplicate` or `inconsistent`.
    pub code: &'static str,
    /// JSON path, e.g. `electric_propulsion.duty_cycle`.
    pub path: String,
    /// What is wrong.
    pub message: String,
}

/// Case identity, echoed in results.
#[derive(Debug, Clone, PartialEq)]
pub struct Case {
    /// Identifier.
    pub id: String,
    /// Title.
    pub title: String,
    /// Provenance label.
    pub origin: String,
}

/// Masses at separation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spacecraft {
    /// Wet mass, kg.
    pub separated_mass_kg: f64,
    /// Chemical propellant loaded, kg.
    pub chemical_loaded_kg: f64,
    /// Electric propellant loaded, kg.
    pub electric_loaded_kg: f64,
}

/// Orbit at separation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InitialOrbit {
    /// Perigee altitude, km.
    pub perigee_altitude_km: f64,
    /// Apogee altitude, km.
    pub apogee_altitude_km: f64,
    /// Inclination, deg.
    pub inclination_deg: f64,
    /// Node, deg.
    pub raan_deg: f64,
    /// Argument of perigee, deg.
    pub argument_of_perigee_deg: f64,
}

/// Chemical engine and plan.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Chemical {
    /// Thrust, N.
    pub thrust_n: f64,
    /// Specific impulse, s.
    pub isp_s: f64,
    /// Perigee altitude after the burns, km.
    pub target_perigee_altitude_km: f64,
    /// Inclination after the burns, deg.
    pub target_inclination_deg: f64,
    /// Number of burns.
    pub burns: u32,
    /// Revolutions coasted after the first apogee.
    pub revolutions_before_first_burn: u32,
    /// Revolutions between burns.
    pub revolutions_between_burns: u32,
}

/// Electric propulsion and power.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Electric {
    /// Thrusters installed.
    pub thrusters_installed: u32,
    /// Thrust per thruster, mN.
    pub thrust_per_thruster_mn: f64,
    /// Specific impulse, s.
    pub isp_s: f64,
    /// Input power per thruster, W.
    pub input_power_per_thruster_w: f64,
    /// Array power at separation, W.
    pub array_power_bol_w: f64,
    /// Bus load, W.
    pub bus_power_w: f64,
    /// Array loss fraction per year.
    pub array_power_loss_per_year: f64,
    /// Duty cycle.
    pub duty_cycle: f64,
    /// Delay before the first electric firing, days.
    pub start_delay_days: f64,
    /// Q-law weight on semi-major axis.
    pub weight_a: f64,
    /// Q-law weight on eccentricity.
    pub weight_e: f64,
    /// Q-law weight on inclination.
    pub weight_i: f64,
    /// Coasting threshold on relative effectivity.
    pub coast_effectivity_threshold: f64,
}

/// Arrival test, models and numerics.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Solver {
    /// Semi-major axis tolerance, km.
    pub tol_a_km: f64,
    /// Eccentricity tolerance.
    pub tol_e: f64,
    /// Inclination tolerance, deg.
    pub tol_i_deg: f64,
    /// Stop day.
    pub max_transfer_days: f64,
    /// Secular J2.
    pub j2: bool,
    /// Pull of the Sun and the Moon. Off when the scenario does not name it.
    pub sun_moon: bool,
    /// Cylindrical shadow.
    pub earth_shadow: bool,
    /// Step, days.
    pub step_days: f64,
    /// Averaging nodes per revolution.
    pub nodes_per_orbit: u32,
}

/// The transfer question.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Requirements {
    /// Minimum arrival mass, kg.
    pub min_arrival_mass_kg: f64,
    /// Arrival deadline, day.
    pub arrival_deadline_day: f64,
    /// Comparison.
    pub rule: DeadlineRule,
}

/// Handover service.
#[derive(Debug, Clone, PartialEq)]
pub struct Service {
    /// Arrival to first slot, days.
    pub station_acquisition_days: f64,
    /// Drift-rate cap, deg/day.
    pub max_drift_rate_deg_per_day: f64,
    /// Reserve velocity change, m/s.
    pub reserve_dv_m_s: f64,
    /// Reserve propellant.
    pub reserve_propulsion: Propulsion,
    /// Customers in input order.
    pub customers: Vec<Customer>,
    /// Contracted order as indices into `customers`.
    pub order: Vec<usize>,
    /// Money label.
    pub money_unit: String,
    /// Fixed cost.
    pub mission_cost: f64,
    /// Cost per day.
    pub operations_cost_per_day: f64,
}

/// Optional studies.
#[derive(Debug, Clone, PartialEq)]
pub struct Study {
    /// Chemical fractions of the frontier sweep.
    pub chemical_fraction_points: Vec<f64>,
    /// Evaluate every handover order.
    pub evaluate_all_orders: bool,
}

/// A fully checked scenario.
#[derive(Debug, Clone, PartialEq)]
pub struct Scenario {
    /// Identity.
    pub case: Case,
    /// Epoch text as given.
    pub epoch_text: String,
    /// Parsed epoch.
    pub epoch: Epoch,
    /// Masses.
    pub spacecraft: Spacecraft,
    /// Initial orbit.
    pub initial_orbit: InitialOrbit,
    /// Chemical engine and plan.
    pub chemical: Chemical,
    /// Electric propulsion, power and steering.
    pub electric: Electric,
    /// Arrival test, models, numerics.
    pub solver: Solver,
    /// Transfer question.
    pub requirements: Requirements,
    /// Service, if any.
    pub service: Option<Service>,
    /// Studies, if any.
    pub study: Option<Study>,
}

#[derive(Clone, Copy)]
struct Range {
    lo: f64,
    lo_open: bool,
    hi: f64,
    hi_open: bool,
}

impl Range {
    const fn closed(lo: f64, hi: f64) -> Self {
        Self { lo, lo_open: false, hi, hi_open: false }
    }
    const fn left_open(lo: f64, hi: f64) -> Self {
        Self { lo, lo_open: true, hi, hi_open: false }
    }
    const fn right_open(lo: f64, hi: f64) -> Self {
        Self { lo, lo_open: false, hi, hi_open: true }
    }
    const fn at_least(lo: f64) -> Self {
        Self { lo, lo_open: false, hi: f64::INFINITY, hi_open: true }
    }
    const fn positive() -> Self {
        Self { lo: 0.0, lo_open: true, hi: f64::INFINITY, hi_open: true }
    }
    fn contains(&self, x: f64) -> bool {
        let above = if self.lo_open { x > self.lo } else { x >= self.lo };
        let below = if self.hi_open { x < self.hi } else { x <= self.hi };
        above && below
    }
    fn describe(&self) -> String {
        let hi = if self.hi.is_infinite() { "inf".to_string() } else { self.hi.to_string() };
        format!("{}{}, {}{}", if self.lo_open { '(' } else { '[' }, self.lo, hi, if self.hi_open { ')' } else { ']' })
    }
}

struct Reader {
    errors: Vec<FieldError>,
}

fn join(path: &str, key: &str) -> String {
    if path.is_empty() {
        key.to_string()
    } else {
        format!("{path}.{key}")
    }
}

impl Reader {
    fn err(&mut self, code: &'static str, path: impl Into<String>, message: impl Into<String>) {
        self.errors.push(FieldError { code, path: path.into(), message: message.into() });
    }

    /// The object at `path` with exactly `keys`; missing and unknown keys are reported.
    fn object<'v>(&mut self, v: &'v Value, path: &str, keys: &[&str]) -> Option<&'v Map<String, Value>> {
        self.object_with(v, path, keys, &[])
    }

    /// An object that may also hold the `optional` keys.
    fn object_with<'v>(&mut self, v: &'v Value, path: &str, keys: &[&str], optional: &[&str]) -> Option<&'v Map<String, Value>> {
        let Some(map) = v.as_object() else {
            self.err("wrong_type", if path.is_empty() { "$" } else { path }, "expected an object");
            return None;
        };
        for key in keys {
            if !map.contains_key(*key) {
                self.err("missing_key", join(path, key), "missing (this key is required and has no default)");
            }
        }
        for key in map.keys() {
            if !keys.contains(&key.as_str()) && !optional.contains(&key.as_str()) {
                self.err("unknown_key", join(path, key), "unknown key");
            }
        }
        Some(map)
    }

    fn num(&mut self, o: &Map<String, Value>, path: &str, key: &str, range: Range, unit: &str) -> Option<f64> {
        let v = o.get(key)?;
        let p = join(path, key);
        let Some(x) = v.as_f64().filter(|_| v.is_number()) else {
            self.err("wrong_type", p, format!("expected a number, got {}", kind(v)));
            return None;
        };
        if !range.contains(x) {
            self.err("out_of_range", p, format!("{x} is outside {} {unit}", range.describe()));
            return None;
        }
        Some(x)
    }

    fn int(&mut self, o: &Map<String, Value>, path: &str, key: &str, lo: u32, hi: u32) -> Option<u32> {
        let v = o.get(key)?;
        let p = join(path, key);
        let Some(x) = v.as_u64() else {
            self.err("wrong_type", p, format!("expected a non-negative integer, got {}", kind(v)));
            return None;
        };
        match u32::try_from(x) {
            Ok(n) if (lo..=hi).contains(&n) => Some(n),
            _ => {
                self.err("out_of_range", p, format!("{x} is outside [{lo}, {hi}]"));
                None
            }
        }
    }

    fn text(&mut self, o: &Map<String, Value>, path: &str, key: &str, max_chars: usize) -> Option<String> {
        let v = o.get(key)?;
        let p = join(path, key);
        match v.as_str() {
            Some(s) if !s.trim().is_empty() && s.chars().count() <= max_chars => Some(s.to_string()),
            Some(_) => {
                self.err("out_of_range", p, format!("expected 1 to {max_chars} characters"));
                None
            }
            None => {
                self.err("wrong_type", p, format!("expected a string, got {}", kind(v)));
                None
            }
        }
    }

    fn flag(&mut self, o: &Map<String, Value>, path: &str, key: &str) -> Option<bool> {
        let v = o.get(key)?;
        let b = v.as_bool();
        if b.is_none() {
            self.err("wrong_type", join(path, key), format!("expected true or false, got {}", kind(v)));
        }
        b
    }

    fn choice(&mut self, o: &Map<String, Value>, path: &str, key: &str, options: &[&str]) -> Option<usize> {
        let v = o.get(key)?;
        let found = v.as_str().and_then(|s| options.iter().position(|opt| *opt == s));
        if found.is_none() {
            self.err("unsupported_value", join(path, key), format!("unsupported value {v}; supported: {}", options.join(", ")));
        }
        found
    }

    fn rule(&mut self, o: &Map<String, Value>, path: &str, key: &str) -> Option<DeadlineRule> {
        self.choice(o, path, key, &["strictly_before", "on_or_before"]).map(|j| {
            if j == 0 {
                DeadlineRule::StrictlyBefore
            } else {
                DeadlineRule::OnOrBefore
            }
        })
    }
}

fn kind(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "a boolean",
        Value::Number(_) => "a number",
        Value::String(_) => "a string",
        Value::Array(_) => "an array",
        Value::Object(_) => "an object",
    }
}

const TOP: &[&str] = &[
    "schema",
    "case",
    "epoch_utc",
    "spacecraft",
    "initial_orbit",
    "chemical_engine",
    "chemical_phase",
    "electric_propulsion",
    "electric_steering",
    "arrival",
    "force_model",
    "numerics",
    "requirements",
    "service",
    "study",
];

/// Read and check a scenario. Returns every problem found when it is not valid.
pub fn read(root: &Value) -> Result<Scenario, Vec<FieldError>> {
    let mut r = Reader { errors: Vec::new() };
    let Some(top) = r.object(root, "", TOP) else {
        return Err(r.errors);
    };
    match top.get("schema") {
        Some(Value::String(s)) if s == SCHEMA => {}
        Some(v) => r.err("unsupported_value", "schema", format!("expected {SCHEMA:?}, got {v}")),
        None => {}
    }
    let case = top
        .get("case")
        .and_then(|v| r.object(v, "case", &["id", "title", "origin"]))
        .map(|o| (r.text(o, "case", "id", 200), r.text(o, "case", "title", 200), r.text(o, "case", "origin", 200)));
    let epoch = top.get("epoch_utc").and_then(|v| match v.as_str().map(Epoch::parse) {
        Some(Ok(e)) if (2000..=2099).contains(&e.year) => Some((v.as_str().unwrap_or_default().to_string(), e)),
        Some(Ok(_)) => {
            r.err("out_of_range", "epoch_utc", "year must be within 2000-2099");
            None
        }
        Some(Err(m)) => {
            r.err("bad_format", "epoch_utc", m);
            None
        }
        None => {
            r.err("wrong_type", "epoch_utc", format!("expected a string, got {}", kind(v)));
            None
        }
    });
    let spacecraft = read_spacecraft(&mut r, top);
    let initial = read_initial_orbit(&mut r, top);
    let chemical = read_chemical(&mut r, top);
    let electric = read_electric(&mut r, top);
    let solver = read_solver(&mut r, top);
    let requirements = read_requirements(&mut r, top);
    let service = match top.get("service") {
        Some(Value::Null) => Some(None),
        Some(v) => read_service(&mut r, v).map(Some),
        None => None,
    };
    let study = match top.get("study") {
        Some(Value::Null) => Some(None),
        Some(v) => read_study(&mut r, v).map(Some),
        None => None,
    };

    // Cross-field checks need the parts that parsed.
    if let Some(sc) = spacecraft {
        if sc.chemical_loaded_kg + sc.electric_loaded_kg >= sc.separated_mass_kg {
            r.err("inconsistent", "spacecraft", "propellant loads must leave a positive non-propellant mass");
        }
        if let Some(Some(sv)) = &service {
            let cargo: f64 = sv.customers.iter().map(|c| c.cargo_kg).sum();
            if cargo >= sc.separated_mass_kg - sc.chemical_loaded_kg - sc.electric_loaded_kg {
                r.err("inconsistent", "service.customers", "total cargo must be less than the non-propellant mass");
            }
        }
    }
    if let Some(o) = initial {
        if o.apogee_altitude_km < o.perigee_altitude_km {
            r.err("inconsistent", "initial_orbit.apogee_altitude_km", "must be at least the perigee altitude");
        }
        if let Some(c) = chemical {
            if c.target_perigee_altitude_km < o.perigee_altitude_km || c.target_perigee_altitude_km > o.apogee_altitude_km {
                r.err(
                    "inconsistent",
                    "chemical_phase.target_perigee_altitude_km",
                    "must lie between the initial perigee and apogee altitudes (apogee burns only)",
                );
            }
            if c.target_inclination_deg > o.inclination_deg {
                r.err("inconsistent", "chemical_phase.target_inclination_deg", "must not exceed the initial inclination");
            }
            let unchanged = c.target_perigee_altitude_km.total_cmp(&o.perigee_altitude_km).is_eq()
                && c.target_inclination_deg.total_cmp(&o.inclination_deg).is_eq();
            if c.burns == 0 && !unchanged {
                r.err("inconsistent", "chemical_phase.burns", "is 0 but the targets differ from the initial orbit");
            }
            if c.burns > 0 && unchanged {
                r.err("inconsistent", "chemical_phase.burns", "is positive but the targets equal the initial orbit (no velocity change)");
            }
        }
    }
    if let Some(e) = electric {
        if e.bus_power_w >= e.array_power_bol_w {
            r.err("inconsistent", "electric_propulsion.bus_power_w", "must be below the array power at separation");
        }
    }

    if !r.errors.is_empty() {
        return Err(r.errors);
    }
    match (case, epoch, spacecraft, initial, chemical, electric, solver, requirements, service, study) {
        (
            Some((Some(id), Some(title), Some(origin))),
            Some((epoch_text, epoch)),
            Some(spacecraft),
            Some(initial_orbit),
            Some(chemical),
            Some(electric),
            Some(solver),
            Some(requirements),
            Some(service),
            Some(study),
        ) => Ok(Scenario {
            case: Case { id, title, origin },
            epoch_text,
            epoch,
            spacecraft,
            initial_orbit,
            chemical,
            electric,
            solver,
            requirements,
            service,
            study,
        }),
        _ => Err(vec![FieldError { code: "inconsistent", path: "$".into(), message: "incomplete scenario".into() }]),
    }
}

fn read_spacecraft(r: &mut Reader, top: &Map<String, Value>) -> Option<Spacecraft> {
    let p = "spacecraft";
    let o = r.object(top.get(p)?, p, &["separated_mass_kg", "chemical_propellant_loaded_kg", "electric_propellant_loaded_kg"])?;
    let m = r.num(o, p, "separated_mass_kg", Range::closed(100.0, 20_000.0), "kg");
    let c = r.num(o, p, "chemical_propellant_loaded_kg", Range::at_least(0.0), "kg");
    let e = r.num(o, p, "electric_propellant_loaded_kg", Range::at_least(0.0), "kg");
    Some(Spacecraft { separated_mass_kg: m?, chemical_loaded_kg: c?, electric_loaded_kg: e? })
}

fn read_initial_orbit(r: &mut Reader, top: &Map<String, Value>) -> Option<InitialOrbit> {
    let p = "initial_orbit";
    let keys = ["perigee_altitude_km", "apogee_altitude_km", "inclination_deg", "raan_deg", "argument_of_perigee_deg"];
    let o = r.object(top.get(p)?, p, &keys)?;
    let rp = r.num(o, p, "perigee_altitude_km", Range::closed(150.0, 40_000.0), "km");
    let ra = r.num(o, p, "apogee_altitude_km", Range::closed(150.0, 100_000.0), "km");
    let i = r.num(o, p, "inclination_deg", Range::closed(0.0, 90.0), "deg");
    let raan = r.num(o, p, "raan_deg", Range::right_open(0.0, 360.0), "deg");
    let argp = r.num(o, p, "argument_of_perigee_deg", Range::right_open(0.0, 360.0), "deg");
    Some(InitialOrbit {
        perigee_altitude_km: rp?,
        apogee_altitude_km: ra?,
        inclination_deg: i?,
        raan_deg: raan?,
        argument_of_perigee_deg: argp?,
    })
}

fn read_chemical(r: &mut Reader, top: &Map<String, Value>) -> Option<Chemical> {
    let pe = "chemical_engine";
    let engine = top
        .get(pe)
        .and_then(|v| r.object(v, pe, &["thrust_n", "isp_s"]))
        .map(|o| (r.num(o, pe, "thrust_n", Range::closed(1.0, 10_000.0), "N"), r.num(o, pe, "isp_s", Range::closed(150.0, 470.0), "s")));
    let pp = "chemical_phase";
    let keys =
        ["target_perigee_altitude_km", "target_inclination_deg", "burns", "revolutions_before_first_burn", "revolutions_between_burns"];
    let plan = top.get(pp).and_then(|v| r.object(v, pp, &keys)).map(|o| {
        (
            r.num(o, pp, "target_perigee_altitude_km", Range::closed(150.0, 100_000.0), "km"),
            r.num(o, pp, "target_inclination_deg", Range::closed(0.0, 90.0), "deg"),
            r.int(o, pp, "burns", 0, 12),
            r.int(o, pp, "revolutions_before_first_burn", 0, 50),
            r.int(o, pp, "revolutions_between_burns", 1, 50),
        )
    });
    let (thrust, isp) = engine?;
    let (rp, inc, burns, before, between) = plan?;
    Some(Chemical {
        thrust_n: thrust?,
        isp_s: isp?,
        target_perigee_altitude_km: rp?,
        target_inclination_deg: inc?,
        burns: burns?,
        revolutions_before_first_burn: before?,
        revolutions_between_burns: between?,
    })
}

fn read_electric(r: &mut Reader, top: &Map<String, Value>) -> Option<Electric> {
    let p = "electric_propulsion";
    let keys = [
        "thrusters_installed",
        "thrust_per_thruster_mn",
        "isp_s",
        "input_power_per_thruster_w",
        "array_power_bol_w",
        "bus_power_w",
        "array_power_loss_per_year",
        "duty_cycle",
        "start_delay_days",
    ];
    let prop = top.get(p).and_then(|v| r.object(v, p, &keys)).map(|o| {
        (
            r.int(o, p, "thrusters_installed", 1, 8),
            r.num(o, p, "thrust_per_thruster_mn", Range::closed(1.0, 2000.0), "mN"),
            r.num(o, p, "isp_s", Range::closed(500.0, 5000.0), "s"),
            r.num(o, p, "input_power_per_thruster_w", Range::closed(50.0, 20_000.0), "W"),
            r.num(o, p, "array_power_bol_w", Range::closed(50.0, 50_000.0), "W"),
            r.num(o, p, "bus_power_w", Range::closed(0.0, 50_000.0), "W"),
            r.num(o, p, "array_power_loss_per_year", Range::closed(0.0, 0.5), "per year"),
            r.num(o, p, "duty_cycle", Range::left_open(0.0, 1.0), ""),
            r.num(o, p, "start_delay_days", Range::closed(0.0, 60.0), "days"),
        )
    });
    let ps = "electric_steering";
    let steering = top.get(ps).and_then(|v| r.object(v, ps, &["law", "weights", "coast_effectivity_threshold"])).map(|o| {
        let law = r.choice(o, ps, "law", &["q_law"]);
        let pw = "electric_steering.weights";
        let weights = o.get("weights").and_then(|v| r.object(v, pw, &["semi_major_axis", "eccentricity", "inclination"])).map(|w| {
            (
                r.num(w, pw, "semi_major_axis", Range::closed(0.01, 100.0), ""),
                r.num(w, pw, "eccentricity", Range::closed(0.01, 100.0), ""),
                r.num(w, pw, "inclination", Range::closed(0.01, 100.0), ""),
            )
        });
        let coast = r.num(o, ps, "coast_effectivity_threshold", Range::closed(0.0, 0.95), "");
        (law, weights, coast)
    });
    let (n, thrust, isp, pthr, parr, pbus, loss, duty, delay) = prop?;
    let (law, weights, coast) = steering?;
    law?;
    let (wa, we, wi) = weights?;
    Some(Electric {
        thrusters_installed: n?,
        thrust_per_thruster_mn: thrust?,
        isp_s: isp?,
        input_power_per_thruster_w: pthr?,
        array_power_bol_w: parr?,
        bus_power_w: pbus?,
        array_power_loss_per_year: loss?,
        duty_cycle: duty?,
        start_delay_days: delay?,
        weight_a: wa?,
        weight_e: we?,
        weight_i: wi?,
        coast_effectivity_threshold: coast?,
    })
}

fn read_solver(r: &mut Reader, top: &Map<String, Value>) -> Option<Solver> {
    let pa = "arrival";
    let keys = ["semi_major_axis_tolerance_km", "eccentricity_tolerance", "inclination_tolerance_deg", "max_transfer_days"];
    let arrival = top.get(pa).and_then(|v| r.object(v, pa, &keys)).map(|o| {
        (
            r.num(o, pa, "semi_major_axis_tolerance_km", Range::closed(1.0, 500.0), "km"),
            r.num(o, pa, "eccentricity_tolerance", Range::closed(1e-4, 0.05), ""),
            r.num(o, pa, "inclination_tolerance_deg", Range::closed(1e-3, 1.0), "deg"),
            r.num(o, pa, "max_transfer_days", Range::closed(1.0, 2000.0), "days"),
        )
    });
    let pf = "force_model";
    let force = top.get(pf).and_then(|v| r.object_with(v, pf, &["j2", "earth_shadow"], &["sun_moon"])).map(|o| {
        let sun_moon = if o.contains_key("sun_moon") { r.flag(o, pf, "sun_moon") } else { Some(false) };
        (r.flag(o, pf, "j2"), r.flag(o, pf, "earth_shadow"), sun_moon)
    });
    let pn = "numerics";
    let numerics = top
        .get(pn)
        .and_then(|v| r.object(v, pn, &["step_days", "nodes_per_orbit"]))
        .map(|o| (r.num(o, pn, "step_days", Range::closed(0.01, 5.0), "days"), r.int(o, pn, "nodes_per_orbit", 24, 720)));
    let (ta, te, ti, max_days) = arrival?;
    let (j2, shadow, sun_moon) = force?;
    let (step, nodes) = numerics?;
    Some(Solver {
        tol_a_km: ta?,
        tol_e: te?,
        tol_i_deg: ti?,
        max_transfer_days: max_days?,
        j2: j2?,
        sun_moon: sun_moon?,
        earth_shadow: shadow?,
        step_days: step?,
        nodes_per_orbit: nodes?,
    })
}

fn read_requirements(r: &mut Reader, top: &Map<String, Value>) -> Option<Requirements> {
    let p = "requirements";
    let o = r.object(top.get(p)?, p, &["min_arrival_mass_kg", "arrival_deadline_day", "arrival_deadline_rule"])?;
    let m = r.num(o, p, "min_arrival_mass_kg", Range::positive(), "kg");
    let d = r.num(o, p, "arrival_deadline_day", Range::left_open(0.0, 2000.0), "days");
    let rule = r.rule(o, p, "arrival_deadline_rule");
    Some(Requirements { min_arrival_mass_kg: m?, arrival_deadline_day: d?, rule: rule? })
}

fn read_service(r: &mut Reader, v: &Value) -> Option<Service> {
    let p = "service";
    let keys = ["station_acquisition_days", "max_drift_rate_deg_per_day", "reserve", "customers", "order", "money"];
    let o = r.object(v, p, &keys)?;
    let acq = r.num(o, p, "station_acquisition_days", Range::closed(0.0, 120.0), "days");
    let rate = r.num(o, p, "max_drift_rate_deg_per_day", Range::closed(0.01, 10.0), "deg/day");
    let pr = "service.reserve";
    let reserve = o.get("reserve").and_then(|v| r.object(v, pr, &["delta_v_m_s", "propulsion"])).map(|ro| {
        (
            r.num(ro, pr, "delta_v_m_s", Range::closed(0.0, 3000.0), "m/s"),
            r.choice(ro, pr, "propulsion", &["electric", "chemical"])
                .map(|j| if j == 0 { Propulsion::Electric } else { Propulsion::Chemical }),
        )
    });
    let customers = o.get("customers").and_then(|v| read_customers(r, v));
    let pm = "service.money";
    let money = o.get("money").and_then(|v| r.object(v, pm, &["unit", "mission_cost", "operations_cost_per_day"])).map(|mo| {
        (
            r.text(mo, pm, "unit", 16),
            r.num(mo, pm, "mission_cost", Range::at_least(0.0), ""),
            r.num(mo, pm, "operations_cost_per_day", Range::at_least(0.0), "per day"),
        )
    });
    let order = match (o.get("order"), &customers) {
        (Some(Value::Array(items)), Some(cs)) => {
            let mut idx = Vec::with_capacity(items.len());
            for item in items {
                match item.as_str().and_then(|s| cs.iter().position(|c| c.id == s)) {
                    Some(j) if !idx.contains(&j) => idx.push(j),
                    _ => {
                        r.err("inconsistent", "service.order", format!("{item} is not a customer id or is repeated"));
                        return None;
                    }
                }
            }
            if idx.len() == cs.len() {
                Some(idx)
            } else {
                r.err("inconsistent", "service.order", "must list every customer id exactly once");
                None
            }
        }
        (Some(other), _) if !other.is_array() => {
            r.err("wrong_type", "service.order", format!("expected an array of customer ids, got {}", kind(other)));
            None
        }
        _ => None,
    };
    let (rdv, rprop) = reserve?;
    let (unit, cost, per_day) = money?;
    Some(Service {
        station_acquisition_days: acq?,
        max_drift_rate_deg_per_day: rate?,
        reserve_dv_m_s: rdv?,
        reserve_propulsion: rprop?,
        customers: customers?,
        order: order?,
        money_unit: unit?,
        mission_cost: cost?,
        operations_cost_per_day: per_day?,
    })
}

fn read_customers(r: &mut Reader, v: &Value) -> Option<Vec<Customer>> {
    let Some(items) = v.as_array() else {
        r.err("wrong_type", "service.customers", format!("expected an array, got {}", kind(v)));
        return None;
    };
    if items.is_empty() || items.len() > 4 {
        r.err("out_of_range", "service.customers", format!("expected 1 to 4 customers, got {}", items.len()));
        return None;
    }
    let keys = ["id", "cargo_mass_kg", "longitude_deg", "handover_operations_days", "deadline_day", "deadline_rule", "fee"];
    let mut out = Vec::with_capacity(items.len());
    let mut complete = true;
    for (j, item) in items.iter().enumerate() {
        let p = format!("service.customers[{j}]");
        let Some(o) = r.object(item, &p, &keys) else {
            complete = false;
            continue;
        };
        let id = r.text(o, &p, "id", 40);
        let cargo = r.num(o, &p, "cargo_mass_kg", Range::at_least(0.0), "kg");
        let lon = r.num(o, &p, "longitude_deg", Range::right_open(0.0, 360.0), "deg east");
        let ops = r.num(o, &p, "handover_operations_days", Range::closed(0.0, 60.0), "days");
        let deadline = r.num(o, &p, "deadline_day", Range::left_open(0.0, 2000.0), "days");
        let rule = r.rule(o, &p, "deadline_rule");
        let fee = r.num(o, &p, "fee", Range::at_least(0.0), "");
        match (id, cargo, lon, ops, deadline, rule, fee) {
            (Some(id), Some(cargo_kg), Some(longitude_deg), Some(operations_days), Some(deadline_day), Some(rule), Some(fee)) => {
                if out.iter().any(|c: &Customer| c.id == id) {
                    r.err("duplicate", format!("{p}.id"), format!("duplicate id {id:?}"));
                    complete = false;
                } else {
                    out.push(Customer { id, cargo_kg, longitude_deg, operations_days, deadline_day, rule, fee });
                }
            }
            _ => complete = false,
        }
    }
    complete.then_some(out)
}

fn read_study(r: &mut Reader, v: &Value) -> Option<Study> {
    let p = "study";
    let o = r.object(v, p, &["chemical_fraction_points", "evaluate_all_orders"])?;
    let all = r.flag(o, p, "evaluate_all_orders");
    let points = match o.get("chemical_fraction_points") {
        Some(Value::Array(items)) if (1..=21).contains(&items.len()) => {
            let xs: Vec<Option<f64>> = items.iter().map(|x| x.as_f64().filter(|_| x.is_number())).collect();
            if xs.iter().any(|x| x.is_none_or(|x| !(0.0..=1.0).contains(&x))) {
                r.err("out_of_range", "study.chemical_fraction_points", "every point must be a number in [0, 1]");
                None
            } else {
                let xs: Vec<f64> = xs.into_iter().flatten().collect();
                if xs.windows(2).all(|w| w[0] < w[1]) {
                    Some(xs)
                } else {
                    r.err("inconsistent", "study.chemical_fraction_points", "points must be strictly increasing");
                    None
                }
            }
        }
        Some(Value::Array(items)) => {
            r.err("out_of_range", "study.chemical_fraction_points", format!("expected 1 to 21 points, got {}", items.len()));
            None
        }
        Some(other) => {
            r.err("wrong_type", "study.chemical_fraction_points", format!("expected an array, got {}", kind(other)));
            None
        }
        None => None,
    };
    Some(Study { chemical_fraction_points: points?, evaluate_all_orders: all? })
}
