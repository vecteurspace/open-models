//! Two-body orbit geometry: classical and modified equinoctial elements, Kepler's equation,
//! the Gauss variational equations in equinoctial form and the secular J2 drift.
//!
//! Equinoctial elements follow Walker, Ireland and Owens (1985), "A set of modified equinoctial
//! orbit elements", Celestial Mechanics 36, 409-419: p = a(1-e^2), f = e cos(w+W),
//! g = e sin(w+W), h = tan(i/2) cos W, k = tan(i/2) sin W, true longitude L = W + w + nu.
//! They stay regular at zero eccentricity and zero inclination, where the transfer ends.

use crate::constants::{EARTH_RADIUS, J2, MU_EARTH};
use std::f64::consts::{PI, TAU};

/// Classical Keplerian elements (angles in radians, semi-major axis in metres).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Classical {
    /// Semi-major axis, m.
    pub a: f64,
    /// Eccentricity.
    pub e: f64,
    /// Inclination, rad.
    pub i: f64,
    /// Right ascension of the ascending node, rad.
    pub raan: f64,
    /// Argument of perigee, rad.
    pub argp: f64,
}

/// Modified equinoctial elements without the fast angle (the averaged state).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Equinoctial {
    /// Semi-latus rectum, m.
    pub p: f64,
    /// Eccentricity vector component along the equinox direction.
    pub f: f64,
    /// Eccentricity vector component 90 degrees ahead.
    pub g: f64,
    /// Inclination vector component, tan(i/2) cos(raan).
    pub h: f64,
    /// Inclination vector component, tan(i/2) sin(raan).
    pub k: f64,
}

impl Classical {
    /// Elements from perigee and apogee radii.
    pub fn from_apsides(rp: f64, ra: f64, i: f64, raan: f64, argp: f64) -> Self {
        Self { a: 0.5 * (rp + ra), e: (ra - rp) / (ra + rp), i, raan, argp }
    }

    /// The orbit after `t_s` seconds without thrust: J2 turns its node and perigee.
    pub fn coasted(&self, t_s: f64) -> Self {
        let (raan_dot, argp_dot) = j2_rates(self.a, self.a * (1.0 - self.e * self.e), self.i);
        Self { raan: self.raan + raan_dot * t_s, argp: self.argp + argp_dot * t_s, ..*self }
    }

    /// The same orbit in modified equinoctial elements.
    pub fn to_equinoctial(&self) -> Equinoctial {
        let lon_peri = self.raan + self.argp;
        let t = (0.5 * self.i).tan();
        Equinoctial {
            p: self.a * (1.0 - self.e * self.e),
            f: self.e * lon_peri.cos(),
            g: self.e * lon_peri.sin(),
            h: t * self.raan.cos(),
            k: t * self.raan.sin(),
        }
    }
}

impl Equinoctial {
    /// Eccentricity.
    pub fn e(&self) -> f64 {
        self.f.hypot(self.g)
    }
    /// Semi-major axis, m.
    pub fn a(&self) -> f64 {
        self.p / (1.0 - self.f * self.f - self.g * self.g)
    }
    /// Inclination, rad.
    pub fn i(&self) -> f64 {
        2.0 * self.h.hypot(self.k).atan()
    }
    /// Longitude of perigee W + w, rad (zero when the orbit is circular).
    pub fn lon_perigee(&self) -> f64 {
        self.g.atan2(self.f)
    }
    /// Right ascension of the ascending node, rad (zero when the orbit is equatorial).
    pub fn raan(&self) -> f64 {
        self.k.atan2(self.h)
    }
    /// (e cos w, e sin w): the eccentricity vector in the node frame, regular everywhere.
    pub fn ecc_in_node_frame(&self) -> (f64, f64) {
        let (s, c) = self.raan().sin_cos();
        (self.f * c + self.g * s, self.g * c - self.f * s)
    }
    /// Perigee radius, m.
    pub fn perigee_radius(&self) -> f64 {
        self.p / (1.0 + self.e())
    }
    /// Apogee radius, m.
    pub fn apogee_radius(&self) -> f64 {
        self.p / (1.0 - self.e())
    }
    /// Keplerian period, s.
    pub fn period(&self) -> f64 {
        TAU * (self.a().powi(3) / MU_EARTH).sqrt()
    }

    /// Inertial position at true longitude `l`, m.
    pub fn position(&self, l: f64) -> [f64; 3] {
        let (sl, cl) = l.sin_cos();
        let w = 1.0 + self.f * cl + self.g * sl;
        let r = self.p / w;
        let alpha2 = self.h * self.h - self.k * self.k;
        let s2 = 1.0 + self.h * self.h + self.k * self.k;
        let hk2 = 2.0 * self.h * self.k;
        [r / s2 * (cl + alpha2 * cl + hk2 * sl), r / s2 * (sl - alpha2 * sl + hk2 * cl), 2.0 * r / s2 * (self.h * sl - self.k * cl)]
    }

    /// Rates of (p, f, g, h, k) per unit acceleration along the radial, transverse and normal
    /// directions at true longitude `l` (rows: elements, columns: R, T, N).
    pub fn gauss_matrix(&self, l: f64) -> [[f64; 3]; 5] {
        let (sl, cl) = l.sin_cos();
        let sq = (self.p / MU_EARTH).sqrt();
        let w = 1.0 + self.f * cl + self.g * sl;
        let z = self.h * sl - self.k * cl;
        let s2 = 1.0 + self.h * self.h + self.k * self.k;
        [
            [0.0, 2.0 * self.p * sq / w, 0.0],
            [sq * sl, sq * ((w + 1.0) * cl + self.f) / w, -sq * z * self.g / w],
            [-sq * cl, sq * ((w + 1.0) * sl + self.g) / w, sq * z * self.f / w],
            [0.0, 0.0, sq * s2 * cl / (2.0 * w)],
            [0.0, 0.0, sq * s2 * sl / (2.0 * w)],
        ]
    }

    /// Secular J2 drift of (p, f, g, h, k): the node and perigee rotate, size and shape do not.
    pub fn j2_secular_derivative(&self) -> [f64; 5] {
        let (raan_dot, argp_dot) = j2_rates(self.a(), self.p, self.i());
        let lon_peri_dot = raan_dot + argp_dot;
        [0.0, -lon_peri_dot * self.g, lon_peri_dot * self.f, -raan_dot * self.k, raan_dot * self.h]
    }

    /// Radial, transverse and normal parts, at true longitude `l`, of the acceleration that the bodies give the satellite beyond
    /// the one they give the Earth.
    fn tide(&self, l: f64, bodies: &[(f64, [f64; 3])]) -> [f64; 3] {
        let r = self.position(l);
        let dot = |a: &[f64; 3], b: &[f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        let cube = |v: &[f64; 3]| dot(v, v) * dot(v, v).sqrt();
        let mut pull = [0.0; 3];
        for (mu, s) in bodies {
            let to = [s[0] - r[0], s[1] - r[1], s[2] - r[2]];
            let (near, far) = (1.0 / cube(&to), 1.0 / cube(s));
            for j in 0..3 {
                pull[j] += mu * (to[j] * near - s[j] * far);
            }
        }
        let s2 = 1.0 + self.h * self.h + self.k * self.k;
        let n = [2.0 * self.k / s2, -2.0 * self.h / s2, (1.0 - self.h * self.h - self.k * self.k) / s2];
        let size = dot(&r, &r).sqrt();
        let u = r.map(|c| c / size);
        let t = [n[1] * u[2] - n[2] * u[1], n[2] * u[0] - n[0] * u[2], n[0] * u[1] - n[1] * u[0]];
        [dot(&pull, &u), dot(&pull, &t), dot(&pull, &n)]
    }

    /// Rates of (p, f, g, h, k) under the pull of other bodies, averaged over one revolution with the orbit and the bodies held
    /// still. A body is its gravitational parameter, m^3/s^2, and its geocentric position, m.
    pub fn third_body_derivative(&self, bodies: &[(f64, [f64; 3])]) -> [f64; 5] {
        // Uniform in eccentric anomaly, where the average is close to a short trigonometric sum, so a dozen points are enough.
        const POINTS: u32 = 12;
        let (e, lon_peri) = (self.e(), self.lon_perigee());
        let mut out = [0.0; 5];
        for j in 0..POINTS {
            let anomaly = TAU * f64::from(j) / f64::from(POINTS);
            let share = (1.0 - e * anomaly.cos()) / f64::from(POINTS);
            let l = lon_peri + true_anomaly(anomaly, e);
            let pull = self.tide(l, bodies);
            for (row, rate) in self.gauss_matrix(l).iter().zip(out.iter_mut()) {
                *rate += share * (row[0] * pull[0] + row[1] * pull[1] + row[2] * pull[2]);
            }
        }
        out
    }

    /// Components as an array (p, f, g, h, k).
    pub fn to_array(&self) -> [f64; 5] {
        [self.p, self.f, self.g, self.h, self.k]
    }

    /// Elements from an array (p, f, g, h, k).
    pub fn from_array(x: &[f64]) -> Self {
        Self { p: x[0], f: x[1], g: x[2], h: x[3], k: x[4] }
    }
}

/// Secular J2 rates of node and perigee, rad/s. First order, e.g. Vallado, Fundamentals of
/// Astrodynamics and Applications, 4th ed., eqs. 9-41: dW/dt = -1.5 n J2 (R/p)^2 cos i,
/// dw/dt = 0.75 n J2 (R/p)^2 (5 cos^2 i - 1).
fn j2_rates(a: f64, p: f64, i: f64) -> (f64, f64) {
    let n = (MU_EARTH / a.powi(3)).sqrt();
    let c = i.cos();
    let factor = n * J2 * (EARTH_RADIUS / p).powi(2);
    (-1.5 * factor * c, 0.75 * factor * (5.0 * c * c - 1.0))
}

/// Eccentric anomaly solving Kepler's equation M = E - e sin E by Newton's method (e < 1).
pub fn eccentric_anomaly(mean_anomaly: f64, e: f64) -> f64 {
    let m = mean_anomaly.rem_euclid(TAU);
    let mut big_e = if e < 0.8 { m + e * m.sin() } else { PI };
    for _ in 0..60 {
        let step = (big_e - e * big_e.sin() - m) / (1.0 - e * big_e.cos());
        big_e -= step;
        if step.abs() < 1e-14 {
            break;
        }
    }
    big_e
}

/// True anomaly from the eccentric anomaly.
pub fn true_anomaly(eccentric: f64, e: f64) -> f64 {
    2.0 * ((1.0 + e).sqrt() * (0.5 * eccentric).sin()).atan2((1.0 - e).sqrt() * (0.5 * eccentric).cos())
}

/// Speed on an orbit of semi-major axis `a` at radius `r` (vis-viva), m/s.
pub fn vis_viva_speed(r: f64, a: f64) -> f64 {
    (MU_EARTH * (2.0 / r - 1.0 / a)).sqrt()
}

/// Circular orbit speed at radius `r`, m/s.
pub fn circular_speed(r: f64) -> f64 {
    (MU_EARTH / r).sqrt()
}
