//! Reference constants. Each value is defined here once and nowhere else.

/// Earth gravitational parameter, m^3/s^2 (IERS Conventions 2010, Table 1.1; WGS 84 value).
pub const MU_EARTH: f64 = 3.986_004_418e14;
/// Earth equatorial radius, m (WGS 84).
pub const EARTH_RADIUS: f64 = 6_378_137.0;
/// Second zonal harmonic J2, unnormalised (EGM2008, -C20 * sqrt(5)).
pub const J2: f64 = 1.082_626_68e-3;
/// Earth rotation rate relative to inertial space, rad/s (WGS 84).
pub const EARTH_ROTATION_RATE: f64 = 7.292_115e-5;
/// Standard gravity used to convert specific impulse to exhaust velocity, m/s^2 (CGPM 1901, exact).
pub const G0: f64 = 9.806_65;
/// Astronomical unit, m (IAU 2012, exact).
pub const ASTRONOMICAL_UNIT: f64 = 1.495_978_707e11;
/// Gravitational parameter of the Sun, m^3/s^2 (JPL DE405).
pub const MU_SUN: f64 = 1.327_124_400_18e20;
/// Gravitational parameter of the Moon, m^3/s^2 (JPL DE430).
pub const MU_MOON: f64 = 4.902_800_066e12;
/// Seconds in one day.
pub const DAY: f64 = 86_400.0;
/// Days in one Julian year (the unit of array power loss rates).
pub const JULIAN_YEAR_DAYS: f64 = 365.25;
/// Lowest perigee altitude the drag-free model accepts anywhere in a transfer, m.
pub const PERIGEE_FLOOR_ALTITUDE: f64 = 150_000.0;

/// Radius of the geostationary orbit from Kepler's third law with the constants above, m.
pub fn geo_radius() -> f64 {
    (MU_EARTH / (EARTH_ROTATION_RATE * EARTH_ROTATION_RATE)).cbrt()
}

/// Values echoed in every result so a reader can see which constants produced it.
pub fn echo(sun_moon: bool) -> serde_json::Value {
    let mut out = serde_json::json!({
        "mu_earth_m3_s2": MU_EARTH,
        "earth_radius_m": EARTH_RADIUS,
        "j2": J2,
        "earth_rotation_rate_rad_s": EARTH_ROTATION_RATE,
        "g0_m_s2": G0,
        "geo_radius_m": geo_radius(),
        "perigee_floor_altitude_m": PERIGEE_FLOOR_ALTITUDE,
    });
    if sun_moon {
        out["astronomical_unit_m"] = ASTRONOMICAL_UNIT.into();
        out["mu_moon_m3_s2"] = MU_MOON.into();
        out["mu_sun_m3_s2"] = MU_SUN.into();
    }
    out
}
