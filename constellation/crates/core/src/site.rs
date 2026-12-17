//! Ground sites: gateways and vessels, fixed or sailing a great circle at constant speed.

use crate::constants::{EARTH_RADIUS_KM, METRES_PER_NAUTICAL_MILE};
use crate::units::Radians;

/// Motion of a site.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Motion {
    /// Fixed on the rotating Earth.
    Stationary,
    /// Great-circle route from the initial point.
    GreatCircle {
        /// Initial course, clockwise from north.
        course: Radians,
        /// Speed over ground in knots.
        speed_kn: f64,
    },
}

/// A site on the spherical Earth.
#[derive(Clone, Debug, PartialEq)]
pub struct Site {
    origin: [f64; 3],
    heading: [f64; 3],
    rate: f64,
}

impl Site {
    /// Site at latitude/longitude with a motion.
    pub fn new(lat: Radians, lon: Radians, motion: Motion) -> Self {
        let (sl, cl) = lat.get().sin_cos();
        let (so, co) = lon.get().sin_cos();
        let origin = [cl * co, cl * so, sl];
        let (heading, rate) = match motion {
            Motion::Stationary => ([0.0; 3], 0.0),
            Motion::GreatCircle { course, speed_kn } => {
                let north = [-sl * co, -sl * so, cl];
                let east = [-so, co, 0.0];
                let (sc, cc) = course.get().sin_cos();
                let heading = [0, 1, 2].map(|i| cc * north[i] + sc * east[i]);
                let metres_per_s = speed_kn * METRES_PER_NAUTICAL_MILE / 3_600.0;
                (heading, metres_per_s / (EARTH_RADIUS_KM * 1_000.0))
            }
        };
        Self { origin, heading, rate }
    }

    /// Unit vector in the Earth-fixed frame at time `t` (s).
    pub fn unit_ecef(&self, t: f64) -> [f64; 3] {
        if self.rate == 0.0 {
            return self.origin;
        }
        let (s, c) = (self.rate * t).sin_cos();
        [0, 1, 2].map(|i| c * self.origin[i] + s * self.heading[i])
    }

    /// Angular speed over the sphere, rad/s.
    pub fn angular_speed(&self) -> f64 {
        self.rate
    }

    /// Latitude and longitude in degrees at time `t`.
    pub fn lat_lon_deg(&self, t: f64) -> (f64, f64) {
        let [x, y, z] = self.unit_ecef(t);
        (z.clamp(-1.0, 1.0).asin().to_degrees(), y.atan2(x).to_degrees())
    }
}
