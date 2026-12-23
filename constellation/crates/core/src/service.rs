//! `fleet_service`: which candidate fleet delivers every simulated vessel an update at the
//! server within the promise, in every mode, and why not. Geometry (Walker + J2 + Earth
//! rotation, certified access windows) feeds the slotted store-and-forward network; receipts
//! are judged per vessel with the shared gap rules. Results are simulated, never measured.

use crate::access::{access_table, Contact, Span, Station};
use crate::constants::{LOOKAHEAD_S, SECONDS_PER_DAY};
use crate::coverage::{union, wait_summary};
use crate::coverage_screen::{check_budget, walker_text};
use crate::error::{Checked, Code, Envelope, InputError};
use crate::gaps::{judge, summarize, within_resolution, EdgePolicy, GapSummary, Interval, Rule, Status};
use crate::input::{field, fixed, join, keys, list, typed, unique, within, within_int, CostIn, Nullable, PromiseIn, WalkerIn};
use crate::network::{
    self, Counts, DropReason, Fate, Link, MessageLog, NetworkConfig, PayloadMode, RunGeometry, RunOutput, SatelliteOverflow,
    TerminalOverflow,
};
use crate::orbit::{walker, Satellite, WalkerConfig};
use crate::site::{Motion, Site};
use crate::stats::{clock, minutes, minutes_text, tails};
use crate::units::Radians;
use serde::Deserialize;
use serde_json::{json, Value};

const SIM_BUDGET: f64 = 2.0e9;
const MAX_TIMELINE_VESSELS: usize = 100;
const MESSAGE_BUDGET: f64 = 3.0e6;
const TRACK_BUDGET: f64 = 300_000.0;
const LISTED_WINDOWS: usize = 20_000;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum StoreOverflowIn {
    DropOldest,
    RejectNew,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum TerminalOverflowIn {
    DropOldest,
    DropNewest,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
enum PayloadIn {
    StoreAndForward { buffer_msgs: u32, overflow: StoreOverflowIn },
    BentPipe {},
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct AlternativeIn {
    name: String,
    walker: WalkerIn,
    payload: PayloadIn,
    gateways: Vec<String>,
    cost: Nullable<CostIn>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum MotionIn {
    Stationary {},
    GreatCircle { course_deg: f64, speed_kn: f64 },
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct VesselIn {
    id: String,
    lat_deg: f64,
    lon_deg: f64,
    motion: MotionIn,
    report_phase_s: f64,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct TerminalIn {
    elevation_mask_deg: f64,
    report_interval_s: f64,
    buffer_msgs: u32,
    overflow: TerminalOverflowIn,
    tx_per_slot: u32,
    initial_backlog_msgs: u32,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct GatewayIn {
    id: String,
    lat_deg: f64,
    lon_deg: f64,
    elevation_mask_deg: f64,
    antennas: u32,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum RatingBasis {
    Gross,
    Net,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct UplinkIn {
    rating_msgs_per_sat_per_day: f64,
    rating_basis: RatingBasis,
    cohort_share: f64,
    loss_probability: f64,
    ack_loss_probability: f64,
    max_attempts: u32,
    retry_backoff_s: f64,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct DownlinkIn {
    rate_msgs_per_s: f64,
    loss_probability: f64,
    ack_loss_probability: f64,
    max_attempts: u32,
    retry_backoff_s: f64,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ModeIn {
    name: String,
    failed_satellites: Vec<String>,
    unavailable_gateways: Vec<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct GroundTrackIn {
    start_min: f64,
    end_min: f64,
    step_s: f64,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct OutputsIn {
    per_vessel: bool,
    per_satellite: bool,
    ground_track: Nullable<GroundTrackIn>,
    timeline_vessels: Vec<String>,
    queue_trace_vessel: Nullable<String>,
}

struct Alternative {
    name: String,
    config: WalkerConfig,
    payload: PayloadMode,
    store: (usize, SatelliteOverflow),
    gateways: Vec<String>,
    cost: Option<CostIn>,
}

struct Plan {
    question: String,
    promise: PromiseIn,
    limit_ms: i64,
    freshness_ms: Option<i64>,
    rule: Rule,
    horizon_ms: i64,
    access_step_s: f64,
    window: Interval,
    seeds: Vec<u64>,
    alternatives: Vec<Alternative>,
    vessel_ids: Vec<String>,
    vessel_sites: Vec<Site>,
    vessel_mask: f64,
    gateway_ids: Vec<String>,
    gateway_sites: Vec<Site>,
    gateway_masks: Vec<f64>,
    antennas: Vec<u32>,
    network: NetworkConfig,
    uplink_in: UplinkIn,
    modes: Vec<ModeIn>,
    outputs: OutputsIn,
    timeline: Vec<usize>,
    trace_vessel: Option<usize>,
}

fn ms(path: &str, value: f64, per_unit: i128, what: &str) -> Checked<i64> {
    fixed(path, value, per_unit, what)
}

fn degrees(path: &str, value: f64) -> Checked<Radians> {
    Radians::from_degrees(value).ok_or_else(|| InputError::new(Code::Range, path, "angle not finite"))
}

fn probability(path: &str, value: f64) -> Checked<f64> {
    within(path, value, 0.0, 0.4, "probability (validated envelope 0-0.4)")
}

#[allow(clippy::too_many_lines)]
fn parse(inputs: &Value, env: &mut Envelope) -> Checked<Plan> {
    let p = "inputs";
    let o = keys(
        inputs,
        p,
        &[
            "question",
            "horizon_h",
            "slot_s",
            "access_step_s",
            "measurement_window_h",
            "seeds",
            "promise",
            "alternatives",
            "vessels",
            "terminal",
            "gateways",
            "uplink",
            "downlink",
            "ground_latency_s",
            "modes",
            "outputs",
        ],
    )?;
    let question: String = field(o, "question", p)?;
    let slot_s = within_int(&join(p, "slot_s"), field(o, "slot_s", p)?, 1, 60, "slot")? as i64;
    let slot_ms = slot_s * 1_000;
    let horizon_h: f64 = field(o, "horizon_h", p)?;
    within(&join(p, "horizon_h"), horizon_h, 0.01, 336.0, "horizon")?;
    let horizon_ms = ms(&join(p, "horizon_h"), horizon_h, 3_600_000, "horizon")?;
    if horizon_ms % slot_ms != 0 {
        return Err(InputError::new(Code::Inconsistent, &join(p, "horizon_h"), "the horizon must be a whole number of slots"));
    }
    let access_step_s = within(&join(p, "access_step_s"), field(o, "access_step_s", p)?, 1.0, 120.0, "access step")?;
    let w: [f64; 2] = field(o, "measurement_window_h", p)?;
    let at = join(p, "measurement_window_h");
    let window = Interval { from: ms(&at, w[0], 3_600_000, "window start")?, to: ms(&at, w[1], 3_600_000, "window end")? };
    if !(0 <= window.from && window.from < window.to && window.to <= horizon_ms) {
        return Err(InputError::new(Code::Inconsistent, &at, "need 0 <= start < end <= horizon_h"));
    }
    let seeds: Vec<u64> = list(o, "seeds", p, 1, 8)?;
    let mut sorted = seeds.clone();
    sorted.sort_unstable();
    sorted.dedup();
    if sorted.len() != seeds.len() {
        return Err(InputError::new(Code::Inconsistent, &join(p, "seeds"), "seeds must be distinct"));
    }
    let promise: PromiseIn = typed(o.get("promise").unwrap_or(&Value::Null), &join(p, "promise"))?;
    let at = join(p, "promise.max_gap_min");
    within(&at, promise.max_gap_min, 0.01, 10_080.0, "promise gap")?;
    let limit_ms = ms(&at, promise.max_gap_min, 60_000, "promise gap")?;
    let freshness_ms = match promise.freshness_limit_min.0 {
        None => None,
        Some(v) => {
            let at = join(p, "promise.freshness_limit_min");
            within(&at, v, 0.01, 10_080.0, "freshness limit")?;
            Some(ms(&at, v, 60_000, "freshness limit")?)
        }
    };

    let alts_in: Vec<AlternativeIn> = list(o, "alternatives", p, 1, 8)?;
    unique(&join(p, "alternatives"), alts_in.iter().map(|a| a.name.as_str()))?;
    let mut alternatives = Vec::new();
    for (i, a) in alts_in.iter().enumerate() {
        let at = format!("{p}.alternatives[{i}]");
        let config = a.walker.config(&join(&at, "walker"), env)?;
        if let Some(c) = &a.cost.0 {
            c.check(&join(&at, "cost"))?;
        }
        let (payload, store) = match &a.payload {
            PayloadIn::StoreAndForward { buffer_msgs, overflow } => {
                let size = within_int(&join(&at, "payload.buffer_msgs"), u64::from(*buffer_msgs), 1, 10_000_000, "on-board store")?;
                let rule = match overflow {
                    StoreOverflowIn::DropOldest => SatelliteOverflow::DropOldest,
                    StoreOverflowIn::RejectNew => SatelliteOverflow::RejectNew,
                };
                (PayloadMode::StoreAndForward, (size as usize, rule))
            }
            PayloadIn::BentPipe {} => (PayloadMode::BentPipe, (0, SatelliteOverflow::RejectNew)),
        };
        alternatives.push(Alternative {
            name: a.name.clone(),
            config,
            payload,
            store,
            gateways: a.gateways.clone(),
            cost: a.cost.0.clone(),
        });
    }

    let terminal: TerminalIn = typed(o.get("terminal").unwrap_or(&Value::Null), &join(p, "terminal"))?;
    let tp = join(p, "terminal");
    let vessel_mask = within(&join(&tp, "elevation_mask_deg"), terminal.elevation_mask_deg, 0.0, 60.0, "elevation mask")?.to_radians();
    within(&join(&tp, "report_interval_s"), terminal.report_interval_s, 1.0, SECONDS_PER_DAY, "report interval")?;
    let report_interval_ms = ms(&join(&tp, "report_interval_s"), terminal.report_interval_s, 1_000, "report interval")?;
    if report_interval_ms % slot_ms != 0 {
        return Err(InputError::new(
            Code::Inconsistent,
            &join(&tp, "report_interval_s"),
            "the report interval must be a whole number of slots",
        ));
    }
    within_int(&join(&tp, "buffer_msgs"), u64::from(terminal.buffer_msgs), 1, 100_000, "terminal buffer")?;
    within_int(&join(&tp, "tx_per_slot"), u64::from(terminal.tx_per_slot), 1, 100, "transmissions per slot")?;
    within_int(
        &join(&tp, "initial_backlog_msgs"),
        u64::from(terminal.initial_backlog_msgs),
        0,
        u64::from(terminal.buffer_msgs),
        "initial backlog (at most the buffer)",
    )?;

    let vessels: Vec<VesselIn> = list(o, "vessels", p, 1, 5_000)?;
    unique(&join(p, "vessels"), vessels.iter().map(|v| v.id.as_str()))?;
    let mut vessel_sites = Vec::new();
    let mut phases = Vec::new();
    for (i, v) in vessels.iter().enumerate() {
        let at = format!("{p}.vessels[{i}]");
        within(&join(&at, "lat_deg"), v.lat_deg, -90.0, 90.0, "latitude")?;
        within(&join(&at, "lon_deg"), v.lon_deg, -180.0, 180.0, "longitude")?;
        let motion = match &v.motion {
            MotionIn::Stationary {} => Motion::Stationary,
            MotionIn::GreatCircle { course_deg, speed_kn } => Motion::GreatCircle {
                course: degrees(
                    &join(&at, "motion.course_deg"),
                    within(&join(&at, "motion.course_deg"), *course_deg, 0.0, 360.0, "course")?,
                )?,
                speed_kn: within(&join(&at, "motion.speed_kn"), *speed_kn, 0.0, 40.0, "speed")?,
            },
        };
        vessel_sites.push(Site::new(degrees(&at, v.lat_deg)?, degrees(&at, v.lon_deg)?, motion));
        within(&join(&at, "report_phase_s"), v.report_phase_s, 0.0, SECONDS_PER_DAY, "report phase")?;
        let phase = ms(&join(&at, "report_phase_s"), v.report_phase_s, 1_000, "report phase")?;
        if phase % slot_ms != 0 || phase >= report_interval_ms {
            return Err(InputError::new(
                Code::Inconsistent,
                &join(&at, "report_phase_s"),
                "the phase must be a whole number of slots below the report interval",
            ));
        }
        phases.push(phase);
    }

    let gateways: Vec<GatewayIn> = list(o, "gateways", p, 0, 64)?;
    unique(&join(p, "gateways"), gateways.iter().map(|g| g.id.as_str()))?;
    let mut gateway_sites = Vec::new();
    let mut gateway_masks = Vec::new();
    let mut antennas = Vec::new();
    for (i, g) in gateways.iter().enumerate() {
        let at = format!("{p}.gateways[{i}]");
        within(&join(&at, "lat_deg"), g.lat_deg, -90.0, 90.0, "latitude")?;
        within(&join(&at, "lon_deg"), g.lon_deg, -180.0, 180.0, "longitude")?;
        gateway_sites.push(Site::new(degrees(&at, g.lat_deg)?, degrees(&at, g.lon_deg)?, Motion::Stationary));
        gateway_masks.push(within(&join(&at, "elevation_mask_deg"), g.elevation_mask_deg, 0.0, 60.0, "elevation mask")?.to_radians());
        antennas.push(within_int(&join(&at, "antennas"), u64::from(g.antennas), 1, 64, "antennas")? as u32);
    }

    let uplink: UplinkIn = typed(o.get("uplink").unwrap_or(&Value::Null), &join(p, "uplink"))?;
    let up = join(p, "uplink");
    within(&join(&up, "rating_msgs_per_sat_per_day"), uplink.rating_msgs_per_sat_per_day, 1.0, 1.0e9, "uplink rating")?;
    within(&join(&up, "cohort_share"), uplink.cohort_share, 1e-9, 1.0, "cohort share")?;
    if uplink.cohort_share <= 0.0 {
        return Err(InputError::new(Code::Range, &join(&up, "cohort_share"), "cohort share must be positive"));
    }
    let up_loss = probability(&join(&up, "loss_probability"), uplink.loss_probability)?;
    let up_ack = probability(&join(&up, "ack_loss_probability"), uplink.ack_loss_probability)?;
    if uplink.rating_basis == RatingBasis::Net && (up_loss > 0.0 || up_ack > 0.0) {
        return Err(InputError::new(
            Code::Inconsistent,
            &join(&up, "rating_basis"),
            "a net rating already includes losses at its operating point; set both uplink loss probabilities to 0 (never apply loss twice)",
        ));
    }
    within_int(&join(&up, "max_attempts"), u64::from(uplink.max_attempts), 1, 20, "attempts")?;
    within(&join(&up, "retry_backoff_s"), uplink.retry_backoff_s, 0.0, SECONDS_PER_DAY, "backoff")?;
    let downlink: DownlinkIn = typed(o.get("downlink").unwrap_or(&Value::Null), &join(p, "downlink"))?;
    let dn = join(p, "downlink");
    within(&join(&dn, "rate_msgs_per_s"), downlink.rate_msgs_per_s, 1e-6, 1.0e6, "downlink rate")?;
    within_int(&join(&dn, "max_attempts"), u64::from(downlink.max_attempts), 1, 20, "attempts")?;
    within(&join(&dn, "retry_backoff_s"), downlink.retry_backoff_s, 0.0, SECONDS_PER_DAY, "backoff")?;
    let ground_latency_s: f64 = field(o, "ground_latency_s", p)?;
    within(&join(p, "ground_latency_s"), ground_latency_s, 0.0, 600.0, "ground latency")?;

    for (i, a) in alternatives.iter().enumerate() {
        let at = format!("{p}.alternatives[{i}].gateways");
        unique(&at, a.gateways.iter().map(String::as_str))?;
        if let Some(bad) = a.gateways.iter().find(|id| !gateways.iter().any(|g| &g.id == *id)) {
            return Err(InputError::new(Code::Inconsistent, &at, format!("unknown gateway `{bad}`")));
        }
    }
    let modes: Vec<ModeIn> = list(o, "modes", p, 1, 4)?;
    unique(&join(p, "modes"), modes.iter().map(|m| m.name.as_str()))?;
    for (i, m) in modes.iter().enumerate() {
        let at = format!("{p}.modes[{i}]");
        for a in &alternatives {
            let ids: Vec<String> = (0..a.config.planes)
                .flat_map(|pl| (0..a.config.satellites / a.config.planes).map(move |s| format!("p{}s{}", pl + 1, s + 1)))
                .collect();
            if let Some(bad) = m.failed_satellites.iter().find(|id| !ids.contains(id)) {
                return Err(InputError::new(
                    Code::Inconsistent,
                    &join(&at, "failed_satellites"),
                    format!("`{bad}` is not a satellite of alternative `{}`", a.name),
                ));
            }
        }
        if let Some(bad) = m.unavailable_gateways.iter().find(|id| !gateways.iter().any(|g| &g.id == *id)) {
            return Err(InputError::new(Code::Inconsistent, &join(&at, "unavailable_gateways"), format!("unknown gateway `{bad}`")));
        }
    }
    let outputs: OutputsIn = typed(o.get("outputs").unwrap_or(&Value::Null), &join(p, "outputs"))?;
    let op = join(p, "outputs");
    let find = |id: &str, at: &str| {
        vessels.iter().position(|v| v.id == id).ok_or_else(|| InputError::new(Code::Inconsistent, at, format!("unknown vessel `{id}`")))
    };
    if outputs.timeline_vessels.len() > MAX_TIMELINE_VESSELS {
        return Err(InputError::new(
            Code::Range,
            &join(&op, "timeline_vessels"),
            format!("at most {MAX_TIMELINE_VESSELS} timeline vessels (each adds every message to the result)"),
        ));
    }
    unique(&join(&op, "timeline_vessels"), outputs.timeline_vessels.iter().map(String::as_str))?;
    let timeline = outputs.timeline_vessels.iter().map(|id| find(id, &join(&op, "timeline_vessels"))).collect::<Checked<Vec<_>>>()?;
    let trace_vessel = match &outputs.queue_trace_vessel.0 {
        Some(id) => Some(find(id, &join(&op, "queue_trace_vessel"))?),
        None => None,
    };
    if let Some(g) = &outputs.ground_track.0 {
        let at = join(&op, "ground_track");
        let h = horizon_ms as f64 / 60_000.0;
        within(&join(&at, "start_min"), g.start_min, 0.0, h, "track start")?;
        within(&join(&at, "end_min"), g.end_min, g.start_min, h, "track end")?;
        within(&join(&at, "step_s"), g.step_s, 1.0, 3_600.0, "track step")?;
        let points = (g.end_min - g.start_min) * 60.0 / g.step_s;
        let sats: usize = alternatives.iter().map(|a| a.config.satellites as usize).sum();
        if points * sats as f64 > TRACK_BUDGET {
            return Err(InputError::new(
                Code::Range,
                &at,
                format!("ground track would hold {:.0} points; the limit is {TRACK_BUDGET}", points * sats as f64),
            ));
        }
    }

    // Budgets.
    let span_s = horizon_ms as f64 / 1_000.0 + LOOKAHEAD_S;
    let sats_total: usize = alternatives.iter().map(|a| a.config.satellites as usize).sum();
    check_budget(env, &join(p, "vessels"), sats_total, vessels.len() + gateways.len(), span_s, access_step_s);
    let slots = (horizon_ms / slot_ms) as f64;
    let work: f64 = alternatives
        .iter()
        .map(|a| slots * (vessels.len() + a.config.satellites as usize) as f64 * (modes.len() * seeds.len()) as f64)
        .sum();
    env.at_most(
        "simulation_steps",
        &join(p, "horizon_h"),
        work,
        SIM_BUDGET,
        "vessel and satellite slot steps over all alternatives, modes and seeds",
    );
    let messages = vessels.len() as f64 * (horizon_ms as f64 / report_interval_ms as f64 + f64::from(terminal.initial_backlog_msgs));
    env.at_most("messages_per_run", &join(p, "vessels"), messages, MESSAGE_BUDGET, "messages generated in one simulated run");
    env.close()?;

    let up_rate = uplink.rating_msgs_per_sat_per_day * uplink.cohort_share / SECONDS_PER_DAY / 1_000.0;
    let network = NetworkConfig {
        slot_ms,
        horizon_ms,
        report_interval_ms,
        report_phase_ms: phases,
        terminal_buffer: terminal.buffer_msgs as usize,
        terminal_overflow: match terminal.overflow {
            TerminalOverflowIn::DropOldest => TerminalOverflow::DropOldest,
            TerminalOverflowIn::DropNewest => TerminalOverflow::DropNewest,
        },
        tx_per_slot: terminal.tx_per_slot,
        uplink: Link {
            msgs_per_ms: up_rate,
            loss: up_loss,
            ack_loss: up_ack,
            max_attempts: uplink.max_attempts,
            backoff_ms: ms(&join(&up, "retry_backoff_s"), uplink.retry_backoff_s, 1_000, "backoff")?,
        },
        downlink: Link {
            msgs_per_ms: downlink.rate_msgs_per_s / 1_000.0,
            loss: probability(&join(&dn, "loss_probability"), downlink.loss_probability)?,
            ack_loss: probability(&join(&dn, "ack_loss_probability"), downlink.ack_loss_probability)?,
            max_attempts: downlink.max_attempts,
            backoff_ms: ms(&join(&dn, "retry_backoff_s"), downlink.retry_backoff_s, 1_000, "backoff")?,
        },
        payload: PayloadMode::StoreAndForward,
        satellite_buffer: 0,
        satellite_overflow: SatelliteOverflow::RejectNew,
        ground_latency_ms: ms(&join(p, "ground_latency_s"), ground_latency_s, 1_000, "ground latency")?,
        initial_backlog: terminal.initial_backlog_msgs as usize,
    };
    Ok(Plan {
        question,
        rule: Rule { limit: limit_ms, comparison: promise.comparison.core(), policy: promise.edge_policy.core() },
        promise,
        limit_ms,
        freshness_ms,
        horizon_ms,
        access_step_s,
        window,
        seeds,
        alternatives,
        vessel_ids: vessels.iter().map(|v| v.id.clone()).collect(),
        vessel_sites,
        vessel_mask,
        gateway_ids: gateways.iter().map(|g| g.id.clone()).collect(),
        gateway_sites,
        gateway_masks,
        antennas,
        network,
        uplink_in: uplink,
        modes,
        outputs,
        timeline,
        trace_vessel,
    })
}

/// Longest interval inside `[from, to]` not covered by `merged` windows, and covered time.
fn out_of_view(merged: &[crate::access::Window], from: f64, to: f64) -> (f64, f64) {
    let mut cursor = from;
    let mut longest = 0.0f64;
    let mut covered = 0.0;
    for w in merged {
        if w.end <= from {
            continue;
        }
        if w.start >= to {
            break;
        }
        longest = longest.max(w.start.max(cursor) - cursor);
        covered += w.end.min(to) - w.start.max(from);
        cursor = cursor.max(w.end);
    }
    (longest.max(to - cursor.min(to)), covered)
}

fn reason_text(r: DropReason) -> &'static str {
    match r {
        DropReason::TerminalOverflow => "terminal_overflow",
        DropReason::UplinkRetryExhausted => "uplink_retry_exhausted",
        DropReason::SatelliteOverflow => "satellite_overflow",
        DropReason::DownlinkRetryExhausted => "downlink_retry_exhausted",
    }
}

fn fate_text(m: &MessageLog) -> &'static str {
    match m.fate {
        Fate::Delivered => "delivered",
        Fate::Pending if m.at_terminal() => "pending_terminal",
        Fate::Pending => "pending_on_board",
        Fate::Dropped(r) => reason_text(r),
    }
}

struct VesselRun {
    summary: GapSummary,
    status: Status,
    margin: Option<i64>,
    latencies: Vec<f64>,
}

struct RunSummary {
    seed: u64,
    failing: usize,
    undetermined: usize,
    worst: Option<(usize, Interval, Option<i64>)>,
    cause_text: String,
}

struct ModeGeometry {
    failed: Vec<bool>,
    gateway_state: Vec<&'static str>,
    gateway_contacts: Vec<Vec<Contact>>,
    vessel_merged: Vec<Vec<crate::access::Window>>,
}

fn counted_receipts(plan: &Plan, messages: &[MessageLog], vessels: usize) -> Vec<Vec<(i64, usize)>> {
    let mut per: Vec<Vec<(i64, usize)>> = vec![Vec::new(); vessels];
    for (i, m) in messages.iter().enumerate() {
        if let Some(r) = m.received_ms {
            if plan.freshness_ms.is_none_or(|f| r - m.generated_ms <= f) {
                per[m.vessel as usize].push((r, i));
            }
        }
    }
    for list in &mut per {
        list.sort_unstable();
    }
    per
}

fn journey(m: &MessageLog) -> Value {
    json!({
        "generated_min": minutes(m.generated_ms), "uplinked_min": m.uplinked_ms.map(minutes),
        "downlinked_min": m.downlinked_ms.map(minutes), "received_min": m.received_ms.map(minutes),
        "uplink_attempts": m.uplink_attempts, "fate": fate_text(m),
    })
}

/// Explains a governing gap through the first report generated after the gap opened: the
/// time until it was generated, its terminal queueing, its on-board (or relay) wait and the
/// ground latency. When that report closes the gap the four parts sum exactly to the gap.
fn cause(
    payload: PayloadMode,
    out: &RunOutput,
    receipts: &[(i64, usize)],
    vessel: usize,
    gap: Interval,
    summary: &GapSummary,
    merged: &[crate::access::Window],
) -> (Value, String) {
    let kind = if summary.interior == Some(gap) {
        "interior"
    } else if summary.leading == gap {
        "leading_edge"
    } else {
        "trailing_edge"
    };
    let opened = receipts.iter().any(|(r, _)| *r == gap.from);
    let closing = receipts.iter().find(|(r, _)| *r == gap.to).map(|&(_, i)| &out.messages[i]);
    let (longest_dark, covered) = out_of_view(merged, gap.from as f64 / 1_000.0, gap.to as f64 / 1_000.0);
    let mine = || out.messages.iter().filter(|m| m.vessel as usize == vessel);
    let mut dropped: std::collections::BTreeMap<&str, u64> = std::collections::BTreeMap::new();
    let (mut generated, mut later, mut pending) = (0u64, 0u64, 0u64);
    for m in mine().filter(|m| m.generated_ms >= gap.from && m.generated_ms < gap.to) {
        generated += 1;
        match m.fate {
            Fate::Dropped(r) => *dropped.entry(reason_text(r)).or_default() += 1,
            Fate::Pending => pending += 1,
            Fate::Delivered if m.received_ms.is_some_and(|r| r > gap.to) => later += 1,
            Fate::Delivered => {}
        }
    }
    let next = mine().filter(|m| m.generated_ms >= gap.from).min_by_key(|m| m.generated_ms);
    let relay = payload == PayloadMode::BentPipe;
    let parts = next.and_then(|m| {
        let (u, d, r) = (m.uplinked_ms?, m.downlinked_ms?, m.received_ms?);
        Some([
            (m.generated_ms - gap.from, "until_next_report"),
            (u - m.generated_ms, "terminal_queue"),
            (d - u, if relay { "relay" } else { "on_board" }),
            (r - d, "ground"),
        ])
    });
    let describe = |what: &str, v: i64| -> String {
        let t = minutes_text(v);
        match what {
            "until_next_report" => format!("the reporting cadence ({t} until the next report)"),
            "terminal_queue" => format!(
                "terminal queueing ({t}; the vessel's longest stretch without a working satellite was {})",
                minutes_text((longest_dark * 1_000.0) as i64)
            ),
            "on_board" => format!("on-board storage waiting for a gateway pass ({t})"),
            "relay" => format!("relay through the gateway ({t})"),
            _ => format!("ground latency ({t})"),
        }
    };
    let mut text = match kind {
        "trailing_edge" if closing.is_none() => format!("no receipt after {}; ", clock(gap.from)),
        "leading_edge" if !opened => format!("no receipt before {}; ", clock(gap.to)),
        _ => String::new(),
    };
    let dominant = match (next, parts) {
        (None, _) => "no report was generated after the gap opened".to_string(),
        (Some(m), _) if matches!(m.fate, Fate::Dropped(_)) => {
            format!("the next report (generated {}) was lost: {}", clock(m.generated_ms), fate_text(m).replace('_', " "))
        }
        (Some(m), None) => {
            format!("the next report (generated {}) was still {} at the horizon", clock(m.generated_ms), fate_text(m).replace('_', " "))
        }
        (Some(m), Some(parts)) => {
            let top = parts.iter().max_by_key(|p| p.0).copied().unwrap_or((0, "ground"));
            let sum: i64 = parts.iter().map(|p| p.0).sum();
            let split = parts.iter().map(|p| format!("{} {}", minutes_text(p.0), p.1.replace('_', " "))).collect::<Vec<_>>().join(" + ");
            if sum == gap.length() {
                text.push_str(&format!("gap {} = {split}; ", minutes_text(gap.length())));
            } else {
                text.push_str(&format!(
                    "the next report (generated {}) arrived at {} ({split}); ",
                    clock(m.generated_ms),
                    m.received_ms.map(clock).unwrap_or_default()
                ));
            }
            describe(top.1, top.0)
        }
    };
    text.push_str(&format!("dominant: {dominant}"));
    let lost: u64 = dropped.values().sum();
    if lost > 0 {
        text.push_str(&format!(
            "; {lost} report(s) generated in the gap were lost ({})",
            dropped.keys().copied().collect::<Vec<_>>().join(", ")
        ));
    }
    if pending > 0 {
        text.push_str(&format!("; {pending} still pending at the horizon"));
    }
    let value = json!({
        "kind": kind,
        "next_report": next.map(journey),
        "decomposition_min": parts.map(|p| p.iter().map(|(v, k)| ((*k).to_string(), json!(minutes(*v)))).collect::<serde_json::Map<String, Value>>()),
        "decomposition_closes_gap": parts.is_some_and(|p| p.iter().map(|x| x.0).sum::<i64>() == gap.length()),
        "closing_message": closing.map(journey),
        "vessel_longest_no_satellite_min": longest_dark / 60.0,
        "vessel_in_view_min": covered / 60.0,
        "generated_in_gap": generated, "delivered_after_gap": later, "dropped_in_gap": dropped, "pending_in_gap": pending,
        "dominant": dominant,
    });
    (value, text)
}

fn vessel_run(plan: &Plan, receipts: &[(i64, usize)], out: &RunOutput) -> VesselRun {
    let times: Vec<i64> = receipts.iter().map(|r| r.0).collect();
    let summary = summarize(&times, plan.window, plan.rule);
    // Receipts are quantised to slot ends and links to whole slots, so a gap is resolved to
    // about one slot either way: a margin below one slot decides nothing.
    let (status, margin) = within_resolution(judge(&summary, plan.rule), plan.network.slot_ms);
    let latencies = receipts
        .iter()
        .filter(|(r, _)| *r >= plan.window.from && *r <= plan.window.to)
        .map(|&(r, i)| minutes(r - out.messages[i].generated_ms))
        .collect();
    VesselRun { summary, status, margin, latencies }
}

/// The gaps of one vessel, each once: with no receipt inside, both edges are the same gap.
fn gaps_of(plan: &Plan, receipts: &[(i64, usize)], summary: &GapSummary) -> Vec<Interval> {
    let inside: Vec<i64> = receipts.iter().map(|r| r.0).filter(|t| *t >= plan.window.from && *t <= plan.window.to).collect();
    let mut gaps: Vec<Interval> = inside.windows(2).map(|w| Interval { from: w[0], to: w[1] }).collect();
    let edges = if inside.is_empty() { vec![summary.leading] } else { vec![summary.leading, summary.trailing] };
    // Edges enter the distribution when the policy counts them or when they prove a breach.
    gaps.extend(edges.into_iter().filter(|e| plan.rule.policy != EdgePolicy::InteriorOnly || plan.rule.breached_by(*e)));
    gaps
}

/// Time inside the window spent beyond the limit since the receipt that opened the gap.
fn beyond_limit(gap: Interval, limit: i64, window: Interval) -> i64 {
    (gap.to.min(window.to) - (gap.from + limit).max(window.from)).max(0)
}

/// Largest age of the freshest report received. Before a first receipt the age counts from
/// t = 0, a lower bound.
fn age_peak(window: Interval, mut order: Vec<(i64, i64)>) -> i64 {
    order.sort_unstable();
    let mut best: Option<i64> = None;
    let mut peak = 0;
    for (r, g) in order {
        if r > window.to {
            break;
        }
        if r > window.from {
            peak = peak.max(r - best.unwrap_or(0));
        }
        best = Some(best.map_or(g, |b| b.max(g)));
    }
    peak.max(window.to - best.unwrap_or(0))
}

fn mode_geometry(
    plan: &Plan,
    alt: &Alternative,
    sats: &[Satellite],
    mode: &ModeIn,
    vessel_contacts: &[Vec<Contact>],
    gateway_contacts: &[Vec<Contact>],
) -> ModeGeometry {
    let failed: Vec<bool> = sats.iter().map(|s| mode.failed_satellites.contains(&s.id)).collect();
    let gateway_contacts = gateway_contacts
        .iter()
        .zip(&plan.gateway_ids)
        .map(|(c, id)| if mode.unavailable_gateways.contains(id) || !alt.gateways.contains(id) { Vec::new() } else { c.clone() })
        .collect();
    let vessel_merged = vessel_contacts.iter().map(|c| union(c.iter().filter(|c| !failed[c.sat]).map(|c| c.window))).collect();
    let gateway_state = plan
        .gateway_ids
        .iter()
        .map(|id| {
            if !alt.gateways.contains(id) {
                "not_in_alternative"
            } else if mode.unavailable_gateways.contains(id) {
                "unavailable_in_mode"
            } else {
                "in_service"
            }
        })
        .collect();
    ModeGeometry { failed, gateway_state, gateway_contacts, vessel_merged }
}

#[allow(clippy::too_many_lines)]
fn run_mode(
    plan: &Plan,
    alt: &Alternative,
    sats: &[Satellite],
    geo: &ModeGeometry,
    vessel_contacts: &[Vec<Contact>],
) -> (Vec<Value>, Vec<RunSummary>, Value) {
    let mut cfg = plan.network.clone();
    cfg.payload = alt.payload;
    cfg.satellite_buffer = alt.store.0;
    cfg.satellite_overflow = alt.store.1;
    let geometry = RunGeometry {
        satellites: sats.len(),
        failed: &geo.failed,
        vessel_contacts,
        gateway_contacts: &geo.gateway_contacts,
        antennas: &plan.antennas,
    };
    let window_s = (plan.window.from as f64 / 1_000.0, plan.window.to as f64 / 1_000.0);
    let access: Vec<Value> = geo
        .vessel_merged
        .iter()
        .map(|m| {
            let s = wait_summary(m, window_s.0, window_s.1, plan.horizon_ms as f64 / 1_000.0 + LOOKAHEAD_S, 0.95);
            json!({"coverage_fraction": s.coverage_fraction, "p95_wait_min": s.quantile_s / 60.0, "max_wait_min": s.max_wait_s / 60.0, "censored": s.censored})
        })
        .collect();
    let mut runs = Vec::new();
    let mut summaries = Vec::new();
    let mut visual = Value::Null;
    for (k, &seed) in plan.seeds.iter().enumerate() {
        let out = network::simulate(&cfg, geometry, seed, if k == 0 { plan.trace_vessel } else { None });
        let counts = Counts::of(&out.messages);
        let receipts = counted_receipts(plan, &out.messages, plan.vessel_ids.len());
        let vessels: Vec<VesselRun> = receipts.iter().map(|r| vessel_run(plan, r, &out)).collect();
        let mut all_gaps: Vec<f64> = Vec::new();
        let mut all_latency: Vec<f64> = Vec::new();
        let mut out_of_promise = 0i64;
        let mut age = 0i64;
        for (v, run) in vessels.iter().enumerate() {
            for g in gaps_of(plan, &receipts[v], &run.summary) {
                all_gaps.push(minutes(g.length()));
                out_of_promise += beyond_limit(g, plan.limit_ms, plan.window);
            }
            all_latency.extend(&run.latencies);
            age = age.max(age_peak(plan.window, receipts[v].iter().map(|&(r, i)| (r, out.messages[i].generated_ms)).collect()));
        }
        let whole = plan.rule.policy == EdgePolicy::Whole;
        let open = |edge: usize| vessels.iter().filter(|v| v.summary.open[edge]).count();
        let failing = vessels.iter().filter(|v| v.status == Status::Fails).count();
        let undetermined = vessels.iter().filter(|v| v.status == Status::Undetermined).count();
        let worst = vessels
            .iter()
            .enumerate()
            .filter_map(|(i, v)| v.summary.governing.map(|g| (i, g, v.margin)))
            .max_by(|a, b| a.1.length().cmp(&b.1.length()).then(b.0.cmp(&a.0)));
        let (cause_value, cause_text): (Value, String) = match worst {
            Some((v, gap, _)) => cause(alt.payload, &out, &receipts[v], v, gap, &vessels[v].summary, &geo.vessel_merged[v]),
            None => (Value::Null, "no vessel has a governing gap (too few receipts for an interior-only promise)".to_string()),
        };
        let window_len = (plan.window.to - plan.window.from) as f64 * plan.vessel_ids.len() as f64;
        let dropped_by_vessel =
            |v: usize| out.messages.iter().filter(|m| m.vessel as usize == v && matches!(m.fate, Fate::Dropped(_))).count();
        let pending_by_vessel = |v: usize| out.messages.iter().filter(|m| m.vessel as usize == v && m.fate == Fate::Pending).count();
        let vessel_rows: Option<Vec<Value>> = plan.outputs.per_vessel.then(|| {
            vessels
                .iter()
                .enumerate()
                .map(|(v, r)| {
                    json!({
                        "id": plan.vessel_ids[v], "receipts": r.summary.receipts,
                        "max_gap_min": r.summary.governing.map(|g| minutes(g.length())),
                        "interior_max_gap_min": r.summary.interior.map(|g| minutes(g.length())),
                        "leading_edge_min": minutes(r.summary.leading.length()), "trailing_edge_min": minutes(r.summary.trailing.length()),
                        "edge_breach": r.summary.edge_breach, "open_edges": whole.then(|| json!({"start": r.summary.open[0], "end": r.summary.open[1]})),
                        "margin_min": r.margin.map(minutes), "status": r.status.as_str(),
                        "latency_min": tails(&mut r.latencies.clone()), "access": access[v],
                        "dropped": dropped_by_vessel(v), "pending": pending_by_vessel(v),
                    })
                })
                .collect()
        });
        let satellite_rows: Option<Vec<Value>> =
            plan.outputs.per_satellite.then(|| satellite_rows(plan, sats, geo, vessel_contacts, &out, &cfg));
        let gateway_rows: Vec<Value> = plan
            .gateway_ids
            .iter()
            .enumerate()
            .map(|(g, id)| {
                let merged = union(geo.gateway_contacts[g].iter().filter(|c| !geo.failed[c.sat]).map(|c| c.window));
                let horizon = plan.horizon_ms as f64 / 1_000.0;
                let contact = crate::stats::total(merged.iter().map(|w| (w.end.min(horizon) - w.start.max(0.0)).max(0.0)));
                json!({"id": id, "state": geo.gateway_state[g], "contact_s": contact, "busy_slots": out.gateways[g].busy_slots, "received": out.gateways[g].received})
            })
            .collect();
        let worst_margin = vessels.iter().filter_map(|v| v.margin).min();
        runs.push(json!({
            "seed": seed,
            "counts": {
                "generated": counts.generated, "initial_backlog": counts.initial_backlog, "delivered_unique": counts.delivered,
                "duplicate_receipts": out.duplicate_receipts,
                "dropped": {"terminal_overflow": counts.terminal_overflow, "uplink_retry_exhausted": counts.uplink_retry_exhausted,
                            "satellite_overflow": counts.satellite_overflow, "downlink_retry_exhausted": counts.downlink_retry_exhausted},
                "pending": {"terminal": counts.pending_terminal, "satellite": counts.pending_satellite},
                "conserved": counts.conserved(),
            },
            "fleet": {
                "vessels_total": vessels.len(), "vessels_meeting": vessels.iter().filter(|v| v.status == Status::Meets).count(),
                "vessels_failing": failing, "vessels_undetermined": undetermined,
                "max_gap_min": worst.map(|w| minutes(w.1.length())),
                "open_edges": whole.then(|| json!({"start": open(0), "end": open(1)})),
                "limiting_vessel": worst.map(|w| plan.vessel_ids[w.0].clone()),
                "limiting_gap": worst.map(|w| json!({"from_min": minutes(w.1.from), "to_min": minutes(w.1.to), "length_min": minutes(w.1.length()), "cause": cause_value})),
                "limiting_reason": cause_text.clone(),
                "gap_min": tails(&mut all_gaps), "latency_min": tails(&mut all_latency),
                "age_peak_min": minutes(age),
                "time_out_of_promise_fraction": out_of_promise as f64 / window_len,
                "worst_margin_min": worst_margin.map(minutes),
            },
            "vessels": vessel_rows, "satellites": satellite_rows, "gateways": gateway_rows,
        }));
        if k == 0 {
            visual = json!({
                "receipt_timeline": plan.timeline.iter().map(|&v| json!({
                    "vessel": plan.vessel_ids[v],
                    "messages": out.messages.iter().filter(|m| m.vessel as usize == v).map(|m| json!({
                        "generated_min": minutes(m.generated_ms), "uplinked_min": m.uplinked_ms.map(minutes),
                        "downlinked_min": m.downlinked_ms.map(minutes), "received_min": m.received_ms.map(minutes),
                        "fate": fate_text(m), "backlog": m.backlog,
                        "counted": m.received_ms.is_some_and(|r| plan.freshness_ms.is_none_or(|f| r - m.generated_ms <= f)),
                    })).collect::<Vec<_>>(),
                    "governing": vessels[v].summary.governing.map(|g| json!({"from_min": minutes(g.from), "to_min": minutes(g.to)})),
                    "status": vessels[v].status.as_str(),
                })).collect::<Vec<_>>(),
                "queue_trace": plan.trace_vessel.map(|v| json!({
                    "vessel": plan.vessel_ids[v],
                    "points": out.trace.iter().map(|t| json!({"t_min": minutes(t.t_ms), "event": t.event, "queue": t.queue,
                        "message_generated_min": minutes(out.messages[t.message].generated_ms)})).collect::<Vec<_>>(),
                    "truncated": out.trace.len() >= network::TRACE_LIMIT,
                })),
            });
        }
        summaries.push(RunSummary { seed, failing, undetermined, worst, cause_text });
    }
    (runs, summaries, visual)
}

fn satellite_rows(
    plan: &Plan,
    sats: &[Satellite],
    geo: &ModeGeometry,
    vessel_contacts: &[Vec<Contact>],
    out: &RunOutput,
    cfg: &NetworkConfig,
) -> Vec<Value> {
    let horizon = plan.horizon_ms as f64 / 1_000.0;
    let mut up_windows: Vec<Vec<crate::access::Window>> = vec![Vec::new(); sats.len()];
    let mut down_windows: Vec<Vec<crate::access::Window>> = vec![Vec::new(); sats.len()];
    for c in vessel_contacts.iter().flatten() {
        up_windows[c.sat].push(c.window);
    }
    for c in geo.gateway_contacts.iter().flatten() {
        down_windows[c.sat].push(c.window);
    }
    let contact = |w: &mut Vec<crate::access::Window>| -> f64 {
        w.sort_by(|a, b| a.start.total_cmp(&b.start));
        crate::stats::total(union(w.iter().copied()).iter().map(|w| (w.end.min(horizon) - w.start.max(0.0)).max(0.0)))
    };
    sats.iter()
        .enumerate()
        .map(|(i, s)| {
            let up = contact(&mut up_windows[i]);
            let down = contact(&mut down_windows[i]);
            let log = &out.satellites[i];
            json!({
                "id": s.id, "failed": geo.failed[i],
                "uplink": {"contact_s": up, "capacity_msgs": (cfg.uplink.msgs_per_ms * up * 1_000.0).floor(),
                           "attempts": log.uplink_attempts, "successes": log.uplink_successes, "busy_slots": log.uplink_busy_slots},
                "downlink": {"contact_s": down, "capacity_msgs": (cfg.downlink.msgs_per_ms * down * 1_000.0).floor(),
                             "assigned_capacity_msgs": log.downlink_capacity, "attempts": log.downlink_attempts, "successes": log.downlink_successes},
                "buffer_peak": log.buffer_peak, "buffer_end": log.buffer_end,
            })
        })
        .collect()
}

fn geometry_visual(plan: &Plan, sats: &[Satellite], vessel_contacts: &[Vec<Contact>], gateway_contacts: &[Vec<Contact>]) -> Value {
    let track = plan.outputs.ground_track.0.as_ref();
    let samples = |start_min: f64, end_min: f64, step_s: f64| -> Vec<f64> {
        let n = ((end_min - start_min) * 60.0 / step_s).floor() as usize;
        (0..=n).map(|k| start_min * 60.0 + k as f64 * step_s).collect()
    };
    let times = track.map(|g| samples(g.start_min, g.end_min, g.step_s)).unwrap_or_default();
    let round = |v: f64| (v * 1_000.0).round() / 1_000.0;
    let sat_tracks: Vec<Value> = if track.is_some() {
        sats.iter()
            .map(|s| {
                json!({"id": s.id, "points": times.iter().map(|&t| {
                    let (lat, lon) = s.orbit.sub_point_deg(t);
                    [round(t / 60.0), round(lat), round(lon)]
                }).collect::<Vec<_>>()})
            })
            .collect()
    } else {
        Vec::new()
    };
    let vessel_tracks: Vec<Value> = plan
        .vessel_sites
        .iter()
        .zip(&plan.vessel_ids)
        .map(|(site, id)| {
            let points: Vec<[f64; 3]> = if site.angular_speed() > 0.0 {
                let h = plan.horizon_ms as f64 / 1_000.0;
                (0..=48)
                    .map(|k| {
                        let t = h * f64::from(k) / 48.0;
                        let (lat, lon) = site.lat_lon_deg(t);
                        [round(t / 60.0), round(lat), round(lon)]
                    })
                    .collect()
            } else {
                let (lat, lon) = site.lat_lon_deg(0.0);
                vec![[0.0, round(lat), round(lon)]]
            };
            json!({"id": id, "points": points})
        })
        .collect();
    let horizon_min = minutes(plan.horizon_ms);
    let windows = |contacts: &[Contact], cap: usize| -> Vec<Value> {
        contacts
            .iter()
            .filter(|c| c.window.start / 60.0 < horizon_min)
            .take(cap)
            .map(|c| {
                json!([sats[c.sat].id, round(c.window.start / 60.0), round(c.window.end.min(plan.horizon_ms as f64 / 1_000.0) / 60.0)])
            })
            .collect()
    };
    json!({
        "ground_track": track.map(|g| json!({"start_min": g.start_min, "end_min": g.end_min, "step_s": g.step_s, "satellites": sat_tracks})),
        "vessels": vessel_tracks,
        "gateways": plan.gateway_ids.iter().zip(&plan.gateway_sites).map(|(id, s)| {
            let (lat, lon) = s.lat_lon_deg(0.0);
            json!({"id": id, "lat_deg": round(lat), "lon_deg": round(lon)})
        }).collect::<Vec<_>>(),
        "access_timeline": plan.timeline.iter().map(|&v| json!({"vessel": plan.vessel_ids[v], "windows": windows(&vessel_contacts[v], LISTED_WINDOWS)})).collect::<Vec<_>>(),
        "gateway_passes": plan.gateway_ids.iter().zip(gateway_contacts).map(|(id, c)| json!({"gateway": id, "windows": windows(c, LISTED_WINDOWS / 4)})).collect::<Vec<_>>(),
        "window_format": "[satellite, start_min, end_min]",
    })
}

/// Access windows that start inside the horizon and last less than one slot, excluding windows
/// cut by either end of the search span (their true length is unknown).
fn short_windows(per_station: &[Vec<Contact>], span: Span, horizon_ms: i64, slot_ms: i64) -> usize {
    let (horizon_s, slot_s) = (horizon_ms as f64 / 1_000.0, slot_ms as f64 / 1_000.0);
    per_station
        .iter()
        .flatten()
        .filter(|c| c.window.start > span.start && c.window.end < span.end && c.window.start < horizon_s)
        .filter(|c| c.window.end - c.window.start < slot_s)
        .count()
}

/// Runs a `fleet_service` scenario.
#[allow(clippy::too_many_lines)]
pub fn run(inputs: &Value, env: &mut Envelope) -> Checked<Value> {
    let plan = parse(inputs, env)?;
    let span = Span { start: 0.0, end: plan.horizon_ms as f64 / 1_000.0 + LOOKAHEAD_S, step: plan.access_step_s };
    let mut stations: Vec<Station> = plan.vessel_sites.iter().map(|s| Station { site: s.clone(), mask: plan.vessel_mask }).collect();
    stations.extend(plan.gateway_sites.iter().zip(&plan.gateway_masks).map(|(s, m)| Station { site: s.clone(), mask: *m }));
    let nv = plan.vessel_ids.len();
    let mut alternatives_out = Vec::new();
    let mut why = Vec::new();
    let mut meeting: Vec<(String, u32, Option<u128>)> = Vec::new();
    let mut unresolved_total = 0;
    let mut short_total = 0;
    for alt in &plan.alternatives {
        let sats = walker(&alt.config);
        let table = access_table(&sats, &stations, span);
        unresolved_total += table.unresolved_touches;
        let short = short_windows(&table.per_station, span, plan.horizon_ms, plan.network.slot_ms);
        short_total += short;
        let (vessel_contacts, gateway_contacts) = table.per_station.split_at(nv);
        let mut modes_out = Vec::new();
        let mut all_meet = true;
        let mut alt_lines: Vec<String> = Vec::new();
        let mut alt_worst_margin: Option<(i64, String, String)> = None;
        for mode in &plan.modes {
            let geo = mode_geometry(&plan, alt, &sats, mode, vessel_contacts, gateway_contacts);
            let available = alt.gateways.iter().any(|id| !mode.unavailable_gateways.contains(id));
            if !available {
                all_meet = false;
                alt_lines
                    .push(format!("{}: delivery unavailable — no gateway is available, so no receipt can reach the server", mode.name));
                modes_out.push(json!({"mode": mode.name, "verdict": "unavailable",
                    "reason": "no gateway available in this mode: delivery to the server is unavailable (never a zero gap)", "runs": [], "visual": null}));
                continue;
            }
            let (runs, summaries, visual) = run_mode(&plan, alt, &sats, &geo, vessel_contacts);
            let failing = summaries.iter().any(|s| s.failing > 0);
            let undetermined = summaries.iter().any(|s| s.undetermined > 0);
            let verdict = if failing {
                "fails"
            } else if undetermined {
                "undetermined"
            } else {
                "meets"
            };
            if verdict != "meets" {
                all_meet = false;
            }
            let worst = summaries
                .iter()
                .filter_map(|s| s.worst.map(|w| (s, w)))
                .max_by(|a, b| a.1 .1.length().cmp(&b.1 .1.length()).then(b.0.seed.cmp(&a.0.seed)));
            if let Some((s, (v, gap, margin))) = worst {
                let line = format!(
                    "{}: {} — worst vessel {} gap {} ({}–{}, seed {}): {}",
                    mode.name,
                    verdict,
                    plan.vessel_ids[v],
                    minutes_text(gap.length()),
                    clock(gap.from),
                    clock(gap.to),
                    s.seed,
                    s.cause_text
                );
                alt_lines.push(line);
                if let Some(m) = margin {
                    if alt_worst_margin.as_ref().is_none_or(|w| m < w.0) {
                        alt_worst_margin = Some((m, plan.vessel_ids[v].clone(), mode.name.clone()));
                    }
                }
            } else {
                alt_lines.push(format!("{}: {verdict} — no governing gap (too few receipts for an interior-only promise)", mode.name));
            }
            modes_out.push(json!({
                "mode": mode.name, "verdict": verdict,
                "failed_satellites": mode.failed_satellites, "unavailable_gateways": mode.unavailable_gateways,
                "seeds_failing": summaries.iter().filter(|s| s.failing > 0).count(),
                "seeds_undetermined": summaries.iter().filter(|s| s.undetermined > 0).count(),
                "runs": runs, "visual": visual,
            }));
        }
        let cost = alt.cost.as_ref().map(|c| c.cost(alt.config.satellites, alt.config.planes));
        if all_meet {
            meeting.push((alt.name.clone(), alt.config.satellites, cost.as_ref().map(|c| c.total_eur)));
        }
        let head = format!(
            "{} ({}, {}{}): {}",
            alt.name,
            walker_text(&alt.config),
            match alt.payload {
                PayloadMode::StoreAndForward => "store-and-forward",
                PayloadMode::BentPipe => "bent pipe",
            },
            cost.as_ref().map(|c| format!(", illustrative EUR {:.1}M", c.total_eur as f64 / 1.0e6)).unwrap_or_default(),
            if all_meet {
                alt_worst_margin
                    .as_ref()
                    .map(|(m, v, mode)| format!("meets every mode; tightest margin {} ({v}, {mode})", minutes_text(*m)))
                    .unwrap_or_else(|| "meets every mode".into())
            } else {
                "does not meet every mode".into()
            }
        );
        why.push(json!({"alternative": alt.name, "summary": head, "modes": alt_lines}));
        alternatives_out.push(json!({
            "name": alt.name, "walker": walker_text(&alt.config),
            "payload": match alt.payload { PayloadMode::StoreAndForward => json!({"mode": "store_and_forward", "buffer_msgs": alt.store.0}), PayloadMode::BentPipe => json!({"mode": "bent_pipe"}) },
            "gateways": alt.gateways,
            "cost": cost.map(|c| c.json()),
            "meets_all_modes": all_meet, "modes": modes_out,
            "unresolved_touches": table.unresolved_touches,
            "short_windows": short,
            "visual": geometry_visual(&plan, &sats, vessel_contacts, gateway_contacts),
        }));
    }
    let smallest = meeting.iter().min_by_key(|m| (m.1, m.2.unwrap_or(u128::MAX))).map(|m| m.0.clone());
    let cheapest = meeting.iter().filter(|m| m.2.is_some()).min_by_key(|m| m.2).map(|m| m.0.clone());
    let names: Vec<String> = meeting.iter().map(|m| m.0.clone()).collect();
    let verdict = if names.is_empty() {
        format!(
            "No alternative meets the promise for every simulated vessel in every mode and seed ({} alternatives simulated).",
            plan.alternatives.len()
        )
    } else {
        format!(
            "{} of {} alternatives meet the promise for every simulated vessel in every mode and seed: {}. Smallest: {}. Cheapest (illustrative prices): {}. Simulated evidence only.",
            names.len(),
            plan.alternatives.len(),
            names.join(", "),
            smallest.clone().unwrap_or_default(),
            cheapest.clone().unwrap_or_else(|| "no cost given".into())
        )
    };
    let uplink = &plan.uplink_in;
    let mut not_evidence = vec![
        "Measured delivery at the customer's server: these receipts are simulated and conditional on the stated link, loss and capacity assumptions; a Test needs receiver logs (receipt_audit).".to_string(),
        format!(
            "A fleet larger than the {} simulated vessels: their load is represented only through cohort_share = {} of each satellite's uplink rating; local density, contention and interference are not simulated.",
            plan.vessel_ids.len(),
            uplink.cohort_share
        ),
        format!("Continuous service beyond the simulated {} h horizon or outside the measurement window.", plan.horizon_ms as f64 / 3_600_000.0),
        "Link budgets, interference, regulatory limits and supplier ratings: they are inputs here, not results.".to_string(),
        format!(
            "A probability of meeting the promise: \"every seed\" means the {} simulated seeds, a sample with no probability bound.",
            plan.seeds.len()
        ),
    ];
    if uplink.rating_basis == RatingBasis::Net {
        not_evidence.push("Other loss rates: the uplink rating is net at its stated operating point and cannot be extrapolated.".into());
    }
    let assumptions = [
        "Spherical Earth, circular orbits, first-order J2 secular rates; no drag, no attitude, no antenna patterns: visibility is an elevation-mask test.",
        "altitude_km is the mean orbit radius minus the Earth radius. Treating the mean elements as osculating elements for a separate J2 integration can move pass times by minutes per day.",
        "Uplink capacity is a per-satellite rate shared by the simulated cohort; downlink is a per-antenna rate; both are quantised per slot.",
        "Loss and acknowledgement loss are independent Bernoulli draws per transmission; real losses are correlated with geometry and load.",
        "Gateways are fixed with a fixed ground latency; ground network outages other than the listed modes are not modelled.",
    ];
    let mut limits = vec![
        "Time is slotted: a link is usable for a whole slot when the slot midpoint is inside a certified window, and a message served in a slot is stamped at the slot end. Latency is therefore late by up to one slot and, while every pass lasts at least one slot, a gap is off by about one slot either way; a vessel within one slot of the limit is reported undetermined, never met or failed.".to_string(),
        "Pass times come from first-order secular J2 rates. Interpreting the same elements as osculating in a J2 integration moved edges by tens of seconds within hours in validation row model.orbit.secular_vs_integrated. This sensitivity includes initialisation and cannot predict real pass error.".to_string(),
        "Routing is a fixed greedy rule (the visible working satellite with free capacity and the longest remaining pass), not an optimised schedule: adding a satellite or a gateway can occasionally lengthen a gap.".to_string(),
        "Results hold for the simulated horizon, window, modes and seeds only.".to_string(),
    ];
    if plan.rule.policy == EdgePolicy::Whole {
        limits.push("Each gap that touches the window is counted from receipt to receipt. A vessel without a receipt between t = 0 and the window, or between the window and the horizon, has an open edge: it fails when the silence already breaches the limit, and is undetermined otherwise.".to_string());
    }
    if short_total > 0 {
        limits.push(format!(
            "{short_total} access windows last less than one slot: such a pass is used for a whole slot when it contains a slot midpoint and missed otherwise, so a gap bounded by one can be off by more than one slot."
        ));
    }
    if unresolved_total > 0 {
        limits.push(format!(
            "{unresolved_total} short intervals near the elevation mask could not be resolved to 1 ms; each hides at most a grazing pass or dropout shorter than 1 ms, which is ignored."
        ));
    }
    Ok(json!({
        "basis": "simulated",
        "answer": {
            "question": plan.question,
            "promise_text": plan.promise.text(),
            "meets": names,
            "smallest_meeting": smallest,
            "cheapest_meeting": cheapest,
            "verdict": verdict,
            "why": why,
            "not_evidence_for": not_evidence,
        },
        "alternatives": alternatives_out,
        "assumptions": assumptions,
        "limits": limits,
        "evidence_needed": [
            "Receiver logs per vessel per required mode with a defined clock, message identity, duplicate handling, complete logging and both window edges.",
            "Supplier capacity with its basis (gross or net) and operating point, bound to a source locator.",
            "Gateway schedule and availability for every mode that the promise covers.",
            "Traffic density of the full fleet in each satellite footprint to replace the cohort-share assumption.",
        ],
    }))
}
