//! Chemical apogee burns.
//!
//! Burns are designed in the local horizontal plane at apogee, where the velocity is
//! horizontal: v = |v| (cos d, sin d), with d the planned plane angle (the inclination the
//! orbit would have if the apogee lay on the line of nodes). A target perigee and inclination
//! define a target apogee velocity. N equal burns move the velocity along the straight segment
//! between the two, which gives the least total velocity change for the pair (triangle
//! inequality) and keeps the burn point an apogee because the speed never exceeds circular
//! speed. Each burn therefore changes the speed and turns the velocity about the radius vector
//! by the planned angle. The plane it reaches is computed in three dimensions about the actual
//! apogee position: when the apogee is off the line of nodes it sits at a latitude the new
//! plane must contain, so the inclination reached is higher than planned (spherical
//! trigonometry, cos i >= cos(latitude) at best). Burns are impulsive; their finite arc is
//! reported for the envelope check. The k-th burn fires at an apogee passage: the first after
//! `revolutions_before_first_burn` full revolutions following the first apogee, the next ones
//! `revolutions_between_burns` revolutions of the newly reached orbit later. Separation happens
//! at perigee.

use crate::constants::MU_EARTH;
use crate::orbit::{circular_speed, vis_viva_speed, Classical};
use crate::rocket::{burn_duration, mass_after};
use crate::units::{Kg, Mps, Newtons, Seconds};
use std::f64::consts::{PI, TAU};

/// What the chemical phase must achieve and how it is scheduled.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChemicalPlan {
    /// Perigee radius after the last burn, m.
    pub target_perigee_radius: f64,
    /// Inclination after the last burn, rad.
    pub target_inclination: f64,
    /// Number of equal burns.
    pub burns: u32,
    /// Full revolutions coasted after the first apogee before burning.
    pub revolutions_before_first_burn: u32,
    /// Revolutions waited between burns.
    pub revolutions_between_burns: u32,
}

/// Apogee engine.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Engine {
    /// Thrust.
    pub thrust: Newtons,
    /// Specific impulse.
    pub isp: Seconds,
}

/// One apogee burn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Burn {
    /// 1-based index.
    pub index: u32,
    /// Time of the apogee passage, s since separation.
    pub t_s: f64,
    /// Velocity change, m/s.
    pub dv: f64,
    /// Mass before, kg.
    pub m_before: f64,
    /// Mass after, kg.
    pub m_after: f64,
    /// Firing time at constant thrust, s.
    pub duration_s: f64,
    /// Orbit arc swept during the firing, rad.
    pub arc: f64,
    /// Perigee radius after, m.
    pub perigee_after: f64,
    /// Inclination after, rad.
    pub inclination_after: f64,
    /// Period after, s.
    pub period_after_s: f64,
}

/// Result of the chemical phase.
#[derive(Debug, Clone, PartialEq)]
pub struct ChemicalOutcome {
    /// Burns in order.
    pub burns: Vec<Burn>,
    /// Time of the last burn (0 without burns), s.
    pub end_t_s: f64,
    /// Total velocity change, m/s.
    pub dv: f64,
    /// Mass after the last burn, kg.
    pub m_end: f64,
    /// Orbit after the last burn.
    pub orbit_end: Classical,
}

/// Horizontal (east, north) apogee velocity of an orbit with apogee radius `ra`.
fn apogee_velocity(ra: f64, rp: f64, i: f64) -> [f64; 2] {
    let speed = vis_viva_speed(ra, 0.5 * (ra + rp));
    [speed * i.cos(), speed * i.sin()]
}

/// Perigee radius and planned plane angle of the orbit whose apogee velocity is `v` at radius
/// `ra` (the angle equals the inclination when the apogee lies on the line of nodes).
fn orbit_of(ra: f64, v: [f64; 2]) -> (f64, f64) {
    let speed2 = v[0] * v[0] + v[1] * v[1];
    let a = 1.0 / (2.0 / ra - speed2 / MU_EARTH);
    (2.0 * a - ra, v[1].atan2(v[0]))
}

/// Orbit plane after turning the apogee velocity about the apogee radius vector by `angle`
/// (rad), in the sense that lowers the inclination: (inclination, node, argument of perigee).
/// The apogee position is fixed (impulsive burn, no J2 in the chemical phase), so it stays the
/// apogee and the perigee stays opposite it.
pub fn turned_plane(initial: &Classical, angle: f64) -> (f64, f64, f64) {
    let (si, ci) = initial.i.sin_cos();
    let (so, co) = initial.raan.sin_cos();
    let (su, cu) = (initial.argp + PI).sin_cos();
    let r = [co * cu - so * su * ci, so * cu + co * su * ci, su * si];
    let h = [so * si, -co * si, ci];
    // Along-track direction at the apogee, t = h x r; its z-component is sin(i) cos(u).
    let t = [h[1] * r[2] - h[2] * r[1], h[2] * r[0] - h[0] * r[2], h[0] * r[1] - h[1] * r[0]];
    // Rotating by `alpha` about r gives h' = h cos(alpha) - t sin(alpha), so h'_z rises (the
    // inclination falls) when alpha has the opposite sign to t_z.
    let alpha = if t[2] > 0.0 { -angle } else { angle };
    let (sa, ca) = alpha.sin_cos();
    let hn = [h[0] * ca - t[0] * sa, h[1] * ca - t[1] * sa, h[2] * ca - t[2] * sa];
    let inclination = hn[0].hypot(hn[1]).atan2(hn[2]);
    let raan = hn[0].atan2(-hn[1]);
    // Argument of latitude of the apogee in the new plane, measured from the new node.
    let node = [raan.cos(), raan.sin(), 0.0];
    let ahead = [hn[1] * node[2] - hn[2] * node[1], hn[2] * node[0] - hn[0] * node[2], hn[0] * node[1] - hn[1] * node[0]];
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let u = dot(r, ahead).atan2(dot(r, node));
    (inclination, raan, (u - PI).rem_euclid(TAU))
}

/// Latitude of the initial apogee, rad: the lowest inclination any apogee burn can reach.
pub fn apogee_latitude(initial: &Classical) -> f64 {
    (initial.i.sin() * (initial.argp + PI).sin()).asin()
}

/// Chemical targets at fraction `s` of the straight segment from the initial apogee velocity
/// to the circular equatorial velocity at the apogee radius: (perigee radius, inclination).
pub fn fraction_targets(initial: &Classical, s: f64) -> (f64, f64) {
    let ra = initial.a * (1.0 + initial.e);
    let v0 = apogee_velocity(ra, initial.a * (1.0 - initial.e), initial.i);
    let v1 = [circular_speed(ra), 0.0];
    orbit_of(ra, [v0[0] + s * (v1[0] - v0[0]), v0[1] + s * (v1[1] - v0[1])])
}

/// Total impulsive velocity change from the initial orbit to the plan's targets, m/s.
pub fn total_delta_v(initial: &Classical, target_perigee_radius: f64, target_inclination: f64) -> f64 {
    let ra = initial.a * (1.0 + initial.e);
    let v0 = apogee_velocity(ra, initial.a * (1.0 - initial.e), initial.i);
    let v1 = apogee_velocity(ra, target_perigee_radius, target_inclination);
    (v1[0] - v0[0]).hypot(v1[1] - v0[1])
}

/// Fly the chemical phase from separation with initial mass `m0`.
pub fn fly(initial: &Classical, plan: &ChemicalPlan, engine: &Engine, m0: f64) -> ChemicalOutcome {
    let ra = initial.a * (1.0 + initial.e);
    let rp0 = initial.a * (1.0 - initial.e);
    let period0 = TAU * (initial.a.powi(3) / MU_EARTH).sqrt();
    let v0 = apogee_velocity(ra, rp0, initial.i);
    let v1 = apogee_velocity(ra, plan.target_perigee_radius, plan.target_inclination);
    let mut burns = Vec::new();
    let mut t = 0.5 * period0 + f64::from(plan.revolutions_before_first_burn) * period0;
    let mut mass = m0;
    let mut prev_speed = v0[0].hypot(v0[1]);
    let mut orbit_end = *initial;
    let n = plan.burns;
    let dv_each = if n == 0 { 0.0 } else { (v1[0] - v0[0]).hypot(v1[1] - v0[1]) / f64::from(n) };
    for k in 1..=n {
        let s = f64::from(k) / f64::from(n);
        let v = [v0[0] + s * (v1[0] - v0[0]), v0[1] + s * (v1[1] - v0[1])];
        let speed = v[0].hypot(v[1]);
        let (rp, planned) = if k == n { (plan.target_perigee_radius, plan.target_inclination) } else { orbit_of(ra, v) };
        let (inc, raan, argp) = turned_plane(initial, initial.i - planned);
        let a = 0.5 * (ra + rp);
        let period = TAU * (a.powi(3) / MU_EARTH).sqrt();
        let m_after = mass_after(Kg(mass), Mps(dv_each), engine.isp).0;
        let duration = burn_duration(Kg(mass), Mps(dv_each), engine.isp, engine.thrust).0;
        // Angular rate at apogee is v/ra; use the mean of the speeds before and after.
        let arc = duration * 0.5 * (prev_speed + speed) / ra;
        burns.push(Burn {
            index: k,
            t_s: t,
            dv: dv_each,
            m_before: mass,
            m_after,
            duration_s: duration,
            arc,
            perigee_after: rp,
            inclination_after: inc,
            period_after_s: period,
        });
        orbit_end = Classical { a, e: (ra - rp) / (ra + rp), i: inc, raan, argp };
        mass = m_after;
        prev_speed = speed;
        if k < n {
            t += f64::from(plan.revolutions_between_burns) * period;
        }
    }
    let end_t_s = burns.last().map_or(0.0, |b| b.t_s);
    ChemicalOutcome { burns, end_t_s, dv: dv_each * f64::from(n), m_end: mass, orbit_end }
}
