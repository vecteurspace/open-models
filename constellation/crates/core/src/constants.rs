//! Physical constants and fixed model conventions. One owner for every constant.

/// Earth gravitational parameter (WGS-84 / EGM96), km^3/s^2.
pub const MU_EARTH_KM3_S2: f64 = 398_600.441_8;
/// Spherical Earth radius used for geometry and as the J2 reference radius (WGS-84 equatorial), km.
pub const EARTH_RADIUS_KM: f64 = 6_378.137;
/// Second zonal harmonic (EGM96 unnormalised).
pub const J2: f64 = 1.082_626_68e-3;
/// Earth rotation rate relative to inertial space (IERS conventional), rad/s.
pub const EARTH_ROTATION_RAD_S: f64 = 7.292_115_0e-5;
/// Seconds per day.
pub const SECONDS_PER_DAY: f64 = 86_400.0;
/// Metres per international nautical mile.
pub const METRES_PER_NAUTICAL_MILE: f64 = 1_852.0;
/// Root bracketing tolerance of the certified access search, s.
pub const ACCESS_TOLERANCE_S: f64 = 1.0e-3;
/// Extra propagation after the horizon so that the next acquisition after a window is known, s.
pub const LOOKAHEAD_S: f64 = 6.0 * 3_600.0;

/// Conventions that every result restates.
pub const CONVENTIONS: [&str; 6] = [
    "Spherical Earth of radius 6378.137 km; altitude is measured from that sphere.",
    "Circular orbits; J2 secular drift of node and argument of latitude (first order) or two-body.",
    "t = 0 s is a synthetic epoch at which the Greenwich meridian lies on the inertial x-axis.",
    "Visibility means elevation >= mask, evaluated as an Earth-central-angle test.",
    "Access windows come from a search certified by slope and curvature bounds: no window longer than 1 ms is missed, and any interval it cannot resolve is counted.",
    "Seeds drive counter-based loss draws; identical inputs give identical outputs.",
];
