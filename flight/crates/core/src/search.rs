//! When a smooth function of time is positive, from even samples and then the function itself.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

/// From and to, in seconds.
pub type Span = [f64; 2];

/// How close a found edge is, s.
pub const EDGE: f64 = 1e-3;

/// Where `f` changes sign between `a` and `b`, which lie on both sides (Illinois rule, kept inside its bracket).
fn root(f: &impl Fn(f64) -> f64, mut a: f64, mut fa: f64, mut b: f64, mut fb: f64) -> f64 {
    for _ in 0..60 {
        if (b - a).abs() < EDGE {
            break;
        }
        // Never closer to an end than a third of the tolerance, so that both ends move.
        let guard = EDGE / 3.0 / (b - a).abs();
        let x = a + (b - a) * (fa / (fa - fb)).clamp(guard, 1.0 - guard);
        let fx = f(x);
        if (fx > 0.0) == (fb > 0.0) {
            (b, fb) = (x, fx);
            fa *= 0.5;
        } else {
            (a, fa) = (b, fb);
            (b, fb) = (x, fx);
        }
    }
    0.5 * (a + b)
}

/// Where `f` is greatest between `a` and `b`, by the golden section, to a hundredth of a second.
pub fn peak(f: &impl Fn(f64) -> f64, mut a: f64, mut b: f64) -> (f64, f64) {
    const G: f64 = 0.618_033_988_749_894_9;
    let (mut x, mut y) = (b - G * (b - a), a + G * (b - a));
    let (mut fx, mut fy) = (f(x), f(y));
    while b - a > 0.01 {
        if fx > fy {
            (b, y, fy) = (y, x, fx);
            x = b - G * (b - a);
            fx = f(x);
        } else {
            (a, x, fx) = (x, y, fy);
            y = a + G * (b - a);
            fy = f(y);
        }
    }
    if fx > fy {
        (x, fx)
    } else {
        (y, fy)
    }
}

/// The spans in which `f` is positive. `samples[k]` is `f(from + k step)`. A span, or a break in one, that fits between two
/// samples is found by its own peak. A span cut by the first or the last sample ends there.
pub fn windows(from: f64, step: f64, samples: &[f64], f: impl Fn(f64) -> f64) -> Vec<Span> {
    stretch(from, step, 0, samples, f)
}

/// The same where the samples begin with the one at `from + first step`.
pub fn stretch(from: f64, step: f64, first: usize, samples: &[f64], f: impl Fn(f64) -> f64) -> Vec<Span> {
    let at = |k: usize| from + (first + k) as f64 * step;
    let mut found = Vec::new();
    let mut open = (samples[0] > 0.0).then_some(at(0));
    let mut cross = |t: f64, rises: bool| {
        if rises {
            open = Some(t);
        } else if let Some(start) = open.take() {
            found.push([start, t]);
        }
    };
    for k in 1..samples.len() {
        let (a, b) = (samples[k - 1], samples[k]);
        if (a > 0.0) != (b > 0.0) {
            cross(root(&f, at(k - 1), a, at(k), b), b > 0.0);
        }
        let Some(&c) = samples.get(k + 1) else { continue };
        let up = b > 0.0;
        // An extreme on the wrong side of zero that may reach across it: its samples rise by an eighth of their second
        // difference on a parabola, and four times that covers a sharper top.
        let sign = if up { -1.0 } else { 1.0 };
        let (sa, sb, sc) = (sign * a, sign * b, sign * c);
        let rise = 0.5 * (2.0 * sb - sa - sc);
        if sb >= sa && sb > sc && (a > 0.0) == up && (c > 0.0) == up && rise.is_finite() && sb + rise > 0.0 {
            let (t, top) = peak(&|t| sign * f(t), at(k - 1), at(k + 1));
            if top > 0.0 {
                cross(root(&f, at(k - 1), a, t, sign * top), !up);
                cross(root(&f, t, sign * top, at(k + 1), c), up);
            }
        }
    }
    cross(at(samples.len() - 1), false);
    found
}

/// The parts common to two ordered lists.
pub fn both(a: &[Span], b: &[Span]) -> Vec<Span> {
    let (mut i, mut j, mut out) = (0, 0, Vec::new());
    while i < a.len() && j < b.len() {
        let (from, to) = (a[i][0].max(b[j][0]), a[i][1].min(b[j][1]));
        if from < to {
            out.push([from, to]);
        }
        if a[i][1] < b[j][1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    out
}

/// The spans joined where they touch or overlap, in order.
pub fn union(mut spans: Vec<Span>) -> Vec<Span> {
    spans.sort_unstable_by(|a, b| a[0].total_cmp(&b[0]));
    let mut out: Vec<Span> = Vec::new();
    for s in spans {
        match out.last_mut() {
            Some(last) if s[0] <= last[1] => last[1] = last[1].max(s[1]),
            _ => out.push(s),
        }
    }
    out
}

/// What `spans` leave of the period.
pub fn rest([from, to]: Span, spans: &[Span]) -> Vec<Span> {
    let mut out = Vec::new();
    let mut at = from;
    for s in spans {
        if s[0] > at {
            out.push([at, s[0].min(to)]);
        }
        at = at.max(s[1]);
    }
    if at < to {
        out.push([at, to]);
    }
    out.retain(|s| s[1] > s[0]);
    out
}

/// The spans without the parts that `holes` cover. Where both end at the same moment, each edge has its own small error:
/// a rest shorter than both errors is none.
pub fn minus(spans: &[Span], holes: &[Span]) -> Vec<Span> {
    spans.iter().flat_map(|&s| rest(s, holes)).filter(|s| s[1] - s[0] > 2.0 * EDGE).collect()
}

/// Total length.
pub fn length(spans: &[Span]) -> f64 {
    spans.iter().fold(0.0, |sum, s| sum + s[1] - s[0])
}

/// `work(0..count)` in order, on up to eight threads. The numbers do not depend on how many there are.
/// Where none may start, `VECTEUR_THREADS` says 1: a system keeps 8 MB for each one that it refuses.
pub fn parallel<T: Send>(count: usize, work: impl Fn(usize) -> T + Sync) -> Vec<T> {
    let most = std::env::var("VECTEUR_THREADS").ok().and_then(|n| n.parse().ok()).unwrap_or(8);
    shared(thread::available_parallelism().map_or(1, usize::from).min(most), count, work)
}

/// The same with a number of threads. The calling one always takes part, so a system that refuses new ones only makes it slower.
fn shared<T: Send>(threads: usize, count: usize, work: impl Fn(usize) -> T + Sync) -> Vec<T> {
    let next = AtomicUsize::new(0);
    let run = || {
        let mut mine = Vec::new();
        loop {
            let k = next.fetch_add(1, Ordering::Relaxed);
            if k >= count {
                return mine;
            }
            mine.push((k, work(k)));
        }
    };
    let mut parts: Vec<(usize, T)> = thread::scope(|scope| {
        let helpers: Vec<_> = (1..threads.min(count)).map_while(|_| thread::Builder::new().spawn_scoped(scope, run).ok()).collect();
        let mut all = run();
        for helper in helpers {
            all.extend(helper.join().unwrap_or_else(|stop| std::panic::resume_unwind(stop)));
        }
        all
    });
    parts.sort_unstable_by_key(|(k, _)| *k);
    parts.into_iter().map(|(_, t)| t).collect()
}

#[cfg(test)]
#[path = "../../../tests/search.rs"]
mod tests;
