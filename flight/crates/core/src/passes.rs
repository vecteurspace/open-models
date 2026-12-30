//! When satellites see places, when a place has daylight, and when a satellite is in the Sun.

use crate::ground::{Abeam, Earth, Place, Sight};
use crate::orbit::Path;
use crate::search::{minus, parallel, peak, stretch, windows, Span, EDGE};
use crate::sky::{dot, norm, plus, turn, unit, Epoch, Sun, SPIN};

/// When a place has the Sun above an elevation.
#[derive(Debug)]
pub struct Daylight {
    /// The Sun.
    pub sun: Sun,
    /// Sine of the lowest elevation.
    pub sin_least: f64,
    /// The start.
    pub epoch: Epoch,
}

impl Daylight {
    /// The spans of daylight from `from` to `to`.
    pub fn spans(&self, place: &Place, [from, to]: Span) -> Vec<Span> {
        let greenwich = self.epoch.greenwich();
        let height = |t: f64| dot(turn(self.sun.at(t), greenwich + SPIN * t), place.up) - self.sin_least;
        let count = ((to - from) / 600.0).ceil().max(2.0) as usize;
        let step = (to - from) / count as f64;
        let samples: Vec<f64> = (0..=count).map(|k| height(from + k as f64 * step)).collect();
        windows(from, step, &samples, height)
    }
}

/// A place, and when a satellite sees it.
pub type Seen = (Place, Sight);

/// The moment of a pass at which the place stands straight to the side: where the satellite comes closest, for there the
/// distance no longer changes and the echo keeps its tone. None when it is on the wrong side or too near the vertical, and
/// none when the closest approach lies beyond the end of what was searched: whoever searches there finds it.
fn closest(path: &Path, place: &Place, sight: &Sight, Abeam { side, seconds }: Abeam, [from, to]: Span) -> Option<Span> {
    let (t, _) = peak(&|t| -norm(plus(path.ecef(t), -1.0, place.at)), from, to);
    let way = plus(path.ecef(t + 0.5), -1.0, path.ecef(t - 0.5));
    let inside = t - from > 0.02 && to - t > 0.02;
    // With room for the error of an edge, so that an image of just this length fits.
    let half = 0.5 * seconds + EDGE;
    (inside && sight.takes(side, place, path.ecef(t), way)).then_some([t - half, t + half])
}

/// The windows of each satellite over each place, as `[satellite][place]`, on up to eight threads.
pub fn scan(fleet: &[Path], places: &[Seen], [from, to]: Span, step: f64) -> Vec<Vec<Vec<Span>>> {
    let count = ((to - from) / step).ceil().max(2.0) as usize;
    let step = (to - from) / count as f64;
    parallel(fleet.len(), |s| {
        let way = &fleet[s].way(from, step, count);
        // The margin adds two lengths, and none changes faster than one and a half times the way over the ground.
        let most = 2.5 * way.windows(2).map(|w| norm(plus(w[1], -1.0, w[0]))).fold(0.0, f64::max);
        // For so many steps a place cannot come into view: neither the satellite gets there, nor does the turning Earth carry the
        // place to the plane of the orbit, which often takes hours.
        let away = |place: &Place, sight: &Sight| {
            let (circle, up) = (fleet[s].circle().map(|c| (c, sight.widest(place, c.0))), unit(place.at));
            move |k: usize| {
                circle.map_or(0, |((radius, over, plane), widest)| {
                    let apart = (dot(way[k], up) / radius).clamp(-1.0, 1.0).acos() - widest;
                    let aside = dot(fleet[s].normal(from + k as f64 * step), up).clamp(-1.0, 1.0).asin().abs() - widest;
                    ((apart / over).max(aside / plane) / step) as usize
                })
            }
        };
        let find = |place: &Place, sight: &Sight| {
            // Neighbours are searched together. A run of them ends where the next moments are too far from view to matter.
            let (away, mut spans, mut run, mut first) = (away(place, sight), Vec::new(), Vec::new(), 0);
            while first <= count {
                let k = first + run.len();
                run.push(sight.margin(place, way[k]));
                // Far from view, go straight to the first moment that could matter.
                let margin = run[k - first];
                let far = if margin < 0.0 { away(k).max((-margin / most) as usize) } else { 0 };
                let next = if k == count { k + 1 } else { k.saturating_add(far.max(2) - 1).min(count) };
                if k == count || next > k + 1 {
                    spans.append(&mut stretch(from, step, first, &run, |t| sight.margin(place, fleet[s].ecef(t))));
                    run.clear();
                    first = next;
                }
            }
            spans
        };
        let seen = |(place, sight): &Seen| {
            let spans = find(place, sight);
            if let Some(abeam) = sight.abeam {
                return spans.iter().filter_map(|&span| closest(&fleet[s], place, sight, abeam, span)).collect();
            }
            match sight.hole() {
                Some(hole) if !spans.is_empty() => minus(&spans, &find(place, &hole)),
                _ => spans,
            }
        };
        places.iter().map(seen).collect()
    })
}

/// The spans in which a satellite is in the Sun. `step` is a small part of its orbit.
pub fn sunlit(path: &Path, earth: Earth, sun: &Sun, [from, to]: Span, step: f64) -> Vec<Span> {
    let count = ((to - from) / step).ceil().max(2.0) as usize;
    let step = (to - from) / count as f64;
    let light = |t: f64| earth.light(path.eci(t), sun.at(t));
    let samples: Vec<f64> = (0..=count).map(|k| light(from + k as f64 * step)).collect();
    windows(from, step, &samples, light)
}

#[cfg(test)]
#[path = "../../../tests/passes.rs"]
mod tests;
