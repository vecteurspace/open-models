//! Calendar epoch, low-precision Sun direction and the cylindrical Earth shadow.
//!
//! Sun: U.S. Naval Observatory / Astronomical Almanac low-precision formulas (stated accuracy
//! about 0.01 degree between 1950 and 2050). UTC is used for TT (69 s, a 0.001 degree Sun
//! motion, is below that accuracy). Frame: mean equator and equinox of date, treated as the
//! same inertial frame as the orbit elements at this fidelity.

use crate::constants::EARTH_RADIUS;

/// A UTC calendar instant parsed from `YYYY-MM-DDTHH:MM:SSZ`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Epoch {
    /// Calendar year.
    pub year: i32,
    /// Month 1-12.
    pub month: u32,
    /// Day of month.
    pub day: u32,
    /// Hour 0-23.
    pub hour: u32,
    /// Minute 0-59.
    pub minute: u32,
    /// Second 0-59 (no leap seconds).
    pub second: u32,
}

fn is_leap(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap(year) => 29,
        _ => 28,
    }
}

impl Epoch {
    /// Strict parse; any other layout is an error.
    pub fn parse(text: &str) -> Result<Self, String> {
        let b = text.as_bytes();
        let layout_ok = b.len() == 20
            && b[4] == b'-'
            && b[7] == b'-'
            && b[10] == b'T'
            && b[13] == b':'
            && b[16] == b':'
            && b[19] == b'Z'
            && [0, 1, 2, 3, 5, 6, 8, 9, 11, 12, 14, 15, 17, 18].iter().all(|&i| b[i].is_ascii_digit());
        if !layout_ok {
            return Err(format!("expected YYYY-MM-DDTHH:MM:SSZ, got {text:?}"));
        }
        let field = |from: usize, to: usize| text[from..to].parse::<u32>().map_err(|e| e.to_string());
        let year = i32::try_from(field(0, 4)?).map_err(|e| e.to_string())?;
        let epoch =
            Self { year, month: field(5, 7)?, day: field(8, 10)?, hour: field(11, 13)?, minute: field(14, 16)?, second: field(17, 19)? };
        if !(1..=12).contains(&epoch.month)
            || epoch.day == 0
            || epoch.day > days_in_month(year, epoch.month)
            || epoch.hour > 23
            || epoch.minute > 59
            || epoch.second > 59
        {
            return Err(format!("not a calendar instant: {text:?}"));
        }
        Ok(epoch)
    }

    /// Julian date (Vallado, Fundamentals of Astrodynamics and Applications, Algorithm 14,
    /// valid 1900-2100).
    pub fn julian_date(&self) -> f64 {
        let y = f64::from(self.year);
        let m = f64::from(self.month);
        let whole = 367.0 * y - (7.0 * (y + ((m + 9.0) / 12.0).floor()) / 4.0).floor()
            + (275.0 * m / 9.0).floor()
            + f64::from(self.day)
            + 1_721_013.5;
        let frac = ((f64::from(self.second) / 60.0 + f64::from(self.minute)) / 60.0 + f64::from(self.hour)) / 24.0;
        whole + frac
    }

    /// Days elapsed since J2000.0 (2000-01-01 12:00).
    pub fn days_since_j2000(&self) -> f64 {
        self.julian_date() - 2_451_545.0
    }
}

/// Unit vector from the Earth to the Sun at `d` days after J2000.0.
pub fn sun_direction(d: f64) -> [f64; 3] {
    let mean_lon = (280.460 + 0.985_647_4 * d).to_radians();
    let mean_anom = (357.528 + 0.985_600_3 * d).to_radians();
    let ecl_lon = mean_lon + 1.915_f64.to_radians() * mean_anom.sin() + 0.020_f64.to_radians() * (2.0 * mean_anom).sin();
    let obliquity = (23.439 - 0.000_000_4 * d).to_radians();
    let (sl, cl) = ecl_lon.sin_cos();
    [cl, obliquity.cos() * sl, obliquity.sin() * sl]
}

/// Earth-Sun distance in astronomical units at `d` days after J2000.0 (same low-precision
/// source: R = 1.00014 - 0.01671 cos g - 0.00014 cos 2g).
pub fn sun_distance_au(d: f64) -> f64 {
    let g = (357.528 + 0.985_600_3 * d).to_radians();
    1.000_14 - 0.016_71 * g.cos() - 0.000_14 * (2.0 * g).cos()
}

/// Ecliptic longitude of the Sun in degrees [0, 360) at `d` days after J2000.0.
pub fn sun_ecliptic_longitude_deg(d: f64) -> f64 {
    let s = sun_direction(d);
    let obliquity = (23.439 - 0.000_000_4 * d).to_radians();
    // Rotate back to the ecliptic: y_ecl = y cos(eps) + z sin(eps).
    let y_ecl = s[1] * obliquity.cos() + s[2] * obliquity.sin();
    y_ecl.atan2(s[0]).to_degrees().rem_euclid(360.0)
}

/// True when `r` lies inside the cylindrical umbra behind the Earth (no penumbra).
pub fn in_cylindrical_shadow(r: [f64; 3], sun: [f64; 3]) -> bool {
    let along = r[0] * sun[0] + r[1] * sun[1] + r[2] * sun[2];
    if along >= 0.0 {
        return false;
    }
    let perp2 = r[0] * r[0] + r[1] * r[1] + r[2] * r[2] - along * along;
    perp2 < EARTH_RADIUS * EARTH_RADIUS
}
