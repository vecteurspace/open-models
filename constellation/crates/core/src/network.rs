//! Store-and-forward service on a slotted clock: vessel terminal FIFO, per-satellite uplink
//! capacity, loss / acknowledgement / retry, on-board FIFO store, gateway antennas, downlink
//! capacity, server de-duplication.
//!
//! Tie order inside a slot `[t, t + slot)`: arrivals, then uplink, then downlink, then
//! receipt. A link is usable in a slot when its access window contains the slot midpoint.
//! A message served in a slot is stamped `t + slot`; the server receipt adds the ground
//! latency. Capacity per slot is `floor(r (t + slot)) - floor(r t)` messages, so the
//! cumulative capacity tracks the rate exactly and unused capacity is lost.

use crate::access::Contact;
use crate::rng::{happens, Stream};
use std::collections::VecDeque;

/// Satellite payload architecture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PayloadMode {
    /// Messages are stored on board until a gateway contact.
    StoreAndForward,
    /// Messages are relayed only while the satellite sees a gateway antenna.
    BentPipe,
}

/// Terminal buffer overflow rule when a new report arrives to a full buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TerminalOverflow {
    /// Evict the oldest queued report.
    DropOldest,
    /// Discard the new report.
    DropNewest,
}

/// On-board store overflow rule.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SatelliteOverflow {
    /// Accept and evict the oldest stored copy.
    DropOldest,
    /// Refuse uplinks while full (terminals keep the message).
    RejectNew,
}

/// One radio link.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Link {
    /// Capacity available to the simulated cohort, messages per millisecond.
    pub msgs_per_ms: f64,
    /// Probability that a transmission is not received.
    pub loss: f64,
    /// Probability that the acknowledgement of a received message is lost.
    pub ack_loss: f64,
    /// Attempts before the sender gives up.
    pub max_attempts: u32,
    /// Delay before a retry, ms.
    pub backoff_ms: i64,
}

impl Link {
    /// Whole messages the link can carry in `[t, t_end)` (cumulative floor quantizer).
    pub fn capacity_in(&self, t: i64, t_end: i64) -> u64 {
        let cumulative = |x: i64| (self.msgs_per_ms * x as f64).floor() as u64;
        cumulative(t_end) - cumulative(t)
    }
}

/// Configuration shared by every run of an alternative and mode.
#[derive(Clone, Debug, PartialEq)]
pub struct NetworkConfig {
    /// Slot length, ms.
    pub slot_ms: i64,
    /// Simulated duration, ms.
    pub horizon_ms: i64,
    /// Report interval, ms (multiple of the slot).
    pub report_interval_ms: i64,
    /// First report time of each vessel, ms (multiple of the slot, below the interval).
    pub report_phase_ms: Vec<i64>,
    /// Terminal FIFO capacity.
    pub terminal_buffer: usize,
    /// Terminal overflow rule.
    pub terminal_overflow: TerminalOverflow,
    /// Transmissions a terminal may start per slot.
    pub tx_per_slot: u32,
    /// Vessel to satellite link.
    pub uplink: Link,
    /// Satellite to gateway link.
    pub downlink: Link,
    /// Payload architecture.
    pub payload: PayloadMode,
    /// On-board store capacity, messages.
    pub satellite_buffer: usize,
    /// On-board overflow rule.
    pub satellite_overflow: SatelliteOverflow,
    /// Gateway to server latency, ms.
    pub ground_latency_ms: i64,
    /// Older reports already queued at every terminal at t = 0.
    pub initial_backlog: usize,
}

/// Geometry and availability for one run.
#[derive(Clone, Copy, Debug)]
pub struct RunGeometry<'a> {
    /// Number of satellites.
    pub satellites: usize,
    /// Failed satellites (no service).
    pub failed: &'a [bool],
    /// Contacts per vessel, sorted by start.
    pub vessel_contacts: &'a [Vec<Contact>],
    /// Contacts per gateway, sorted by start (empty for unavailable gateways).
    pub gateway_contacts: &'a [Vec<Contact>],
    /// Antennas per gateway.
    pub antennas: &'a [u32],
}

/// Why a message was lost.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DropReason {
    /// Evicted or refused by the terminal buffer.
    TerminalOverflow,
    /// Uplink attempts exhausted.
    UplinkRetryExhausted,
    /// Evicted from the on-board store.
    SatelliteOverflow,
    /// Downlink attempts exhausted.
    DownlinkRetryExhausted,
}

/// Final state of a unique message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fate {
    /// Still held by a terminal or satellite at the horizon.
    Pending,
    /// Received at the server.
    Delivered,
    /// Lost.
    Dropped(DropReason),
}

/// Journey of one generated message.
#[derive(Clone, Debug, PartialEq)]
pub struct MessageLog {
    /// Vessel index.
    pub vessel: u32,
    /// Generation time, ms.
    pub generated_ms: i64,
    /// First uplink reception (slot end), ms.
    pub uplinked_ms: Option<i64>,
    /// Slot end of the transmission that produced the first server reception, ms.
    pub downlinked_ms: Option<i64>,
    /// First reception at the server, ms.
    pub received_ms: Option<i64>,
    /// Terminal transmission attempts.
    pub uplink_attempts: u32,
    /// Final state.
    pub fate: Fate,
    /// True for initial-backlog messages queued before t = 0.
    pub backlog: bool,
    at_terminal: bool,
    copies: u32,
}

impl MessageLog {
    /// True while a terminal still holds the message.
    pub fn at_terminal(&self) -> bool {
        self.at_terminal
    }
}

/// Per-satellite counters.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SatelliteLog {
    /// Uplink transmissions aimed at this satellite.
    pub uplink_attempts: u64,
    /// Uplink transmissions received.
    pub uplink_successes: u64,
    /// Slots in which simulated terminals used this satellite.
    pub uplink_busy_slots: u64,
    /// Downlink transmissions.
    pub downlink_attempts: u64,
    /// Downlink transmissions received.
    pub downlink_successes: u64,
    /// Downlink capacity offered in slots with an antenna assigned, messages.
    pub downlink_capacity: u64,
    /// Largest on-board store occupancy.
    pub buffer_peak: usize,
    /// Occupancy at the horizon.
    pub buffer_end: usize,
}

/// Per-gateway counters.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GatewayLog {
    /// Slots with at least one antenna in use.
    pub busy_slots: u64,
    /// Messages received (including duplicates).
    pub received: u64,
}

/// One change of the traced vessel's terminal queue.
#[derive(Clone, Debug, PartialEq)]
pub struct TracePoint {
    /// Time, ms.
    pub t_ms: i64,
    /// Event name.
    pub event: &'static str,
    /// Message index.
    pub message: usize,
    /// Terminal queue length after the event.
    pub queue: usize,
}

/// Output of one run.
#[derive(Clone, Debug, PartialEq)]
pub struct RunOutput {
    /// Every generated message.
    pub messages: Vec<MessageLog>,
    /// Satellite counters.
    pub satellites: Vec<SatelliteLog>,
    /// Gateway counters.
    pub gateways: Vec<GatewayLog>,
    /// Receptions at the server of already delivered messages.
    pub duplicate_receipts: u64,
    /// Queue trace of the traced vessel.
    pub trace: Vec<TracePoint>,
}

#[derive(Clone, Copy, Debug)]
struct Queued {
    message: usize,
    attempts: u32,
    next_try_ms: i64,
    serial: u64,
}

/// Contacts in view at the current slot midpoint, advanced monotonically.
#[derive(Clone, Debug, Default)]
struct Visibility {
    next: usize,
    active: Vec<(usize, f64)>,
}

impl Visibility {
    fn advance(&mut self, contacts: &[Contact], mid_s: f64) {
        while let Some(c) = contacts.get(self.next) {
            if c.window.start > mid_s {
                break;
            }
            self.active.push((c.sat, c.window.end));
            self.next += 1;
        }
        self.active.retain(|&(_, end)| end > mid_s);
    }
}

/// Longest queue trace kept for one vessel.
pub const TRACE_LIMIT: usize = 20_000;

struct Sim<'a> {
    cfg: &'a NetworkConfig,
    geo: RunGeometry<'a>,
    seed: u64,
    trace_vessel: Option<usize>,
    out: RunOutput,
    next_report_ms: Vec<i64>,
    terminals: Vec<VecDeque<Queued>>,
    stores: Vec<VecDeque<Queued>>,
    vessel_view: Vec<Visibility>,
    gateway_view: Vec<Visibility>,
    serial: u64,
}

/// Runs the slotted simulation. `seed` keys the loss draws; `trace_vessel` records the
/// terminal queue of one vessel.
pub fn simulate(cfg: &NetworkConfig, geo: RunGeometry<'_>, seed: u64, trace_vessel: Option<usize>) -> RunOutput {
    let vessels = geo.vessel_contacts.len();
    let mut sim = Sim {
        cfg,
        geo,
        seed,
        trace_vessel,
        out: RunOutput {
            messages: Vec::new(),
            satellites: vec![SatelliteLog::default(); geo.satellites],
            gateways: vec![GatewayLog::default(); geo.gateway_contacts.len()],
            duplicate_receipts: 0,
            trace: Vec::new(),
        },
        next_report_ms: cfg.report_phase_ms.clone(),
        terminals: vec![VecDeque::new(); vessels],
        stores: vec![VecDeque::new(); geo.satellites],
        vessel_view: vec![Visibility::default(); vessels],
        gateway_view: vec![Visibility::default(); geo.gateway_contacts.len()],
        serial: 0,
    };
    for vessel in 0..vessels {
        for k in (1..=cfg.initial_backlog as i64).rev() {
            let generated_ms = cfg.report_phase_ms[vessel] - k * cfg.report_interval_ms;
            let message = sim.new_message(vessel, generated_ms, true);
            sim.terminals[vessel].push_back(Queued { message, attempts: 0, next_try_ms: 0, serial: 0 });
            sim.record(vessel, 0, "initial_backlog", message);
        }
    }
    let slots = cfg.horizon_ms / cfg.slot_ms;
    for k in 0..slots {
        sim.step(k * cfg.slot_ms);
    }
    for (log, store) in sim.out.satellites.iter_mut().zip(&sim.stores) {
        log.buffer_end = store.len();
    }
    sim.out
}

impl Sim<'_> {
    fn step(&mut self, t: i64) {
        let t_end = t + self.cfg.slot_ms;
        let mid_s = (t as f64 + 0.5 * self.cfg.slot_ms as f64) / 1_000.0;
        self.arrivals(t);
        for (view, contacts) in self.gateway_view.iter_mut().zip(self.geo.gateway_contacts) {
            view.advance(contacts, mid_s);
        }
        match self.cfg.payload {
            PayloadMode::StoreAndForward => {
                self.uplink(t, t_end, mid_s, None);
                let assigned = self.assign_gateways(t, true);
                self.downlink(t, t_end, &assigned);
            }
            PayloadMode::BentPipe => {
                let assigned = self.assign_gateways(t, false);
                self.uplink(t, t_end, mid_s, Some(&assigned));
            }
        }
    }

    fn record(&mut self, vessel: usize, t_ms: i64, event: &'static str, message: usize) {
        if self.trace_vessel == Some(vessel) && self.out.trace.len() < TRACE_LIMIT {
            let queue = self.terminals[vessel].len();
            self.out.trace.push(TracePoint { t_ms, event, message, queue });
        }
    }

    fn arrivals(&mut self, t: i64) {
        let cfg = self.cfg;
        for vessel in 0..self.terminals.len() {
            if t != self.next_report_ms[vessel] {
                continue;
            }
            self.next_report_ms[vessel] += cfg.report_interval_ms;
            let message = self.new_message(vessel, t, false);
            if self.terminals[vessel].len() >= cfg.terminal_buffer {
                match cfg.terminal_overflow {
                    TerminalOverflow::DropNewest => {
                        self.leave_terminal(message, Some(DropReason::TerminalOverflow));
                        self.record(vessel, t, "dropped_new_terminal_full", message);
                        continue;
                    }
                    TerminalOverflow::DropOldest => {
                        if let Some(old) = self.terminals[vessel].pop_front() {
                            self.leave_terminal(old.message, Some(DropReason::TerminalOverflow));
                            self.record(vessel, t, "evicted_oldest_terminal_full", old.message);
                        }
                    }
                }
            }
            self.terminals[vessel].push_back(Queued { message, attempts: 0, next_try_ms: t, serial: 0 });
            self.record(vessel, t, "generated", message);
        }
    }

    fn new_message(&mut self, vessel: usize, generated_ms: i64, backlog: bool) -> usize {
        self.out.messages.push(MessageLog {
            vessel: vessel as u32,
            generated_ms,
            uplinked_ms: None,
            downlinked_ms: None,
            received_ms: None,
            uplink_attempts: 0,
            fate: Fate::Pending,
            backlog,
            at_terminal: true,
            copies: 0,
        });
        self.out.messages.len() - 1
    }

    /// The terminal no longer holds `message`; mark it lost when no copy survives.
    fn leave_terminal(&mut self, message: usize, reason: Option<DropReason>) {
        let m = &mut self.out.messages[message];
        m.at_terminal = false;
        if let Some(reason) = reason {
            if m.copies == 0 && m.received_ms.is_none() {
                m.fate = Fate::Dropped(reason);
            }
        }
    }

    fn release_copy(&mut self, message: usize, reason: DropReason) {
        let m = &mut self.out.messages[message];
        m.copies -= 1;
        if m.copies == 0 && !m.at_terminal && m.received_ms.is_none() {
            m.fate = Fate::Dropped(reason);
        }
    }

    fn receive_at_server(&mut self, message: usize, slot_end: i64, gateway: Option<usize>) {
        if let Some(g) = gateway {
            self.out.gateways[g].received += 1;
        }
        let m = &mut self.out.messages[message];
        if m.received_ms.is_some() {
            self.out.duplicate_receipts += 1;
        } else {
            m.received_ms = Some(slot_end + self.cfg.ground_latency_ms);
            m.downlinked_ms = Some(slot_end);
            m.fate = Fate::Delivered;
        }
    }

    /// Satellites with a gateway antenna this slot, with the gateway. Store-and-forward
    /// serves the oldest head-of-line store first; bent pipe ranks by satellite index. Each
    /// satellite takes the free antenna whose pass lasts longest (lowest gateway index on ties).
    /// Empty when store-and-forward has no satellite to serve.
    fn assign_gateways(&mut self, t: i64, needs_traffic: bool) -> Vec<Option<usize>> {
        let mut pairs: Vec<(usize, usize, f64)> = Vec::new();
        for (g, view) in self.gateway_view.iter().enumerate() {
            let served = view.active.iter().filter(|p| !needs_traffic || !self.stores[p.0].is_empty());
            pairs.extend(served.map(|&(sat, end)| (sat, g, end)));
        }
        if needs_traffic && pairs.is_empty() {
            return Vec::new();
        }
        pairs.sort_unstable_by(|a, b| a.0.cmp(&b.0).then(b.2.total_cmp(&a.2)).then(a.1.cmp(&b.1)));
        let mut order: Vec<(i64, usize)> = Vec::new();
        for (i, &(sat, _, _)) in pairs.iter().enumerate() {
            if (i > 0 && pairs[i - 1].0 == sat) || self.geo.failed[sat] {
                continue;
            }
            if !needs_traffic {
                order.push((0, sat));
            } else if let Some(q) = self.stores[sat].iter().find(|q| q.next_try_ms <= t) {
                order.push((self.out.messages[q.message].generated_ms, sat));
            }
        }
        order.sort_unstable();
        let mut free: Vec<u32> = self.geo.antennas.to_vec();
        let mut assigned = vec![None; self.geo.satellites];
        for (_, sat) in order {
            let first = pairs.partition_point(|p| p.0 < sat);
            let best = pairs[first..].iter().take_while(|p| p.0 == sat).find(|p| free[p.1] > 0);
            if let Some(&(_, g, _)) = best {
                free[g] -= 1;
                assigned[sat] = Some(g);
            }
        }
        for (g, log) in self.out.gateways.iter_mut().enumerate() {
            if free[g] < self.geo.antennas[g] {
                log.busy_slots += 1;
            }
        }
        assigned
    }

    fn uplink(&mut self, t: i64, t_end: i64, mid_s: f64, bent_pipe: Option<&[Option<usize>]>) {
        let cfg = self.cfg;
        let mut order: Vec<(i64, usize)> = Vec::new();
        for (vessel, queue) in self.terminals.iter().enumerate() {
            if let Some(q) = queue.iter().find(|q| q.next_try_ms <= t) {
                self.vessel_view[vessel].advance(&self.geo.vessel_contacts[vessel], mid_s);
                if !self.vessel_view[vessel].active.is_empty() {
                    order.push((self.out.messages[q.message].generated_ms, vessel));
                }
            }
        }
        if order.is_empty() {
            return;
        }
        order.sort_unstable();
        let (up, down) = (cfg.uplink.capacity_in(t, t_end), cfg.downlink.capacity_in(t, t_end));
        let mut tokens: Vec<u64> = (0..self.geo.satellites)
            .map(|sat| match bent_pipe {
                Some(assigned) if assigned[sat].is_some() => up.min(down),
                Some(_) => 0,
                None => up,
            })
            .collect();
        let mut used = vec![false; self.geo.satellites];
        for (_, vessel) in order {
            for _ in 0..cfg.tx_per_slot {
                let Some(pos) = self.terminals[vessel].iter().position(|q| q.next_try_ms <= t) else { break };
                let reject_full = bent_pipe.is_none() && cfg.satellite_overflow == SatelliteOverflow::RejectNew;
                let choice = self.vessel_view[vessel]
                    .active
                    .iter()
                    .filter(|&&(sat, _)| {
                        !self.geo.failed[sat] && tokens[sat] > 0 && !(reject_full && self.stores[sat].len() >= cfg.satellite_buffer)
                    })
                    .max_by(|a, b| a.1.total_cmp(&b.1).then(b.0.cmp(&a.0)))
                    .map(|&(sat, _)| sat);
                let Some(sat) = choice else { break };
                tokens[sat] -= 1;
                used[sat] = true;
                let gateway = bent_pipe.map(|assigned| assigned[sat]);
                self.transmit_up(vessel, pos, sat, t, t_end, gateway);
            }
        }
        for (log, used) in self.out.satellites.iter_mut().zip(used) {
            if used {
                log.uplink_busy_slots += 1;
            }
        }
    }

    /// One terminal transmission; `relay` is `Some(gateway)` in bent-pipe mode.
    fn transmit_up(&mut self, vessel: usize, pos: usize, sat: usize, t: i64, t_end: i64, relay: Option<Option<usize>>) {
        let cfg = self.cfg;
        let entry = &mut self.terminals[vessel][pos];
        entry.attempts += 1;
        let (message, attempt) = (entry.message, entry.attempts);
        self.out.messages[message].uplink_attempts = attempt;
        self.out.satellites[sat].uplink_attempts += 1;
        let key = (message as u64, u64::from(attempt));
        let lost_up = happens(cfg.uplink.loss, self.seed, Stream::Uplink, key.0, key.1);
        if !lost_up {
            self.out.satellites[sat].uplink_successes += 1;
            self.out.messages[message].uplinked_ms.get_or_insert(t_end);
        }
        // Bent pipe: the same transmission must also cross the gateway leg in this slot.
        let lost_relay = relay.is_some() && !lost_up && {
            self.out.satellites[sat].downlink_attempts += 1;
            happens(cfg.downlink.loss, self.seed, Stream::Downlink, key.0, key.1)
        };
        if lost_up || lost_relay {
            if attempt >= cfg.uplink.max_attempts {
                self.terminals[vessel].remove(pos);
                self.leave_terminal(message, Some(DropReason::UplinkRetryExhausted));
                self.record(vessel, t_end, "uplink_lost_gave_up", message);
            } else {
                self.terminals[vessel][pos].next_try_ms = t + cfg.uplink.backoff_ms;
                self.record(vessel, t_end, "uplink_lost_retry", message);
            }
            return;
        }
        let mut acked = !happens(cfg.uplink.ack_loss, self.seed, Stream::UplinkAck, key.0, key.1);
        match relay {
            Some(gateway) => {
                self.out.satellites[sat].downlink_successes += 1;
                self.receive_at_server(message, t_end, gateway);
                acked &= !happens(cfg.downlink.ack_loss, self.seed, Stream::DownlinkAck, key.0, key.1);
            }
            None => self.store(sat, message, t),
        }
        if acked || attempt >= cfg.uplink.max_attempts {
            self.terminals[vessel].remove(pos);
            self.leave_terminal(message, None);
            self.record(vessel, t_end, if acked { "uplinked_acknowledged" } else { "uplinked_ack_lost_gave_up" }, message);
        } else {
            self.terminals[vessel][pos].next_try_ms = t + cfg.uplink.backoff_ms;
            self.record(vessel, t_end, "uplinked_ack_lost_retry", message);
        }
    }

    fn store(&mut self, sat: usize, message: usize, t: i64) {
        if self.stores[sat].len() >= self.cfg.satellite_buffer {
            if let Some(old) = self.stores[sat].pop_front() {
                self.release_copy(old.message, DropReason::SatelliteOverflow);
            }
        }
        self.serial += 1;
        self.out.messages[message].copies += 1;
        self.stores[sat].push_back(Queued { message, attempts: 0, next_try_ms: t, serial: self.serial });
        let log = &mut self.out.satellites[sat];
        log.buffer_peak = log.buffer_peak.max(self.stores[sat].len());
    }

    fn downlink(&mut self, t: i64, t_end: i64, assigned: &[Option<usize>]) {
        let cfg = self.cfg;
        for (sat, gateway) in assigned.iter().enumerate() {
            let Some(g) = *gateway else { continue };
            let mut capacity = cfg.downlink.capacity_in(t, t_end);
            self.out.satellites[sat].downlink_capacity += capacity;
            while capacity > 0 {
                let Some(pos) = self.stores[sat].iter().position(|q| q.next_try_ms <= t) else { break };
                capacity -= 1;
                let entry = &mut self.stores[sat][pos];
                entry.attempts += 1;
                let (message, attempt, serial) = (entry.message, entry.attempts, entry.serial);
                self.out.satellites[sat].downlink_attempts += 1;
                if happens(cfg.downlink.loss, self.seed, Stream::Downlink, serial, u64::from(attempt)) {
                    if attempt >= cfg.downlink.max_attempts {
                        self.stores[sat].remove(pos);
                        self.release_copy(message, DropReason::DownlinkRetryExhausted);
                    } else {
                        self.stores[sat][pos].next_try_ms = t + cfg.downlink.backoff_ms;
                    }
                    continue;
                }
                self.out.satellites[sat].downlink_successes += 1;
                self.receive_at_server(message, t_end, Some(g));
                let acked = !happens(cfg.downlink.ack_loss, self.seed, Stream::DownlinkAck, serial, u64::from(attempt));
                if acked || attempt >= cfg.downlink.max_attempts {
                    self.stores[sat].remove(pos);
                    self.release_copy(message, DropReason::DownlinkRetryExhausted);
                } else {
                    self.stores[sat][pos].next_try_ms = t + cfg.downlink.backoff_ms;
                }
            }
        }
    }
}

/// Unique-message accounting of a run.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    /// Messages generated during the horizon.
    pub generated: u64,
    /// Messages queued at terminals before t = 0.
    pub initial_backlog: u64,
    /// Messages received at the server at least once.
    pub delivered: u64,
    /// Lost: terminal overflow.
    pub terminal_overflow: u64,
    /// Lost: uplink attempts exhausted.
    pub uplink_retry_exhausted: u64,
    /// Lost: on-board overflow.
    pub satellite_overflow: u64,
    /// Lost: downlink attempts exhausted.
    pub downlink_retry_exhausted: u64,
    /// Held by a terminal at the horizon.
    pub pending_terminal: u64,
    /// Held only on board at the horizon.
    pub pending_satellite: u64,
}

impl Counts {
    /// Tallies final states of `messages`.
    pub fn of<'a>(messages: impl IntoIterator<Item = &'a MessageLog>) -> Self {
        let mut c = Counts::default();
        for m in messages {
            if m.backlog {
                c.initial_backlog += 1;
            } else {
                c.generated += 1;
            }
            match m.fate {
                Fate::Delivered => c.delivered += 1,
                Fate::Dropped(DropReason::TerminalOverflow) => c.terminal_overflow += 1,
                Fate::Dropped(DropReason::UplinkRetryExhausted) => c.uplink_retry_exhausted += 1,
                Fate::Dropped(DropReason::SatelliteOverflow) => c.satellite_overflow += 1,
                Fate::Dropped(DropReason::DownlinkRetryExhausted) => c.downlink_retry_exhausted += 1,
                Fate::Pending if m.at_terminal => c.pending_terminal += 1,
                Fate::Pending => c.pending_satellite += 1,
            }
        }
        c
    }

    /// Messages lost for any reason.
    pub fn dropped(&self) -> u64 {
        self.terminal_overflow + self.uplink_retry_exhausted + self.satellite_overflow + self.downlink_retry_exhausted
    }

    /// Generated + initial backlog = delivered + dropped + pending.
    pub fn conserved(&self) -> bool {
        self.generated + self.initial_backlog == self.delivered + self.dropped() + self.pending_terminal + self.pending_satellite
    }
}
