//! Q-law steering (Petropoulos, "Low-thrust orbit transfers using candidate Lyapunov functions
//! with a mechanism for coasting", AIAA 2004-5089; refinements in AAS 05-162, 2005) targeting
//! semi-major axis, eccentricity and inclination of the geostationary orbit.
//!
//! Q = (1 + W_P P) * sum over {a, e, i} of W * S * ((x - x_target) / x_dot_max)^2, with the
//! published scaling S_a = (1 + ((a - a_T)/(3 a_T))^4)^(1/2), S_e = S_i = 1, perigee penalty
//! P = exp(100 (1 - r_p / r_p_min)) and W_P = 1. Thrust points along -dQ/dv. Q is a function of
//! the averaged elements only, so its gradient is taken once per state by central differences.

use crate::constants::{EARTH_RADIUS, MU_EARTH, PERIGEE_FLOOR_ALTITUDE};
use crate::orbit::Equinoctial;

const SCALE_M: f64 = 3.0;
const PENALTY_K: f64 = 100.0;
const PENALTY_WEIGHT: f64 = 1.0;

/// Weights of the three targeted elements (path controls).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct QLaw {
    /// Weight on the semi-major axis term.
    pub w_a: f64,
    /// Weight on the eccentricity term.
    pub w_e: f64,
    /// Weight on the inclination term.
    pub w_i: f64,
    /// Target semi-major axis, m (eccentricity and inclination targets are zero).
    pub a_target: f64,
}

impl QLaw {
    /// The Lyapunov function. Thrust magnitude cancels in the steering, so rates are per unit
    /// acceleration.
    pub fn q(&self, x: &Equinoctial) -> f64 {
        let e2 = x.f * x.f + x.g * x.g;
        let e = e2.sqrt();
        let a = x.p / (1.0 - e2);
        let i = x.i();
        let h = (MU_EARTH * x.p).sqrt();
        let (ecw, esw) = x.ecc_in_node_frame();
        let a_dot_max = 2.0 * (a.powi(3) * (1.0 + e) / (MU_EARTH * (1.0 - e))).sqrt();
        let e_dot_max = 2.0 * x.p / h;
        let i_dot_max = x.p / (h * ((1.0 - esw * esw).sqrt() - ecw.abs()));
        let da = a - self.a_target;
        // Published scaling with m = 3, n = 4, r = 2.
        let s_a = (1.0 + (da / (SCALE_M * self.a_target)).powi(4)).sqrt();
        let rp_min = EARTH_RADIUS + PERIGEE_FLOOR_ALTITUDE;
        let penalty = (PENALTY_K * (1.0 - a * (1.0 - e) / rp_min)).exp();
        let sum = self.w_a * s_a * (da / a_dot_max).powi(2) + self.w_e * e2 / (e_dot_max * e_dot_max) + self.w_i * (i / i_dot_max).powi(2);
        (1.0 + PENALTY_WEIGHT * penalty) * sum
    }

    /// dQ/d(p, f, g, h, k) by central differences.
    pub fn gradient(&self, x: &Equinoctial) -> [f64; 5] {
        let base = x.to_array();
        let steps = [1e-7 * x.p, 1e-7, 1e-7, 1e-7, 1e-7];
        let mut grad = [0.0; 5];
        for j in 0..5 {
            let mut plus = base;
            let mut minus = base;
            plus[j] += steps[j];
            minus[j] -= steps[j];
            let qp = self.q(&Equinoctial::from_array(&plus));
            let qm = self.q(&Equinoctial::from_array(&minus));
            grad[j] = (qp - qm) / (2.0 * steps[j]);
        }
        grad
    }
}

/// Steering at one point of the orbit: the unit thrust direction (R, T, N) that makes Q fall
/// fastest and the size of that fall per unit acceleration, |dQ/dt|.
pub fn steer(grad: &[f64; 5], gauss: &[[f64; 3]; 5]) -> ([f64; 3], f64) {
    let mut d = [0.0; 3];
    for (row, g) in gauss.iter().zip(grad) {
        for c in 0..3 {
            d[c] += g * row[c];
        }
    }
    let size = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
    if size > 0.0 {
        ([-d[0] / size, -d[1] / size, -d[2] / size], size)
    } else {
        ([0.0, 1.0, 0.0], 0.0)
    }
}
