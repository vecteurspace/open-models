//! Relocation between geostationary slots with a tangential low thrust.
//!
//! Near the geostationary radius a tangential acceleration u changes the semi-major axis at
//! da/dt = 2u/n and the drift rate dl/dt = -(3/2)(n/a) da, so the longitude obeys
//! d2l/dt2 = -3u/a: a double integrator. The fastest relocation under a drift-rate cap is
//! accelerate, coast, decelerate. Its velocity change, 2 a w / 3 for a drift rate w, matches the
//! impulsive result of 2.84 m/s per degree/day for each of the start and stop manoeuvres
//! (Soop, Handbook of Geostationary Orbits, 1994).

use crate::constants::geo_radius;
use std::f64::consts::PI;

/// A relocation between two slots.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Relocation {
    /// Longitude change, rad (shortest way round).
    pub angle: f64,
    /// Time from start to stop, s.
    pub duration_s: f64,
    /// Velocity change, m/s.
    pub dv: f64,
}

/// Shortest longitude separation between two slots given in degrees east, degrees.
pub fn separation_deg(from_deg: f64, to_deg: f64) -> f64 {
    let d = (to_deg - from_deg).rem_euclid(360.0);
    d.min(360.0 - d)
}

/// Shortest longitude separation between two slots given in degrees east, rad.
pub fn separation(from_deg: f64, to_deg: f64) -> f64 {
    separation_deg(from_deg, to_deg).to_radians()
}

/// Fastest relocation by `angle` with mean tangential acceleration `accel` (m/s^2) and a
/// drift-rate cap `max_rate` (rad/s). `accel` must be positive when `angle` is.
pub fn relocate(angle: f64, accel: f64, max_rate: f64) -> Relocation {
    if angle <= 0.0 {
        return Relocation { angle: 0.0, duration_s: 0.0, dv: 0.0 };
    }
    let alpha = 3.0 * accel / geo_radius();
    let (duration_s, firing_s) = if angle >= max_rate * max_rate / alpha {
        (angle / max_rate + max_rate / alpha, 2.0 * max_rate / alpha)
    } else {
        let t = 2.0 * (angle / alpha).sqrt();
        (t, t)
    };
    debug_assert!(angle <= PI + 1e-12);
    Relocation { angle, duration_s, dv: accel * firing_s }
}
