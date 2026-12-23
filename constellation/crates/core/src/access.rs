//! Access windows between satellites and ground sites from a certified search.
//!
//! Visibility is `f(t) = s(t)·g(t) - cos(lambda) >= 0`, with `s`, `g` Earth-fixed unit vectors
//! and `lambda` the coverage half-angle. With `A` and `K` the angular-speed bounds of the
//! satellite and the site, `|f'| <= L = A + K` and `|f''| <= M = L^2 + a b / 4`, where `A = a + b`
//! splits into the rate along the orbit and the rate of the orbit plane relative to the Earth
//! (derivation at [`Bounds::for_motion`]). An interval `[a, b]` whose end
//! values share a sign cannot contain a crossing when `|fa| + |fb| > L (b - a)` (slope bound,
//! decisive at coarse scales) or `min(|fa|, |fb|) > M (b - a)^2 / 8` (interpolation-error bound,
//! decisive next to a crossing). Other intervals are bisected to the tolerance; a same-sign
//! interval that neither bound excludes at the tolerance is counted as an unresolved touch, a
//! possible grazing pass shorter than the tolerance.

use crate::constants::ACCESS_TOLERANCE_S;
use crate::orbit::{coverage_half_angle, Satellite};
use crate::site::Site;

/// A closed visibility interval in seconds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Window {
    /// Acquisition time.
    pub start: f64,
    /// Loss time.
    pub end: f64,
}

impl Window {
    /// Duration in seconds.
    pub fn duration(self) -> f64 {
        self.end - self.start
    }
}

/// One satellite in view of one site.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Contact {
    /// Index of the satellite.
    pub sat: usize,
    /// Visibility interval.
    pub window: Window,
}

/// A site and its elevation mask (rad).
#[derive(Clone, Debug, PartialEq)]
pub struct Station {
    /// Position and motion.
    pub site: Site,
    /// Minimum elevation.
    pub mask: f64,
}

/// Search span and base step, seconds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Span {
    /// First instant.
    pub start: f64,
    /// Last instant.
    pub end: f64,
    /// Base sampling step (the search refines below it).
    pub step: f64,
}

/// Contacts for every station, each list sorted by acquisition time then satellite.
#[derive(Clone, Debug, PartialEq)]
pub struct AccessTable {
    /// Contacts per station, in station order.
    pub per_station: Vec<Vec<Contact>>,
    /// Same-sign touches shorter than the tolerance that the search could not resolve.
    pub unresolved_touches: u32,
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// Uniform grid with exact end points.
pub fn grid(span: Span) -> Vec<f64> {
    let intervals = ((span.end - span.start) / span.step).ceil().max(1.0) as usize;
    (0..=intervals).map(|k| span.start + (span.end - span.start) * k as f64 / intervals as f64).collect()
}

/// Bounds on the first and second time derivative of a visibility function.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bounds {
    /// Upper bound of `|f'|`.
    pub slope: f64,
    /// Upper bound of `|f''|`.
    pub curvature: f64,
}

impl Bounds {
    /// Bounds for a satellite direction turning at `along` about the orbit normal and at
    /// `plane` about the pole, seen from a site moving at most at `site` along a great circle,
    /// with a relative safety factor against rounding.
    ///
    /// The satellite's angular velocity is `w = along h + plane_signed z`, so `|s'| <= a + b`
    /// (`a = along`, `b = plane`). Its derivative `w' = along h'` has `|h'| = b sin i`, so
    /// `|s''| <= |w'| + |w|^2 <= a b sin i + a^2 + b^2 + 2 a b |cos i| <= (a + b)^2 + a b / 4`,
    /// because `2 |cos i| + sin i <= sqrt(5) < 2.25`. A site on a great circle has `|g'| = k`
    /// and `|g''| = k^2`, so `|f''| <= |s''| + 2 |s'| |g'| + |g''| <= (a + b + k)^2 + a b / 4`.
    pub fn for_motion(along: f64, plane: f64, site: f64) -> Self {
        let rate = along + plane + site;
        Self { slope: rate * 1.001, curvature: (rate * rate + along * plane / 4.0) * 1.002 }
    }

    /// True when a same-sign interval of width `h` provably holds no crossing.
    fn excludes(self, fa: f64, fb: f64, h: f64) -> bool {
        fa.abs() + fb.abs() > self.slope * h || fa.abs().min(fb.abs()) > self.curvature * h * h / 8.0
    }
}

struct Refiner<'a> {
    f: &'a dyn Fn(f64) -> f64,
    bounds: Bounds,
    roots: Vec<f64>,
    unresolved: u32,
}

impl Refiner<'_> {
    fn refine(&mut self, a: f64, fa: f64, b: f64, fb: f64) {
        let same_sign = (fa >= 0.0) == (fb >= 0.0);
        if same_sign && self.bounds.excludes(fa, fb, b - a) {
            return;
        }
        if b - a <= ACCESS_TOLERANCE_S {
            if same_sign {
                self.unresolved += 1;
            } else {
                self.roots.push(a + (b - a) * fa / (fa - fb));
            }
            return;
        }
        let m = 0.5 * (a + b);
        let fm = (self.f)(m);
        self.refine(a, fa, m, fm);
        self.refine(m, fm, b, fb);
    }
}

/// Windows where `f >= 0`, on a uniform grid with `sample(k) = f(times[k])`.
///
/// `n` steps after a sample `|fa| >= n L h`, the slope bound still excludes a crossing, so the
/// search goes straight there. It returns what a visit to every step would return.
pub fn certified_windows(f: &dyn Fn(f64) -> f64, times: &[f64], sample: &dyn Fn(usize) -> f64, bounds: Bounds) -> (Vec<Window>, u32) {
    let mut refiner = Refiner { f, bounds, roots: Vec::new(), unresolved: 0 };
    let last = times.len() - 1;
    let step_bound = bounds.slope * (times[1] - times[0]);
    let mut value = sample(0);
    let mut open = (value >= 0.0).then(|| times[0]);
    let mut k = 0;
    while k < last {
        let clear = (value.abs() / step_bound) as usize;
        let next = (k + clear.max(1)).min(last);
        let ahead = sample(next);
        if clear == 0 {
            refiner.refine(times[k], value, times[next], ahead);
        }
        (k, value) = (next, ahead);
    }
    let mut windows = Vec::new();
    for root in refiner.roots {
        match open.take() {
            Some(start) => windows.push(Window { start, end: root }),
            None => open = Some(root),
        }
    }
    if let (Some(start), Some(&end)) = (open, times.last()) {
        windows.push(Window { start, end });
    }
    (windows, refiner.unresolved)
}

/// Access windows of every satellite over every station.
pub fn access_table(satellites: &[Satellite], stations: &[Station], span: Span) -> AccessTable {
    let times = grid(span);
    let mut per_station: Vec<Vec<Contact>> = vec![Vec::new(); stations.len()];
    let mut unresolved_touches = 0;
    for (index, sat) in satellites.iter().enumerate() {
        let orbit = &sat.orbit;
        let sat_grid: Vec<[f64; 3]> = times.iter().map(|&t| orbit.unit_ecef(t)).collect();
        for (station, contacts) in stations.iter().zip(per_station.iter_mut()) {
            let cos_limit = coverage_half_angle(orbit.radius_km(), station.mask).cos();
            let site = &station.site;
            let f = |t: f64| dot(orbit.unit_ecef(t), site.unit_ecef(t)) - cos_limit;
            let sample = |k: usize| dot(sat_grid[k], site.unit_ecef(times[k])) - cos_limit;
            let (along, plane) = orbit.rate_parts();
            let bounds = Bounds::for_motion(along, plane, site.angular_speed());
            let (windows, unresolved) = certified_windows(&f, &times, &sample, bounds);
            unresolved_touches += unresolved;
            contacts.extend(windows.into_iter().map(|window| Contact { sat: index, window }));
        }
    }
    for contacts in &mut per_station {
        contacts.sort_by(|a, b| a.window.start.total_cmp(&b.window.start).then(a.sat.cmp(&b.sat)));
    }
    AccessTable { per_station, unresolved_touches }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_crossing_at_the_steepest_slope_is_never_skipped() {
        // Rises and falls as fast as the bound allows, and stays above zero for less than half a step.
        let f = |t: f64| 0.2 - (t.rem_euclid(14.6) - 7.3).abs();
        let times = grid(Span { start: 0.0, end: 500.0, step: 1.0 });
        let bounds = Bounds { slope: 1.001, curvature: 1e9 };
        let (found, unresolved) = certified_windows(&f, &times, &|k| f(times[k]), bounds);
        let mut every_step = Refiner { f: &f, bounds, roots: Vec::new(), unresolved: 0 };
        for w in times.windows(2) {
            every_step.refine(w[0], f(w[0]), w[1], f(w[1]));
        }
        assert_eq!(found.len(), 34);
        assert_eq!(found.iter().flat_map(|w| [w.start, w.end]).collect::<Vec<_>>(), every_step.roots);
        assert_eq!(unresolved, every_step.unresolved);
    }
}
