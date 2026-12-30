//! Light, images, contacts, power and data stepped together, first in first out.
//!
//! Between two edges every rate is constant, so each stretch is exact: only the elevation, for a rate that depends on it, and
//! the angle of a fixed array are taken in the middle of a step.

use crate::orbit::Path;
use crate::search::Span;
use crate::sky::{dot, Sun, V3};
use crate::trace::Trace;
use std::collections::VecDeque;

/// Watts and hours. An absent battery holds nothing.
#[derive(Clone, Copy, Debug)]
pub struct Power {
    /// Full power of the array at one astronomical unit, W.
    pub array_w: f64,
    /// Where a fixed array looks: forward, left, up. None follows the Sun.
    pub normal: Option<V3>,
    /// Always on, while imaging, while sending, W.
    pub loads_w: [f64; 3],
    /// Capacity, Wh.
    pub battery_wh: f64,
    /// Share of the energy put in that comes out.
    pub efficiency: f64,
    /// Share at the start.
    pub start: f64,
}

/// A stretch with one station.
#[derive(Clone, Copy, Debug)]
pub struct Contact {
    /// When.
    pub span: Span,
    /// Its number.
    pub station: usize,
}

/// An image that can be taken.
#[derive(Clone, Copy, Debug)]
pub struct Image {
    /// When.
    pub span: Span,
    /// Its size.
    pub gb: f64,
}

/// What a satellite has to do.
#[derive(Debug)]
pub struct Task<'a> {
    /// Length, step and orbit, s.
    pub period: f64,
    /// Step, s.
    pub step: f64,
    /// Time of one orbit, s.
    pub orbit: f64,
    /// In the Sun.
    pub lit: &'a [Span],
    /// One after the other.
    pub contacts: &'a [Contact],
    /// One after the other.
    pub images: &'a [Image],
    /// A payload that works evenly: share of the time, and GB made in each second of work.
    pub even: Option<[f64; 2]>,
    /// Its power.
    pub power: Power,
    /// Recorder size and start, GB.
    pub recorder: [f64; 2],
    /// Where it is, for a fixed array.
    pub path: &'a Path,
    /// The Sun.
    pub sun: &'a Sun,
}

/// A piece of data: the image or the stretch of even work that made it.
#[derive(Clone, Copy, Debug)]
pub struct Piece {
    /// Number of the image, if it is one.
    pub image: Option<usize>,
    /// When it was made.
    pub at: f64,
    ready: f64,
    left: f64,
    /// When its last bit came down, and the contact.
    pub down: Option<(f64, usize)>,
}

/// What became of it. Every worst value has its moment.
#[derive(Debug, Default)]
pub struct Outcome {
    /// Lowest share of the battery, and when.
    pub lowest: [f64; 2],
    /// Time with an empty battery, s.
    pub empty_s: f64,
    /// Wh: array, spilled, loads asked, losses, not served, added to the battery.
    pub energy: [f64; 6],
    /// What each whole orbit would add to a battery without limits, Wh.
    pub orbits: Vec<f64>,
    /// Data that came down or still waits, in order.
    pub pieces: Vec<Piece>,
    /// Images without room.
    pub refused: Vec<usize>,
    /// GB: taken, delivered, left, refused.
    pub data: [f64; 4],
    /// Least free room, GB, and when.
    pub room: [f64; 2],
    /// GB and seconds of sending, by contact.
    pub sent: Vec<[f64; 2]>,
    /// Battery share, thinned.
    pub battery: Option<Trace>,
    /// Recorder GB, thinned.
    pub recorder: Option<Trace>,
}

fn active<T>(list: &[T], next: &mut usize, at: f64, span: impl Fn(&T) -> Span) -> Option<usize> {
    while *next < list.len() && span(&list[*next])[1] <= at {
        *next += 1;
    }
    (*next < list.len() && span(&list[*next])[0] <= at).then_some(*next)
}

/// Runs the period. `rate` gives Mbit/s in a contact at a moment.
pub fn serve(task: &Task, rate: impl Fn(&Contact, f64) -> f64) -> Outcome {
    let p = &task.power;
    let mut edges: Vec<f64> = task.lit.iter().flatten().copied().collect();
    edges.extend(task.contacts.iter().flat_map(|c| c.span));
    edges.extend(task.images.iter().flat_map(|i| i.span));
    edges.extend((1..=(task.period / task.orbit) as usize).map(|k| k as f64 * task.orbit));
    edges.push(task.period);
    edges.sort_unstable_by(f64::total_cmp);

    let (mut level, capacity) = (p.battery_wh * p.start, p.battery_wh);
    let [gb_max, mut gb] = task.recorder;
    let mut out = Outcome {
        lowest: [p.start, 0.0],
        orbits: vec![0.0; (task.period / task.orbit) as usize],
        data: [gb, 0.0, 0.0, 0.0],
        room: [gb_max - gb, 0.0],
        sent: vec![[0.0; 2]; task.contacts.len()],
        ..Outcome::default()
    };
    let mut battery = Trace::new(0.0, p.start, 0.002);
    let mut recorder = Trace::new(0.0, gb, 0.002 * if gb_max.is_finite() { gb_max } else { gb.max(1.0) });
    // Data still being made, data ready to go, and how much of that there is.
    let (mut making, mut ready, mut stock) = (VecDeque::new(), VecDeque::new(), gb);
    if gb > 0.0 {
        ready.push_back(Piece { image: None, at: 0.0, ready: 0.0, left: gb, down: None });
    }
    let (mut lit_at, mut contact_at, mut image_at, mut asked) = (0, 0, 0, 0);
    let (mut edge, mut grid, mut t) = (0, 1.0, 0.0);
    let mut busy = 0.0;
    while t < task.period {
        while edges[edge] <= t {
            edge += 1;
        }
        while grid * task.step <= t {
            grid += 1.0;
        }
        // Images are asked for in order: an image takes its room when it begins.
        while asked < task.images.len() && task.images[asked].span[0] <= t {
            let image = task.images[asked];
            if gb + image.gb <= gb_max + 1e-9 {
                gb += image.gb;
                out.data[0] += image.gb;
                busy = image.span[1];
                recorder.push(t, gb);
                if gb_max - gb < out.room[0] {
                    out.room = [gb_max - gb, t];
                }
                let middle = 0.5 * (image.span[0] + image.span[1]);
                making.push_back(Piece { image: Some(asked), at: middle, ready: image.span[1], left: image.gb, down: None });
            } else {
                out.refused.push(asked);
                out.data[3] += image.gb;
            }
            asked += 1;
        }
        while making.front().is_some_and(|piece: &Piece| piece.ready <= t) {
            if let Some(piece) = making.pop_front() {
                stock += piece.left;
                ready.push_back(piece);
            }
        }

        let mut end = edges[edge].min(grid * task.step);
        let whole = end;
        let middle = 0.5 * (t + end);
        let contact = active(task.contacts, &mut contact_at, middle, |c| c.span);
        let speed = if ready.is_empty() { 0.0 } else { contact.map_or(0.0, |c| rate(&task.contacts[c], middle) / 8000.0) };
        if speed > 0.0 {
            // The stretch ends early when the last bit is gone.
            let last_bit = t + stock / speed;
            end = end.min(last_bit.max(t + 1e-6));
            let empties = end < whole;
            let mut budget = if empties { stock } else { speed * (end - t) };
            gb = (gb - budget).max(0.0);
            stock -= budget;
            out.data[1] += budget;
            let sent = &mut out.sent[contact.unwrap_or(0)];
            *sent = [sent[0] + budget, sent[1] + end - t];
            let full = budget;
            while let Some(first) = ready.front_mut() {
                if !empties && first.left > budget + 1e-12 {
                    first.left -= budget;
                    break;
                }
                budget = (budget - first.left).max(0.0);
                first.down = Some((t + (full - budget) / speed, contact.unwrap_or(0)));
                first.left = 0.0;
                out.pieces.extend(ready.pop_front());
            }
            if ready.is_empty() {
                stock = 0.0;
            }
        }

        // Power.
        let hours = (end - t) / 3600.0;
        let sunny = active(task.lit, &mut lit_at, middle, |s| *s).is_some();
        let facing = match p.normal {
            _ if !sunny => 0.0,
            None => 1.0,
            Some(n) => {
                let [ahead, left, up] = task.path.axes(middle);
                let sun = task.sun.at(middle);
                (n[0] * dot(ahead, sun) + n[1] * dot(left, sun) + n[2] * dot(up, sun)).max(0.0)
            }
        };
        let imaging = task
            .even
            .map_or_else(|| f64::from(active(task.images, &mut image_at, middle, |i| i.span).is_some() && middle < busy), |even| even[0]);
        let made = p.array_w * facing * task.sun.strength(middle) * hours;
        let load = (p.loads_w[0] + p.loads_w[1] * imaging + p.loads_w[2] * f64::from(speed > 0.0)) * hours;
        let net = made - load;
        let gain = if net > 0.0 { net * p.efficiency } else { net };
        if let Some(orbit) = out.orbits.get_mut((middle / task.orbit) as usize) {
            *orbit += gain;
        }
        out.energy[0] += made;
        out.energy[2] += load;
        let before = level;
        level = (before + gain).clamp(0.0, capacity);
        out.energy[5] += level - before;
        // What the battery cannot take, and what it cannot give.
        let over = (before + gain - capacity).max(0.0);
        let under = (-before - gain).max(0.0);
        if gain > 0.0 {
            out.energy[1] += over / p.efficiency;
            out.energy[3] += (gain - over) * (1.0 / p.efficiency - 1.0);
        } else if under > 0.0 {
            out.energy[4] += under;
            out.empty_s += (end - t) * under / -gain;
        }
        if capacity > 0.0 {
            let share = level / capacity;
            if share < out.lowest[0] {
                // A battery that runs out inside the stretch is empty from that moment.
                out.lowest = [share, end - if under > 0.0 { (end - t) * under / -gain } else { 0.0 }];
            }
            battery.push(end, share);
        }

        if let Some([share, speed]) = task.even {
            let amount = share * speed * (end - t);
            let kept = amount.min(gb_max - gb);
            gb += kept;
            out.data[0] += kept;
            out.data[3] += amount - kept;
            match making.back_mut() {
                Some(last) if last.ready >= end => last.left += kept,
                _ if kept > 0.0 => making.push_back(Piece { image: None, at: middle, ready: grid * task.step, left: kept, down: None }),
                _ => {}
            }
        }
        recorder.push(end, gb);
        if task.even.is_some() && gb_max - gb < out.room[0] {
            out.room = [gb_max - gb, end];
        }
        t = end;
    }
    out.data[2] = gb;
    out.pieces.extend(ready.into_iter().chain(making));
    out.battery = (capacity > 0.0).then_some(battery);
    out.recorder = Some(recorder);
    out
}
