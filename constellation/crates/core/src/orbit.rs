//! Circular Walker constellations with optional first-order J2 secular drift, expressed in
//! the Earth-fixed frame of a uniformly rotating spherical Earth.

use crate::constants::{EARTH_RADIUS_KM, EARTH_ROTATION_RAD_S, J2, MU_EARTH_KM3_S2};
use crate::units::{Kilometres, Radians};
use std::f64::consts::{PI, TAU};

/// Plane distribution of a Walker pattern.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pattern {
    /// Ascending nodes spread over 360 degrees.
    Delta,
    /// Ascending nodes spread over 180 degrees (same in-plane phasing rule).
    Star,
}

/// Orbit model.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Perturbation {
    /// First-order secular J2 drift of node and argument of latitude.
    J2Secular,
    /// Keplerian circular motion.
    TwoBody,
}

/// Walker `i:T/P/F` description of a circular constellation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WalkerConfig {
    /// Plane distribution.
    pub pattern: Pattern,
    /// Total satellites T.
    pub satellites: u32,
    /// Planes P (divides T).
    pub planes: u32,
    /// Phasing factor F (0 <= F < P).
    pub phasing: u32,
    /// Altitude above the spherical Earth.
    pub altitude: Kilometres,
    /// Inclination.
    pub inclination: Radians,
    /// Node of the first plane at t = 0 (inertial).
    pub raan0: Radians,
    /// Argument of latitude of the first satellite at t = 0.
    pub arg_lat0: Radians,
    /// Orbit model.
    pub perturbation: Perturbation,
}

/// Secular angular rates of a circular orbit, rad/s.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SecularRates {
    /// Keplerian mean motion.
    pub mean_motion: f64,
    /// Node drift.
    pub raan_rate: f64,
    /// Argument-of-latitude rate (mean motion + perigee drift + mean anomaly correction).
    pub arg_lat_rate: f64,
}

/// Rates for a circular orbit of radius `radius_km` and inclination `inclination` (rad).
pub fn secular_rates(radius_km: f64, inclination: f64, perturbation: Perturbation) -> SecularRates {
    let n = (MU_EARTH_KM3_S2 / radius_km.powi(3)).sqrt();
    match perturbation {
        Perturbation::TwoBody => SecularRates { mean_motion: n, raan_rate: 0.0, arg_lat_rate: n },
        Perturbation::J2Secular => {
            // k = (3/2) n J2 (R/p)^2 with p = a for e = 0.
            let k = 1.5 * n * J2 * (EARTH_RADIUS_KM / radius_km).powi(2);
            let c2 = inclination.cos().powi(2);
            SecularRates {
                mean_motion: n,
                raan_rate: -k * inclination.cos(),
                // (k/2)(3c^2 - 1) mean anomaly + (k/2)(5c^2 - 1) perigee = k(4c^2 - 1).
                arg_lat_rate: n + k * (4.0 * c2 - 1.0),
            }
        }
    }
}

/// Earth central angle from a ground point to the edge of visibility at elevation `mask`.
pub fn coverage_half_angle(radius_km: f64, mask: f64) -> f64 {
    (EARTH_RADIUS_KM * mask.cos() / radius_km).acos() - mask
}

/// Elevation (rad) of a satellite at orbit radius `radius_km` seen at Earth central angle `gamma`.
pub fn elevation_at_central_angle(radius_km: f64, gamma: f64) -> f64 {
    (gamma.cos() - EARTH_RADIUS_KM / radius_km).atan2(gamma.sin())
}

/// One satellite on a circular orbit.
#[derive(Clone, Debug, PartialEq)]
pub struct CircularOrbit {
    radius_km: f64,
    cos_i: f64,
    sin_i: f64,
    raan0: f64,
    arg_lat0: f64,
    rates: SecularRates,
}

impl CircularOrbit {
    /// Orbit radius, km.
    pub fn radius_km(&self) -> f64 {
        self.radius_km
    }

    /// Secular rates.
    pub fn rates(&self) -> SecularRates {
        self.rates
    }

    /// Unit position vector in the Earth-fixed frame at time `t` (s).
    pub fn unit_ecef(&self, t: f64) -> [f64; 3] {
        let (su, cu) = (self.arg_lat0 + self.rates.arg_lat_rate * t).sin_cos();
        let node = self.raan0 + (self.rates.raan_rate - EARTH_ROTATION_RAD_S) * t;
        let (sn, cn) = node.sin_cos();
        [cn * cu - sn * su * self.cos_i, sn * cu + cn * su * self.cos_i, su * self.sin_i]
    }

    /// The two rotation rates of `unit_ecef`, rad/s: along the orbit (`|du/dt|`, about the
    /// orbit normal) and of the orbit plane relative to the Earth (`|dOmega/dt - omega_E|`,
    /// about the pole).
    pub fn rate_parts(&self) -> (f64, f64) {
        (self.rates.arg_lat_rate.abs(), (self.rates.raan_rate - EARTH_ROTATION_RAD_S).abs())
    }

    /// Upper bound of the angular speed of `unit_ecef`, rad/s.
    pub fn angular_speed_bound(&self) -> f64 {
        let (along, plane) = self.rate_parts();
        along + plane
    }

    /// Sub-satellite latitude and longitude in degrees at time `t`.
    pub fn sub_point_deg(&self, t: f64) -> (f64, f64) {
        let [x, y, z] = self.unit_ecef(t);
        (z.clamp(-1.0, 1.0).asin().to_degrees(), y.atan2(x).to_degrees())
    }
}

/// A satellite with a stable identifier `p{plane}s{slot}` (1-based).
#[derive(Clone, Debug, PartialEq)]
pub struct Satellite {
    /// Identifier.
    pub id: String,
    /// Orbit.
    pub orbit: CircularOrbit,
}

/// Builds the satellites of a Walker pattern. The caller validates `planes | satellites`
/// and `phasing < planes`.
pub fn walker(config: &WalkerConfig) -> Vec<Satellite> {
    let per_plane = config.satellites / config.planes;
    let spread = match config.pattern {
        Pattern::Delta => TAU,
        Pattern::Star => PI,
    };
    let radius_km = EARTH_RADIUS_KM + config.altitude.get();
    let inclination = config.inclination.get();
    let rates = secular_rates(radius_km, inclination, config.perturbation);
    let total = f64::from(config.satellites);
    let mut satellites = Vec::with_capacity(config.satellites as usize);
    for plane in 0..config.planes {
        let raan0 = config.raan0.get() + spread * f64::from(plane) / f64::from(config.planes);
        for slot in 0..per_plane {
            let in_plane = TAU * f64::from(slot) / f64::from(per_plane);
            let phase = TAU * f64::from(config.phasing) * f64::from(plane) / total;
            satellites.push(Satellite {
                id: format!("p{}s{}", plane + 1, slot + 1),
                orbit: CircularOrbit {
                    radius_km,
                    cos_i: inclination.cos(),
                    sin_i: inclination.sin(),
                    raan0,
                    arg_lat0: config.arg_lat0.get() + in_plane + phase,
                    rates,
                },
            });
        }
    }
    satellites
}
