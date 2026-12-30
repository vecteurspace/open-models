//! A long series kept as few points: every turn stays, and between two points the straight line is close enough.

use serde_json::{json, Value};

/// The series so far.
#[derive(Debug)]
pub struct Trace {
    close: f64,
    kept: Vec<[f64; 2]>,
    last: [f64; 2],
    /// The slopes from the last kept point that pass close to every point since.
    slopes: [f64; 2],
}

impl Trace {
    /// Starts at a first point. A point left out is within `close` of the line.
    pub fn new(at: f64, value: f64, close: f64) -> Self {
        Self { close, kept: vec![[at, value]], last: [at, value], slopes: [0.0; 2] }
    }

    /// Adds a point. Two at one moment are a jump, and both stay.
    pub fn push(&mut self, at: f64, value: f64) {
        let [t0, v0] = self.kept[self.kept.len() - 1];
        let [t1, v1] = self.last;
        let point = [at, value];
        if at - t1 < 1e-9 {
            if (value - v1).abs() > 0.0 {
                self.keep();
                self.last = point;
                self.keep();
            }
            return;
        }
        let around = [value - self.close, value, value + self.close];
        let toward = |from: [f64; 2]| around.map(|v| (v - from[1]) / (at - from[0]));
        if t1 > t0 {
            let (before, after) = (v1 - v0, value - v1);
            let turns = before * after < 0.0 || (before.abs() > 0.0) != (after.abs() > 0.0);
            let [low, slope, high] = toward([t0, v0]);
            if !turns && (self.slopes[0]..=self.slopes[1]).contains(&slope) {
                self.slopes = [self.slopes[0].max(low), self.slopes[1].min(high)];
                self.last = point;
                return;
            }
            self.keep();
        }
        let [low, _, high] = toward([t1, v1]);
        self.slopes = [low, high];
        self.last = point;
    }

    fn keep(&mut self) {
        if self.last[0] > self.kept[self.kept.len() - 1][0] || (self.last[1] - self.kept[self.kept.len() - 1][1]).abs() > 0.0 {
            self.kept.push(self.last);
        }
    }

    /// `[[t, value], ...]`.
    pub fn done(mut self) -> Value {
        self.keep();
        json!(self.kept)
    }
}

#[cfg(test)]
#[path = "../../../tests/trace.rs"]
mod tests;
