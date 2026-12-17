//! The rocket equation (Tsiolkovsky) with a constant exhaust velocity. The only place where
//! velocity change, mass ratio and propellant are related.

use crate::constants::G0;
use crate::units::{Kg, Mps, Newtons, Seconds};

/// Effective exhaust velocity of an engine with specific impulse `isp`.
pub fn exhaust_velocity(isp: Seconds) -> Mps {
    Mps(isp.0 * G0)
}

/// Propellant consumed to give `dv` to a vehicle of initial mass `m0`.
pub fn propellant_for(m0: Kg, dv: Mps, isp: Seconds) -> Kg {
    Kg(-m0.0 * (-dv.0 / exhaust_velocity(isp).0).exp_m1())
}

/// Mass after giving `dv` to a vehicle of initial mass `m0`.
pub fn mass_after(m0: Kg, dv: Mps, isp: Seconds) -> Kg {
    Kg(m0.0 - propellant_for(m0, dv, isp).0)
}

/// Velocity change achieved while the mass falls from `m0` to `m1`.
pub fn delta_v(m0: Kg, m1: Kg, isp: Seconds) -> Mps {
    Mps(exhaust_velocity(isp).0 * (m0.0 / m1.0).ln())
}

/// Propellant mass flow of an engine at constant thrust, kg/s.
pub fn mass_flow(thrust: Newtons, isp: Seconds) -> f64 {
    thrust.0 / exhaust_velocity(isp).0
}

/// Firing time to give `dv` at constant `thrust`, starting from `m0`.
pub fn burn_duration(m0: Kg, dv: Mps, isp: Seconds, thrust: Newtons) -> Seconds {
    Seconds(propellant_for(m0, dv, isp).0 / mass_flow(thrust, isp))
}
