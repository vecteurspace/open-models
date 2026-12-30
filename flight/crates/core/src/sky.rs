//! Constants, the calendar, and where the Sun, the Moon and the Greenwich meridian are.
//!
//! Inertial axes: the Earth's equator and its mean equinox, taken at the epoch. The Earth turns
//! evenly about the pole from there. Over a month these axes drift 4 seconds of arc against those
//! of date, in which the Sun and the Moon are given.

use crate::input::Answer;
use std::f64::consts::TAU;

/// Gravity of the Earth, km^3/s^2 (WGS 84, IERS 2010).
pub const MU: f64 = 398_600.441_8;
/// Equatorial radius of the Earth, km (WGS 84).
pub const RADIUS: f64 = 6_378.137;
/// Flattening of the Earth (WGS 84).
pub const FLATTENING: f64 = 1.0 / 298.257_223_563;
/// Second zonal harmonic, as in Vecteur Constellation.
pub const J2: f64 = 1.082_626_68e-3;
/// Third zonal harmonic (EGM2008, minus C30 times the root of 7).
pub const J3: f64 = -2.532_410_5e-6;
/// Fourth zonal harmonic (EGM2008, minus 3 times C40).
pub const J4: f64 = -1.619_897_6e-6;
/// Turning of the Earth, rad/s (WGS 84).
pub const SPIN: f64 = 7.292_115e-5;
/// Seconds in a day.
pub const DAY: f64 = 86_400.0;
/// Days from one spring to the next.
pub const YEAR_DAYS: f64 = 365.242_2;
/// Standard gravity, m/s^2.
pub const G0: f64 = 9.806_65;
/// Gravity of the Sun and of the Moon, km^3/s^2 (JPL DE405, DE430).
pub const MU_SUN: f64 = 1.327_124_400_18e11;
/// See [`MU_SUN`].
pub const MU_MOON: f64 = 4_902.800_066;
/// Astronomical unit, km.
pub const AU: f64 = 1.495_978_707e8;

/// A vector.
pub type V3 = [f64; 3];

/// Scalar product.
#[inline]
pub fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
/// Vector product.
#[inline]
pub fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
/// Length.
#[inline]
pub fn norm(a: V3) -> f64 {
    dot(a, a).sqrt()
}
/// `a + k b`.
#[inline]
pub fn plus(a: V3, k: f64, b: V3) -> V3 {
    [a[0] + k * b[0], a[1] + k * b[1], a[2] + k * b[2]]
}
/// The same direction with length one.
#[inline]
pub fn unit(a: V3) -> V3 {
    let k = 1.0 / norm(a);
    a.map(|x| x * k)
}
/// Turned about the pole by `-angle`: from inertial to Earth-fixed axes when the angle is Greenwich's.
#[inline]
pub fn turn(a: V3, angle: f64) -> V3 {
    let (s, c) = angle.sin_cos();
    [c * a[0] + s * a[1], c * a[1] - s * a[0], a[2]]
}

/// A UTC instant.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Epoch {
    /// Whole days from 1 January 2000 to the start of this day.
    pub day: i64,
    /// Seconds into the day.
    pub second: f64,
}

/// Days from 1 January 2000 to a date of the Gregorian calendar (Fliegel and Van Flandern, 1968).
fn day_number(y: i64, m: i64, d: i64) -> i64 {
    let a = (m - 14) / 12;
    (1461 * (y + 4800 + a)) / 4 + (367 * (m - 2 - 12 * a)) / 12 - (3 * ((y + 4900 + a) / 100)) / 4 + d - 32_075 - 2_451_545
}

/// The date of a day counted from 1 January 2000 (the same source).
fn date_of(day: i64) -> (i64, i64, i64) {
    let mut l = day + 2_451_545 + 68_569;
    let n = 4 * l / 146_097;
    l -= (146_097 * n + 3) / 4;
    let i = 4000 * (l + 1) / 1_461_001;
    l = l - 1461 * i / 4 + 31;
    let j = 80 * l / 2447;
    let k = j / 11;
    (100 * (n - 49) + i + k, j + 2 - 12 * k, l - 2447 * j / 80)
}

impl Epoch {
    /// Reads `2027-03-21`, `2027-03-21T12:00:00Z` or the same with parts of a second.
    pub fn parse(text: &str, name: &str) -> Answer<Self> {
        let wrong = || format!("{name} must be a UTC date such as 2027-03-21T12:00:00Z, not \"{text}\".");
        let body = text.strip_suffix('Z').or_else(|| text.strip_suffix("+00:00")).unwrap_or(text);
        let (date, clock) = body.split_once(['T', ' ']).unwrap_or((body, "00:00"));
        let whole = |s: &str| if s.bytes().all(|b| b.is_ascii_digit()) { s.parse::<i64>().map_err(|_| wrong()) } else { Err(wrong()) };
        let parts: Vec<&str> = date.split('-').collect();
        let [y, m, d] = parts[..] else { return Err(wrong()) };
        let (y, m, d) = (whole(y)?, whole(m)?, whole(d)?);
        let day = day_number(y, m, d);
        if !(1950..=2100).contains(&y) || !(1..=12).contains(&m) || date_of(day) != (y, m, d) {
            return Err(wrong());
        }
        let hms: Vec<&str> = clock.split(':').collect();
        let (h, min, s) = match hms[..] {
            [h, m] => (whole(h)?, whole(m)?, 0.0),
            [h, m, s] if s.starts_with(|c: char| c.is_ascii_digit()) => (whole(h)?, whole(m)?, s.parse::<f64>().map_err(|_| wrong())?),
            _ => return Err(wrong()),
        };
        if h > 23 || min > 59 || !(0.0..60.0).contains(&s) {
            return Err(wrong());
        }
        Ok(Self { day, second: (h * 3600 + min * 60) as f64 + s })
    }

    /// Days since noon on 1 January 2000, `t` seconds after this instant.
    pub fn j2000(&self, t: f64) -> f64 {
        self.day as f64 - 0.5 + (self.second + t) / DAY
    }

    /// The instant `t` seconds later, to the second, as text.
    pub fn text(&self, t: f64) -> String {
        let s = (self.second + t).round();
        let days = (s / DAY).floor();
        let (y, m, d) = date_of(self.day + days as i64);
        let s = (s - days * DAY) as i64;
        format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", s / 3600, s / 60 % 60, s % 60)
    }

    /// Greenwich mean sidereal angle at this instant, rad (IAU 1982, with UTC for UT1).
    pub fn greenwich(&self) -> f64 {
        let t = (self.day as f64 - 0.5) / 36_525.0;
        let midnight = 24_110.548_41 + t * (8_640_184.812_866 + t * (0.093_104 - 6.2e-6 * t));
        // 1.0027379... sidereal seconds pass in a second of mean solar time.
        let ratio = 1.002_737_909_350_795 + t * (5.900_6e-11 - 5.9e-15 * t);
        ((midnight + ratio * self.second) / DAY).rem_euclid(1.0) * TAU
    }

    /// Ascending node, rad, of an orbit that crosses the equator northward at the local mean solar time `hours`.
    pub fn node_at(&self, hours: f64) -> f64 {
        (self.greenwich() + (hours / 24.0 - self.second / DAY) * TAU).rem_euclid(TAU)
    }

    /// Local mean solar time, h, at which an orbit with this node crosses the equator northward.
    pub fn hours_at(&self, node: f64) -> f64 {
        ((node - self.greenwich()) / TAU + self.second / DAY).rem_euclid(1.0) * 24.0
    }
}

fn from_ecliptic(d: f64, lon: f64, lat: f64) -> V3 {
    let ((sl, cl), (sb, cb)) = (lon.sin_cos(), lat.sin_cos());
    let (se, ce) = (23.439 - 4e-7 * d).to_radians().sin_cos();
    [cb * cl, ce * cb * sl - se * sb, se * cb * sl + ce * sb]
}

/// From the Earth to the Sun, km, `d` days after noon on 1 January 2000 (Astronomical Almanac, 0.01 degree from 1950 to 2050).
pub fn sun(d: f64) -> V3 {
    let g = (357.528 + 0.985_600_3 * d).to_radians();
    let lon = 280.460 + 0.985_647_4 * d + 1.915 * g.sin() + 0.020 * (2.0 * g).sin();
    let r = AU * (1.000_14 - 0.016_71 * g.cos() - 0.000_14 * (2.0 * g).cos());
    from_ecliptic(d, lon.to_radians(), 0.0).map(|x| x * r)
}

/// From the Earth to the Moon, km (Montenbruck and Gill, Satellite Orbits, 3.3.2: some minutes of arc and 500 km).
pub fn moon(d: f64) -> V3 {
    let t = d / 36_525.0;
    let mean = 218.316_17 + 481_267.880_88 * t;
    // Mean anomalies of the Moon and of the Sun, distance from the node, and from the Sun.
    let [l, s, f, e] =
        [134.962_92 + 477_198.867_53 * t, 357.525_43 + 35_999.049_44 * t, 93.272_83 + 483_202.018_73 * t, 297.850_27 + 445_267.111_35 * t]
            .map(f64::to_radians);
    let sum = |rows: &[(f64, f64)], wave: fn(f64) -> f64| rows.iter().map(|(k, x)| k * wave(*x)).sum::<f64>();
    let ahead = sum(
        &[
            (22_640.0, l),
            (769.0, 2.0 * l),
            (-4_586.0, l - 2.0 * e),
            (2_370.0, 2.0 * e),
            (-668.0, s),
            (-412.0, 2.0 * f),
            (-212.0, 2.0 * (l - e)),
            (-206.0, l + s - 2.0 * e),
            (192.0, l + 2.0 * e),
            (-165.0, s - 2.0 * e),
            (148.0, l - s),
            (-125.0, e),
            (-110.0, l + s),
            (-55.0, 2.0 * (f - e)),
        ],
        f64::sin,
    );
    let second = (1.0 / 3600.0_f64).to_radians();
    let lat = sum(
        &[
            (18_520.0, f + second * (ahead + 412.0 * (2.0 * f).sin() + 541.0 * s.sin())),
            (-526.0, f - 2.0 * e),
            (44.0, l + f - 2.0 * e),
            (-31.0, f - l - 2.0 * e),
            (-25.0, f - 2.0 * l),
            (-23.0, s + f - 2.0 * e),
            (21.0, f - l),
            (11.0, f - s - 2.0 * e),
        ],
        f64::sin,
    );
    let r = sum(
        &[
            (385_000.0, 0.0),
            (-20_905.0, l),
            (-3_699.0, 2.0 * e - l),
            (-2_956.0, 2.0 * e),
            (-570.0, 2.0 * l),
            (246.0, 2.0 * (l - e)),
            (-205.0, s - 2.0 * e),
            (-171.0, l + 2.0 * e),
            (-152.0, l + s - 2.0 * e),
        ],
        f64::cos,
    );
    from_ecliptic(d, mean.to_radians() + second * ahead, second * lat).map(|x| x * r)
}

/// The Sun over a period, read from hourly values.
#[derive(Clone, Debug)]
pub struct Sun {
    from: f64,
    knots: Vec<V3>,
    /// Its light against that at one astronomical unit.
    strength: Vec<f64>,
}

const HOUR: f64 = 3600.0;

impl Sun {
    /// The Sun from `from` to `to` seconds after the epoch.
    pub fn over(epoch: &Epoch, from: f64, to: f64) -> Self {
        let count = ((to - from) / HOUR).ceil().max(1.0) as usize + 1;
        let there: Vec<V3> = (0..count).map(|k| sun(epoch.j2000(from + k as f64 * HOUR))).collect();
        let strength = there.iter().map(|&s| (AU / norm(s)).powi(2)).collect();
        Self { from, knots: there.into_iter().map(unit).collect(), strength }
    }

    /// The hour before `t`, and how far into it.
    #[inline]
    fn hour(&self, t: f64) -> (usize, f64) {
        let x = ((t - self.from) / HOUR).max(0.0);
        let k = (x as usize).min(self.knots.len() - 2);
        (k, x - k as f64)
    }

    /// Its light at `t` against that at one astronomical unit.
    #[inline]
    pub fn strength(&self, t: f64) -> f64 {
        let (k, f) = self.hour(t);
        self.strength[k] + f * (self.strength[k + 1] - self.strength[k])
    }

    /// Its direction at `t`: the straight line between two hours is 0.00001 degree off at most.
    #[inline]
    pub fn at(&self, t: f64) -> V3 {
        let (k, f) = self.hour(t);
        plus(self.knots[k], f, plus(self.knots[k + 1], -1.0, self.knots[k]))
    }
}

#[cfg(test)]
#[path = "../../../tests/sky.rs"]
mod tests;
