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
//! possible grazing pass shorter than the tolerance. The interpolation error also tells on which
//! side of most middles a crossing lies, without a value of `f` there ([`Bounds::halve`]).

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

    /// Bisects `[a, b]` for as long as the side of the middle that holds every crossing is known
    /// without a value of `f`.
    ///
    /// The chord stays within `M h^2 / 8` of `f`, so `f` has the sign of the chord wherever the
    /// chord is farther from zero than that. Ten nanoseconds of slope cover the rounding of `f`, and
    /// leave every possible touch to be counted.
    fn halve(self, mut a: f64, fa: f64, mut b: f64, fb: f64) -> (f64, f64) {
        let h = b - a;
        let zero = a + h * fa / (fa - fb);
        let reach = h * (self.curvature * h * h / 8.0 + self.slope * 1.0e-8) / (fa - fb).abs();
        while b - a > ACCESS_TOLERANCE_S {
            let m = 0.5 * (a + b);
            if m < zero - reach {
                a = m;
            } else if m > zero + reach {
                b = m;
            } else {
                break;
            }
        }
        (a, b)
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
        let (from, to) = self.bounds.halve(a, fa, b, fb);
        if to - from < b - a {
            return self.refine(from, (self.f)(from), to, (self.f)(to));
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
    use crate::orbit::{walker, Pattern, Perturbation, WalkerConfig};
    use crate::site::Motion;
    use crate::units::{Kilometres, Radians};
    use std::cell::Cell;

    /// The same search with a value of `f` at every step and in every middle.
    fn plain(f: &dyn Fn(f64) -> f64, bounds: Bounds, [a, fa, b, fb]: [f64; 4], roots: &mut Vec<f64>, unresolved: &mut u32) {
        let same_sign = (fa >= 0.0) == (fb >= 0.0);
        if same_sign && bounds.excludes(fa, fb, b - a) {
            return;
        }
        if b - a <= ACCESS_TOLERANCE_S {
            if same_sign {
                *unresolved += 1;
            } else {
                roots.push(a + (b - a) * fa / (fa - fb));
            }
            return;
        }
        let m = 0.5 * (a + b);
        let fm = f(m);
        plain(f, bounds, [a, fa, m, fm], roots, unresolved);
        plain(f, bounds, [m, fm, b, fb], roots, unresolved);
    }

    /// Checks that both searches return the same bits. Counts the crossings with the ends in view, and the
    /// values of `f` that each search needed inside the steps.
    fn compare(f: &dyn Fn(f64) -> f64, times: &[f64], bounds: Bounds) -> [usize; 3] {
        let count = Cell::new(0);
        let inside = |t: f64| {
            count.set(count.get() + 1);
            f(t)
        };
        let (found, unresolved) = certified_windows(&inside, times, &|k| f(times[k]), bounds);
        let quick = count.replace(0);
        let (mut roots, mut touches) = (Vec::new(), 0);
        for w in times.windows(2) {
            plain(&inside, bounds, [w[0], f(w[0]), w[1], f(w[1])], &mut roots, &mut touches);
        }
        let full = count.get();
        let ends = [(f(times[0]) >= 0.0).then(|| times[0]), (f(times[times.len() - 1]) >= 0.0).then(|| times[times.len() - 1])];
        let expected: Vec<f64> = ends[0].into_iter().chain(roots).chain(ends[1]).collect();
        assert_eq!(found.iter().flat_map(|w| [w.start, w.end]).collect::<Vec<_>>(), expected);
        assert_eq!(unresolved, touches);
        [expected.len(), quick, full]
    }

    #[test]
    fn a_crossing_at_the_steepest_slope_is_never_skipped() {
        // Rises and falls as fast as the bound allows, and stays above zero for less than half a step.
        let f = |t: f64| 0.2 - (t.rem_euclid(14.6) - 7.3).abs();
        let times = grid(Span { start: 0.0, end: 500.0, step: 1.0 });
        assert_eq!(compare(&f, &times, Bounds { slope: 1.001, curvature: 1e9 })[0], 68);
    }

    #[test]
    fn a_crossing_on_the_strongest_curve_keeps_its_side_of_the_middle() {
        // Each parabola bends as much as the bound allows and crosses zero just beyond the middle of a step.
        let times = grid(Span { start: 0.0, end: 300.0, step: 30.0 });
        for c in [15.000_1, 15.01, 15.3, 14.999_9, 14.7] {
            for start in [0.0, 90.0, 270.0] {
                for sign in [1.0, -1.0] {
                    let f = |t: f64| sign * 0.5 * ((t - start).powi(2) - c * c);
                    compare(&f, &times, Bounds { slope: 300.0, curvature: 1.0 });
                }
            }
        }
    }

    #[test]
    fn a_crossing_in_the_exact_middle_is_not_lost_to_rounding() {
        let times = [299_970.0, 300_000.0];
        for k in 1..200 {
            let k = f64::from(k);
            let (slope, middle) = (0.005 * k, times[0] + 30.0 * (k % 64.0) / 64.0);
            assert_eq!(compare(&|t| slope * t - slope * middle, &times, Bounds { slope: 1.0, curvature: 0.0 })[0], 2);
        }
    }

    #[test]
    fn real_passes_keep_every_bit_with_half_of_the_values() {
        let angle = |degrees: f64| Radians::from_degrees(degrees).unwrap();
        let times = grid(Span { start: 0.0, end: 86_400.0, step: 30.0 });
        let mut totals = [0; 3];
        for k in 0..60 {
            let k = f64::from(k);
            let config = WalkerConfig {
                pattern: Pattern::Delta,
                satellites: 1,
                planes: 1,
                phasing: 0,
                altitude: Kilometres::new(350.0 + 25.0 * k).unwrap(),
                inclination: angle(3.0 * k),
                raan0: angle(0.0),
                arg_lat0: angle(7.0 * k),
                perturbation: Perturbation::J2Secular,
            };
            let orbit = walker(&config).remove(0).orbit;
            let site = Site::new(angle(1.4 * k - 42.0), angle(5.0 * k), Motion::GreatCircle { course: angle(6.0 * k), speed_kn: k / 2.0 });
            let cos_limit = coverage_half_angle(orbit.radius_km(), angle(k / 4.0).get()).cos();
            let (along, plane) = orbit.rate_parts();
            let bounds = Bounds::for_motion(along, plane, site.angular_speed());
            let counts = compare(&|t| dot(orbit.unit_ecef(t), site.unit_ecef(t)) - cos_limit, &times, bounds);
            totals = [0, 1, 2].map(|i| totals[i] + counts[i]);
        }
        let [found, quick, full] = totals;
        assert!(found > 500 && 2 * quick < full, "{totals:?}");
    }
}
