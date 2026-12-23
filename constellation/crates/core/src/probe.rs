//! `queue_probe`: a slot-level first-in-first-out probe on exact times, free of orbit
//! geometry, with a brute-force enumeration of every complete schedule (a second algorithm in this package:
//! it cross-checks the simulator; it is not independent evidence).
//!
//! Times are integers in micro-minutes. At each instant: arrivals (listed order), then expiry,
//! then each slot in listed order serves up to `slot_capacity` messages from the head.

use crate::error::{Checked, Code, Envelope, InputError};
use crate::exact::Ratio;
use crate::gaps::{judge, summarize, Interval, Rule, Status};
use crate::input::{field, fixed, join, keys, list, typed, unique, within, within_int, Nullable, PromiseIn};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::VecDeque;

/// Micro-minutes per minute.
pub const UNIT: i128 = 1_000_000;
const MAX_MESSAGES: usize = 64;
const MAX_ENUMERATED: usize = 7;
const MAX_SCHEDULES: f64 = 5.0e6;

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct MessageIn {
    id: String,
    ready_min: f64,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Overflow {
    DropNewest,
    DropOldest,
}

#[derive(Clone, Debug)]
struct Message {
    id: String,
    ready: i64,
}

#[derive(Clone, Debug)]
struct Probe {
    messages: Vec<Message>,
    backlog: usize,
    buffer: usize,
    overflow: Overflow,
    slots: Vec<i64>,
    slot_capacity: usize,
    transit: i64,
    expiry: Option<i64>,
    window: Interval,
    limit: i64,
    comparison: crate::gaps::Comparison,
    policy: crate::gaps::EdgePolicy,
    freshness: Option<i64>,
    enumerate: bool,
}

fn time(path: &str, value: f64, what: &str) -> Checked<i64> {
    within(path, value, -100_000.0, 100_000.0, what)?;
    fixed(path, value, UNIT, what)
}

fn parse(inputs: &Value) -> Checked<Probe> {
    let p = "inputs";
    let o = keys(
        inputs,
        p,
        &[
            "messages",
            "initial_backlog",
            "buffer_capacity",
            "overflow",
            "slots_min",
            "slot_capacity",
            "transit_min",
            "expiry_min",
            "window_min",
            "promise",
            "enumerate",
        ],
    )?;
    let backlog_in: Vec<MessageIn> = list(o, "initial_backlog", p, 0, MAX_MESSAGES)?;
    let messages_in: Vec<MessageIn> = list(o, "messages", p, 0, MAX_MESSAGES)?;
    let mut messages = Vec::new();
    for (key, items) in [("initial_backlog", &backlog_in), ("messages", &messages_in)] {
        for (i, m) in items.iter().enumerate() {
            let at = format!("{p}.{key}[{i}].ready_min");
            messages.push(Message { id: m.id.clone(), ready: time(&at, m.ready_min, "ready time")? });
        }
    }
    if messages.is_empty() {
        return Err(InputError::new(Code::Range, &join(p, "messages"), "the probe needs at least one message"));
    }
    unique(&join(p, "messages"), messages.iter().map(|m| m.id.as_str()))?;
    let buffer = within_int(&join(p, "buffer_capacity"), field(o, "buffer_capacity", p)?, 1, 1_000, "buffer capacity")? as usize;
    if backlog_in.len() > buffer {
        return Err(InputError::new(Code::Inconsistent, &join(p, "initial_backlog"), "initial backlog exceeds the buffer capacity"));
    }
    let slots_raw: Vec<f64> = list(o, "slots_min", p, 0, 64)?;
    let mut slots = Vec::new();
    for (i, s) in slots_raw.iter().enumerate() {
        slots.push(time(&format!("{p}.slots_min[{i}]"), *s, "slot time")?);
    }
    if slots.windows(2).any(|w| w[1] < w[0]) {
        return Err(InputError::new(
            Code::Inconsistent,
            &join(p, "slots_min"),
            "slot times must be non-decreasing (equal times are independent slots)",
        ));
    }
    let slot_capacity = within_int(&join(p, "slot_capacity"), field(o, "slot_capacity", p)?, 1, 100, "slot capacity")? as usize;
    let transit_min: f64 = field(o, "transit_min", p)?;
    within(&join(p, "transit_min"), transit_min, 0.0, 10_000.0, "transit time")?;
    let transit = fixed(&join(p, "transit_min"), transit_min, UNIT, "transit time")?;
    let expiry = match field::<Nullable<f64>>(o, "expiry_min", p)?.0 {
        None => None,
        Some(v) => {
            within(&join(p, "expiry_min"), v, 1e-6, 100_000.0, "expiry")?;
            Some(fixed(&join(p, "expiry_min"), v, UNIT, "expiry")?)
        }
    };
    let window_raw: [f64; 2] = field(o, "window_min", p)?;
    let window = Interval {
        from: time(&join(p, "window_min"), window_raw[0], "window start")?,
        to: time(&join(p, "window_min"), window_raw[1], "window end")?,
    };
    if window.to <= window.from {
        return Err(InputError::new(Code::Inconsistent, &join(p, "window_min"), "window end must follow its start"));
    }
    let promise: PromiseIn = typed(o.get("promise").unwrap_or(&Value::Null), &join(p, "promise"))?;
    let at = join(p, "promise.max_gap_min");
    within(&at, promise.max_gap_min, 1e-6, 100_000.0, "promise gap")?;
    let limit = fixed(&at, promise.max_gap_min, UNIT, "promise gap")?;
    let freshness = match promise.freshness_limit_min.0 {
        None => None,
        Some(v) => {
            let at = join(p, "promise.freshness_limit_min");
            within(&at, v, 1e-6, 100_000.0, "freshness limit")?;
            Some(fixed(&at, v, UNIT, "freshness limit")?)
        }
    };
    Ok(Probe {
        messages,
        backlog: backlog_in.len(),
        buffer,
        overflow: field(o, "overflow", p)?,
        slots,
        slot_capacity,
        transit,
        expiry,
        window,
        limit,
        comparison: promise.comparison.core(),
        policy: promise.edge_policy.core(),
        freshness,
        enumerate: field(o, "enumerate", p)?,
    })
}

fn min(v: i64) -> f64 {
    v as f64 / UNIT as f64
}

fn exact_min(v: i64) -> String {
    Ratio::new(i128::from(v), UNIT).map_or_else(|| min(v).to_string(), Ratio::exact_text)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fate {
    Pending,
    Served { slot: usize, at: i64 },
    Dropped { at: i64, reason: &'static str },
}

struct Simulated {
    fates: Vec<Fate>,
    trace: Vec<Value>,
}

fn simulate(p: &Probe) -> Simulated {
    let mut fates = vec![Fate::Pending; p.messages.len()];
    let mut queue: VecDeque<usize> = (0..p.backlog).collect();
    let mut trace = Vec::new();
    let mut note = |t: i64, event: &str, m: usize, q: usize| {
        trace.push(json!({"t_min": min(t), "event": event, "id": p.messages[m].id, "queue": q}));
    };
    for m in 0..p.backlog {
        note(p.messages[m].ready, "initial_backlog", m, m + 1);
    }
    let mut instants: Vec<i64> = p.messages[p.backlog..].iter().map(|m| m.ready).chain(p.slots.iter().copied()).collect();
    instants.sort_unstable();
    instants.dedup();
    for t in instants {
        for m in p.backlog..p.messages.len() {
            if p.messages[m].ready != t {
                continue;
            }
            if queue.len() >= p.buffer {
                match p.overflow {
                    Overflow::DropNewest => {
                        fates[m] = Fate::Dropped { at: t, reason: "buffer_full_new_dropped" };
                        note(t, "dropped_new_buffer_full", m, queue.len());
                        continue;
                    }
                    Overflow::DropOldest => {
                        if let Some(old) = queue.pop_front() {
                            fates[old] = Fate::Dropped { at: t, reason: "buffer_full_oldest_evicted" };
                            note(t, "evicted_oldest_buffer_full", old, queue.len());
                        }
                    }
                }
            }
            queue.push_back(m);
            note(t, "arrived", m, queue.len());
        }
        if let Some(expiry) = p.expiry {
            let mut kept = VecDeque::new();
            while let Some(m) = queue.pop_front() {
                if t - p.messages[m].ready > expiry {
                    fates[m] = Fate::Dropped { at: t, reason: "expired" };
                    note(t, "expired", m, queue.len() + kept.len());
                } else {
                    kept.push_back(m);
                }
            }
            queue = kept;
        }
        for (slot, &at) in p.slots.iter().enumerate() {
            if at != t {
                continue;
            }
            for _ in 0..p.slot_capacity {
                let Some(m) = queue.pop_front() else { break };
                fates[m] = Fate::Served { slot, at };
                note(t, "served", m, queue.len());
            }
        }
    }
    Simulated { fates, trace }
}

/// Governing gap of sorted receipts and whether receipts close it, written independently of
/// `gaps` for the enumeration: with edges, the boundaries are receipts; without, an edge still
/// counts once it breaches; whole gaps run to the receipts around the window.
fn brute_max_gap(receipts: &mut [i64], p: &Probe) -> Option<(i64, bool)> {
    receipts.sort_unstable();
    if p.policy == crate::gaps::EdgePolicy::Whole {
        let closed = receipts.iter().any(|t| *t <= p.window.from) && receipts.iter().any(|t| *t >= p.window.to);
        let mut marks = receipts.to_vec();
        if receipts.iter().all(|t| *t > p.window.from) {
            marks.insert(0, p.window.from);
        }
        if receipts.iter().all(|t| *t < p.window.to) {
            marks.push(p.window.to);
        }
        let touching = marks.windows(2).filter(|w| w[1] > p.window.from && w[0] < p.window.to);
        return touching.map(|w| w[1] - w[0]).max().map(|gap| (gap, closed));
    }
    let inside: Vec<i64> = receipts.iter().copied().filter(|t| *t >= p.window.from && *t <= p.window.to).collect();
    let edges = [inside.first().map_or(p.window.to, |f| *f) - p.window.from, p.window.to - inside.last().map_or(p.window.from, |l| *l)];
    let interior = inside.windows(2).map(|w| w[1] - w[0]).max();
    let breach = |g: i64| !p.comparison.accepts(g.cmp(&p.limit));
    let counted_edges = edges.into_iter().filter(|e| p.policy == crate::gaps::EdgePolicy::IncludeEdges || breach(*e));
    counted_edges.chain(interior).max().map(|gap| (gap, true))
}

struct Enumeration {
    feasible: u64,
    best: Option<i64>,
    meeting: u64,
    contains_fifo: bool,
    enumerated_fifo: Vec<Vec<usize>>,
}

/// Every complete drop-free assignment of messages to slots that respects readiness, slot
/// capacity and buffer occupancy (arrivals counted before service at equal times).
fn enumerate(p: &Probe, simulated: &[Fate]) -> Enumeration {
    let n = p.messages.len();
    let s = p.slots.len();
    let fifo_target: Option<Vec<usize>> = simulated
        .iter()
        .map(|f| match f {
            Fate::Served { slot, .. } => Some(*slot),
            _ => None,
        })
        .collect();
    let mut result = Enumeration { feasible: 0, best: None, meeting: 0, contains_fifo: false, enumerated_fifo: Vec::new() };
    let mut choice = vec![0usize; n];
    let arrival = |m: usize| if m < p.backlog { i64::MIN } else { p.messages[m].ready };
    'outer: loop {
        let ready_ok = (0..n).all(|m| p.slots[choice[m]] >= p.messages[m].ready);
        let mut per_slot = vec![0usize; s];
        choice.iter().for_each(|&c| per_slot[c] += 1);
        let capacity_ok = per_slot.iter().all(|&k| k <= p.slot_capacity);
        let buffer_ok = ready_ok
            && capacity_ok
            && p.messages.iter().all(|probe_at| {
                let t = probe_at.ready;
                let arrived = (0..n).filter(|&m| arrival(m) <= t).count();
                let served_before = (0..n).filter(|&m| p.slots[choice[m]] < t).count();
                arrived - served_before.min(arrived) <= p.buffer
            });
        if buffer_ok {
            result.feasible += 1;
            let mut receipts: Vec<i64> = (0..n)
                .filter(|&m| p.freshness.is_none_or(|f| p.slots[choice[m]] + p.transit - p.messages[m].ready <= f))
                .map(|m| p.slots[choice[m]] + p.transit)
                .collect();
            if let Some((gap, closed)) = brute_max_gap(&mut receipts, p) {
                result.best = Some(result.best.map_or(gap, |b: i64| b.min(gap)));
                if closed && p.comparison.accepts(gap.cmp(&p.limit)) {
                    result.meeting += 1;
                }
            }
            if fifo_target.as_deref() == Some(choice.as_slice()) {
                result.contains_fifo = true;
            }
            let order_kept = (0..n).all(|a| {
                (0..n).all(|b| {
                    let a_first = (arrival(a), a) < (arrival(b), b);
                    !a_first || choice[a] <= choice[b]
                })
            });
            let work_conserving = (0..s).all(|slot| {
                per_slot[slot] == p.slot_capacity || (0..n).all(|m| !(p.messages[m].ready <= p.slots[slot] && choice[m] > slot))
            });
            if order_kept && work_conserving {
                result.enumerated_fifo.push(choice.clone());
            }
        }
        for c in choice.iter_mut() {
            *c += 1;
            if *c < s {
                continue 'outer;
            }
            *c = 0;
        }
        break;
    }
    result
}

/// Runs a `queue_probe` scenario.
pub fn run(inputs: &Value, env: &mut Envelope) -> Checked<Value> {
    let p = parse(inputs)?;
    if p.enumerate {
        env.require("enumeration_without_expiry", "inputs.expiry_min", p.expiry.is_none(), "enumeration covers probes without expiry");
        env.require("enumeration_slots", "inputs.slots_min", !p.slots.is_empty(), "enumeration needs at least one slot");
        env.at_most(
            "enumeration_messages",
            "inputs.messages",
            p.messages.len() as f64,
            MAX_ENUMERATED as f64,
            "messages an exhaustive schedule enumeration explores",
        );
        let schedules = (p.slots.len() as f64).powi(p.messages.len() as i32);
        env.at_most(
            "enumeration_schedules",
            "inputs.slots_min",
            schedules,
            MAX_SCHEDULES,
            "schedules explored: slots to the power of messages",
        );
        env.close()?;
    }
    let sim = simulate(&p);
    let mut receipts: Vec<(i64, usize, usize)> = Vec::new();
    let mut dropped = Vec::new();
    let mut pending = Vec::new();
    for (m, fate) in sim.fates.iter().enumerate() {
        match *fate {
            Fate::Served { slot, at } => receipts.push((at + p.transit, slot, m)),
            Fate::Dropped { at, reason } => dropped.push(json!({"id": p.messages[m].id, "reason": reason, "at_min": min(at)})),
            Fate::Pending => pending.push(json!(p.messages[m].id)),
        }
    }
    receipts.sort_unstable();
    let latency = |r: i64, m: usize| r - p.messages[m].ready;
    let counted: Vec<i64> =
        receipts.iter().filter(|&&(r, _, m)| p.freshness.is_none_or(|f| latency(r, m) <= f)).map(|&(r, _, _)| r).collect();
    let rule = Rule { limit: p.limit, comparison: p.comparison, policy: p.policy };
    let summary = summarize(&counted, p.window, rule);
    let (status, margin) = judge(&summary, rule);
    let max_latency = receipts.iter().map(|&(r, _, m)| latency(r, m)).max();
    let delivered = receipts.len();
    let enumeration = p.enumerate.then(|| {
        let e = enumerate(&p, &sim.fates);
        let simulated_choice: Option<Vec<usize>> = sim
            .fates
            .iter()
            .map(|f| match f {
                Fate::Served { slot, .. } => Some(*slot),
                _ => None,
            })
            .collect();
        json!({
            "method": "brute force over every assignment of messages to slots (a second algorithm in this package, not independent evidence)",
            "complete_feasible_schedules": e.feasible,
            "schedules_meeting_promise": e.meeting,
            "min_achievable_max_gap_min": e.best.map(min),
            "fifo_result_is_feasible": e.contains_fifo,
            "enumerated_fifo_schedules": e.enumerated_fifo.len(),
            "fifo_matches_enumerated_fifo": simulated_choice.is_some_and(|c| e.enumerated_fifo.len() == 1 && e.enumerated_fifo[0] == c),
            "reading": match (e.feasible, status) {
                (0, _) => "no complete drop-free schedule exists for these slots",
                (_, Status::Undetermined) => "the receipts of first-in-first-out cannot decide the promise",
                (_, Status::Meets) => "first-in-first-out meets the promise",
                (_, Status::Fails) if e.meeting > 0 => "another service order meets the promise: the queue discipline causes the breach",
                (_, Status::Fails) if e.best.is_some_and(|best| !p.comparison.accepts(best.cmp(&p.limit))) =>
                    "no service order can meet the promise with these slots: the slot schedule, not the queue discipline, sets the gap",
                (_, Status::Fails) => "first-in-first-out breaks the promise; the receipts cannot decide the other service orders",
            },
        })
    });
    let edges = |i: Interval| json!({"from_min": min(i.from), "to_min": min(i.to), "length_min": min(i.length())});
    Ok(json!({
        "basis": "probe",
        "receipts": receipts.iter().map(|&(r, slot, m)| json!({
            "id": p.messages[m].id, "ready_min": min(p.messages[m].ready), "served_min": min(p.slots[slot]),
            "slot_index": slot, "receipt_min": min(r), "latency_min": min(latency(r, m)),
            "counted_as_update": p.freshness.is_none_or(|f| latency(r, m) <= f),
        })).collect::<Vec<_>>(),
        "dropped": dropped,
        "pending": pending,
        "counts": {
            "messages": p.messages.len() - p.backlog, "initial_backlog": p.backlog, "delivered": delivered,
            "dropped": sim.fates.iter().filter(|f| matches!(f, Fate::Dropped { .. })).count(),
            "pending": sim.fates.iter().filter(|f| matches!(f, Fate::Pending)).count(),
            "conserved": delivered + dropped.len() + pending.len() == p.messages.len(),
        },
        "gaps": {
            "receipts_in_window": summary.receipts,
            "governing": summary.governing.map(edges),
            "interior_max_min": summary.interior.map(|i| min(i.length())),
            "leading_edge": edges(summary.leading),
            "trailing_edge": edges(summary.trailing),
            "edge_breach": summary.edge_breach,
            "open_edges": (p.policy == crate::gaps::EdgePolicy::Whole).then(|| json!({"start": summary.open[0], "end": summary.open[1]})),
        },
        "max_gap_min": summary.governing.map(|i| min(i.length())),
        "max_latency_min": max_latency.map(min),
        "margin_min": margin.map(min),
        "margin_exact": margin.map(exact_min),
        "verdict": status.as_str(),
        "trace": sim.trace,
        "enumeration": enumeration,
        "assumptions": [
            "Times, slots and capacities are exactly as stated: no geometry, loss or retry. Each slot serves up to slot_capacity queued messages in arrival order.",
            "A served message reaches the receiver transit_min after its slot; an expired message is dropped when its slot comes.",
        ],
        "limits": [
            "A probe shows a queueing mechanism on a stated schedule; it is not evidence about any fleet, link or receiver.",
        ],
    }))
}
