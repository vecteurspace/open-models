//! Ordered handovers after arrival: slot timeline, deadlines, propellant, reserve and money.
//!
//! The vehicle reaches the first slot `station_acquisition_days` after arrival (phasing during
//! the end of raising is not modelled), completes each handover `handover_operations_days`
//! after reaching the slot, releases the cargo and relocates to the next slot with its electric
//! thrusters (see `drift`). A handover is flown only if the vehicle as loaded arrived and every
//! relocation before it had electric propellant and power; the order stops at the first one
//! that cannot be flown. The reserve is the propellant needed for `delta_v` at the final mass.
//! An order is achievable when every handover is flown and the reserve is kept. A fee is
//! earned only in an achievable order whose hard deadline holds under the stated comparison,
//! and only when that holds for the nominal vehicle and for the vehicles of the numerical
//! check and the model-error allowance; otherwise it is forfeited or, when they disagree,
//! withheld and not counted.

use crate::constants::DAY;
use crate::drift::{relocate, separation, Relocation};
use crate::electric::PowerModel;
use crate::rocket::propellant_for;
use crate::units::{Kg, Mps, Newtons, Seconds};

/// How a day is compared with a deadline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeadlineRule {
    /// value < limit.
    StrictlyBefore,
    /// value <= limit.
    OnOrBefore,
}

impl DeadlineRule {
    /// Whether `day` meets `deadline`. Exact comparison: no tolerance ever relaxes a limit.
    pub fn met(self, day: f64, deadline: f64) -> bool {
        match self {
            Self::StrictlyBefore => day < deadline,
            Self::OnOrBefore => day <= deadline,
        }
    }
    /// Stable label.
    pub fn label(self) -> &'static str {
        match self {
            Self::StrictlyBefore => "strictly_before",
            Self::OnOrBefore => "on_or_before",
        }
    }
    /// Comparison symbol.
    pub fn symbol(self) -> &'static str {
        match self {
            Self::StrictlyBefore => "<",
            Self::OnOrBefore => "<=",
        }
    }
}

/// Which propellant holds the reserve.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Propulsion {
    /// Electric propellant at the electric specific impulse.
    Electric,
    /// Chemical propellant at the chemical specific impulse.
    Chemical,
}

impl Propulsion {
    /// Stable label.
    pub fn label(self) -> &'static str {
        match self {
            Self::Electric => "electric",
            Self::Chemical => "chemical",
        }
    }
}

/// One customer contract.
#[derive(Debug, Clone, PartialEq)]
pub struct Customer {
    /// Identifier.
    pub id: String,
    /// Cargo released at handover, kg.
    pub cargo_kg: f64,
    /// Slot longitude, degrees east.
    pub longitude_deg: f64,
    /// Slot arrival to completed handover, days.
    pub operations_days: f64,
    /// Hard deadline, day since separation.
    pub deadline_day: f64,
    /// Comparison.
    pub rule: DeadlineRule,
    /// Fee paid when the deadline holds.
    pub fee: f64,
}

/// Service terms.
#[derive(Debug, Clone, PartialEq)]
pub struct Terms {
    /// Arrival to first slot, days.
    pub station_acquisition_days: f64,
    /// Drift-rate cap, rad/s.
    pub max_drift_rate: f64,
    /// Reserve velocity change, m/s.
    pub reserve_dv: f64,
    /// Reserve propellant.
    pub reserve_propulsion: Propulsion,
    /// Customers.
    pub customers: Vec<Customer>,
    /// Fixed cost.
    pub mission_cost: f64,
    /// Cost per day from separation to the last handover.
    pub operations_cost_per_day: f64,
}

/// Vehicle state at arrival and the propulsion available afterwards.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Vehicle {
    /// Arrival day since separation.
    pub arrival_day: f64,
    /// Arrival mass, kg.
    pub mass: f64,
    /// Chemical propellant left, kg.
    pub chemical_left: f64,
    /// Electric propellant left, kg.
    pub electric_left: f64,
    /// Electric power model (thrusters available over time).
    pub power: PowerModel,
    /// Thrust of one electric thruster.
    pub thrust: Newtons,
    /// Electric specific impulse.
    pub electric_isp: Seconds,
    /// Electric duty cycle.
    pub duty: f64,
    /// Chemical specific impulse.
    pub chemical_isp: Seconds,
}

/// Why a handover cannot be flown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Blocked {
    /// The transfer needs more propellant than loaded: the vehicle as loaded never arrives.
    TransferShort,
    /// The relocation to this slot needs more electric propellant than is left.
    RelocationPropellant,
    /// No electric thruster can run when the relocation to this slot should start.
    RelocationPower,
    /// An earlier handover in the contracted order cannot be flown, so the order stops there.
    EarlierHandover,
}

/// A relocation between two slots and the electric propellant it needs.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hop {
    /// Slot left, degrees east.
    pub from_deg: f64,
    /// Slot reached, degrees east.
    pub to_deg: f64,
    /// Drift geometry, duration and velocity change.
    pub relocation: Relocation,
    /// Electric propellant the relocation needs, kg.
    pub propellant_kg: f64,
}

/// One handover.
#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    /// Customer index in `Terms::customers`.
    pub customer: usize,
    /// Relocation needed to reach this slot: none for the first slot, or when it was not
    /// attempted because an earlier handover or the power blocks it.
    pub drift: Option<Hop>,
    /// Why the handover cannot be flown (`None` when it is flown).
    pub blocked: Option<Blocked>,
    /// Day the slot is reached.
    pub slot_day: Option<f64>,
    /// Day the handover completes.
    pub handover_day: Option<f64>,
    /// The handover is flown and its deadline holds.
    pub deadline_met: bool,
    /// Mass before releasing the cargo, kg.
    pub mass_before: f64,
    /// Mass after (the cargo stays on board when the handover is not flown), kg.
    pub mass_after: f64,
    /// Electric propellant on board before the relocation to this slot, kg.
    pub electric_left_kg: f64,
}

/// One handover order flown by one vehicle state.
#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    /// Customer indices in order.
    pub order: Vec<usize>,
    /// Events in order.
    pub events: Vec<Event>,
    /// Reserve propellant required at the final mass, kg.
    pub reserve_required: f64,
    /// Reserve propellant left after every flown relocation, kg.
    pub reserve_available: f64,
    /// No relocation lacked electric propellant.
    pub relocation_propellant_ok: bool,
    /// Fixed cost plus the daily cost to the last handover (or to the last slot reached).
    pub costs: f64,
    /// Last handover day, when every handover is flown.
    pub last_handover_day: Option<f64>,
}

impl Plan {
    /// Reserve margin, kg.
    pub fn reserve_margin(&self) -> f64 {
        self.reserve_available - self.reserve_required
    }
    /// Every handover is flown and the reserve is kept afterwards.
    pub fn achievable(&self) -> bool {
        self.events.iter().all(|e| e.blocked.is_none()) && self.reserve_margin() >= 0.0
    }
    /// Whether the fee of event `j` is earned: the plan is achievable and that deadline holds.
    pub fn fee_earned(&self, j: usize) -> bool {
        self.achievable() && self.events[j].deadline_met
    }
}

/// Fly the handovers in `order` (indices into `terms.customers`) with vehicle `v`.
pub fn evaluate(terms: &Terms, order: &[usize], v: &Vehicle) -> Plan {
    let mut day = v.arrival_day + terms.station_acquisition_days;
    let mut mass = v.mass;
    let mut electric_left = v.electric_left;
    let transfer_short = v.chemical_left < 0.0 || v.electric_left < 0.0;
    let mut stopped = transfer_short;
    let mut relocation_propellant_ok = true;
    let mut events = Vec::with_capacity(order.len());
    let mut previous: Option<f64> = None;
    for &ci in order {
        let c = &terms.customers[ci];
        let electric_left_kg = electric_left;
        let mut drift = None;
        let mut blocked = if transfer_short {
            Some(Blocked::TransferShort)
        } else if stopped {
            Some(Blocked::EarlierHandover)
        } else {
            None
        };
        if let (None, Some(from)) = (blocked, previous) {
            let angle = separation(from, c.longitude_deg);
            let operating = v.power.thrusters_operating(day * DAY);
            if angle > 0.0 && operating == 0 {
                blocked = Some(Blocked::RelocationPower);
            } else {
                let accel = f64::from(operating) * v.thrust.0 * v.duty / mass;
                let relocation = relocate(angle, accel, terms.max_drift_rate);
                let used = propellant_for(Kg(mass), Mps(relocation.dv), v.electric_isp).0;
                drift = Some(Hop { from_deg: from, to_deg: c.longitude_deg, relocation, propellant_kg: used });
                if used > electric_left {
                    blocked = Some(Blocked::RelocationPropellant);
                    relocation_propellant_ok = false;
                } else {
                    mass -= used;
                    electric_left -= used;
                    day += relocation.duration_s / DAY;
                }
            }
        }
        let flown = blocked.is_none();
        stopped |= !flown;
        let slot_day = flown.then_some(day);
        let handover_day = slot_day.map(|d| d + c.operations_days);
        let deadline_met = handover_day.is_some_and(|d| c.rule.met(d, c.deadline_day));
        let mass_before = mass;
        if let Some(d) = handover_day {
            mass -= c.cargo_kg;
            day = d;
            previous = Some(c.longitude_deg);
        }
        events.push(Event {
            customer: ci,
            drift,
            blocked,
            slot_day,
            handover_day,
            deadline_met,
            mass_before,
            mass_after: mass,
            electric_left_kg,
        });
    }
    let (isp, available) = match terms.reserve_propulsion {
        Propulsion::Electric => (v.electric_isp, electric_left),
        Propulsion::Chemical => (v.chemical_isp, v.chemical_left),
    };
    let last_handover_day = if stopped { None } else { events.last().and_then(|e| e.handover_day) };
    Plan {
        order: order.to_vec(),
        events,
        reserve_required: propellant_for(Kg(mass), Mps(terms.reserve_dv), isp).0,
        reserve_available: available,
        relocation_propellant_ok,
        costs: terms.mission_cost + terms.operations_cost_per_day * last_handover_day.unwrap_or(day),
        last_handover_day,
    }
}

/// What a fee becomes once the order is flown by every checked vehicle state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FeeStatus {
    /// Earned by every checked vehicle state.
    Earned,
    /// Earned by none.
    Forfeited,
    /// Earned by some and not others: the outcome is not settled and the fee is not counted.
    Withheld,
}

impl FeeStatus {
    /// Stable label.
    pub fn label(self) -> &'static str {
        match self {
            Self::Earned => "earned",
            Self::Forfeited => "forfeited",
            Self::Withheld => "withheld",
        }
    }
}

/// The same value in every checked state, or `None` when they differ.
pub fn agreed<T: PartialEq + Copy>(values: impl IntoIterator<Item = T>) -> Option<T> {
    let mut it = values.into_iter();
    let first = it.next()?;
    it.all(|v| v == first).then_some(first)
}

/// One handover order judged on the nominal vehicle and on the vehicles of the numerical
/// check and of the model-error allowance. Decisions that differ between them are withheld.
#[derive(Debug, Clone, PartialEq)]
pub struct Judged {
    /// The order flown by the nominal vehicle (what the timeline shows).
    pub plan: Plan,
    /// The order is achievable in every state (`Some(true)`), in none (`Some(false)`) or not
    /// settled (`None`).
    pub achievable: Option<bool>,
    /// Per event: the deadline holds in every state, in none, or not settled.
    pub deadline_met: Vec<Option<bool>>,
    /// Per event: what the fee becomes.
    pub fees: Vec<FeeStatus>,
    /// The same order in each checked state (`None`: that state has no arrival).
    pub others: Vec<Option<Plan>>,
}

impl Judged {
    /// Fly `order` with the nominal vehicle and with each checked state; a state that has no
    /// arrival (`None`) flies no handover.
    pub fn new(terms: &Terms, order: &[usize], nominal: &Vehicle, others: &[Option<Vehicle>]) -> Self {
        let plan = evaluate(terms, order, nominal);
        let others: Vec<Option<Plan>> = others.iter().map(|v| v.as_ref().map(|v| evaluate(terms, order, v))).collect();
        let states = || std::iter::once(Some(&plan)).chain(others.iter().map(Option::as_ref));
        let n = order.len();
        let deadline_met = (0..n).map(|j| agreed(states().map(|p| p.is_some_and(|p| p.events[j].deadline_met)))).collect();
        let fees = (0..n)
            .map(|j| match agreed(states().map(|p| p.is_some_and(|p| p.fee_earned(j)))) {
                Some(true) => FeeStatus::Earned,
                Some(false) => FeeStatus::Forfeited,
                None => FeeStatus::Withheld,
            })
            .collect();
        let achievable = agreed(states().map(|p| p.is_some_and(Plan::achievable)));
        Self { plan, achievable, deadline_met, fees, others }
    }
    /// Sum of the fees with status `status`.
    pub fn fees_with(&self, terms: &Terms, status: FeeStatus) -> f64 {
        // fold from +0.0: an empty f64 sum is -0.0, which would print as "-0.0".
        self.plan
            .events
            .iter()
            .zip(&self.fees)
            .filter(|(_, f)| **f == status)
            .fold(0.0, |acc, (e, _)| acc + terms.customers[e.customer].fee)
    }
    /// Earned fees minus costs. Withheld fees are not counted.
    pub fn balance(&self, terms: &Terms) -> f64 {
        self.fees_with(terms, FeeStatus::Earned) - self.plan.costs
    }
    /// Every deadline holds in every state (`Some(true)`), one fails in every state
    /// (`Some(false)`), or not settled.
    pub fn all_deadlines_met(&self) -> Option<bool> {
        if self.deadline_met.contains(&Some(false)) {
            Some(false)
        } else if self.deadline_met.iter().all(|d| *d == Some(true)) {
            Some(true)
        } else {
            None
        }
    }
}

/// All orders of `n` customers in lexicographic order.
pub fn permutations(n: usize) -> Vec<Vec<usize>> {
    fn extend(prefix: &mut Vec<usize>, used: &mut Vec<bool>, out: &mut Vec<Vec<usize>>) {
        if prefix.len() == used.len() {
            out.push(prefix.clone());
            return;
        }
        for j in 0..used.len() {
            if !used[j] {
                used[j] = true;
                prefix.push(j);
                extend(prefix, used, out);
                prefix.pop();
                used[j] = false;
            }
        }
    }
    let mut out = Vec::new();
    extend(&mut Vec::with_capacity(n), &mut vec![false; n], &mut out);
    out
}

/// Index of the order to recommend: only orders achievable in every checked state qualify;
/// then the highest balance, more deadlines settled as met, the earlier last handover, and the
/// first in lexicographic order (deterministic). `None` when no order qualifies.
pub fn best(terms: &Terms, judged: &[Judged]) -> Option<usize> {
    let met = |p: &Judged| p.deadline_met.iter().filter(|d| **d == Some(true)).count();
    let last = |p: &Judged| p.plan.last_handover_day.unwrap_or(f64::INFINITY);
    let mut best: Option<usize> = None;
    for (j, p) in judged.iter().enumerate() {
        if p.achievable != Some(true) {
            continue;
        }
        let better = best.is_none_or(|b| {
            let q = &judged[b];
            let order = p.balance(terms).total_cmp(&q.balance(terms)).then(met(p).cmp(&met(q))).then(last(q).total_cmp(&last(p)));
            order == std::cmp::Ordering::Greater
        });
        if better {
            best = Some(j);
        }
    }
    best
}
