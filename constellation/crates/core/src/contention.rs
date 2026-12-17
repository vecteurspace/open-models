//! Regional variant of daily_capacity_screen. The source rates offered reports at a
//! stipulated contention loss. Reapplying loss, pooling regions or counting visibility
//! as extra decoding capacity would each change the question.

use crate::capacity_screen::reports_per_day;
use crate::constants::SECONDS_PER_DAY;
use crate::error::{Checked, Code, Envelope, InputError};
use crate::input::{field, join, keys, list, unique, within, within_int};
use serde::Deserialize;
use serde_json::{json, Value};

/// Floating-point tolerance for the conditional equation, not model uncertainty.
const GUARD: f64 = 1e-9;

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct WaveformIn {
    id: String,
    basis: String,
    airtime_s: f64,
    signal_width_hz: f64,
    replicas: u32,
    decoder_gain: u32,
    locator: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RegionIn {
    id: String,
    vessels: u64,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CellIn {
    region: String,
    usable_band_hz: f64,
    independent_beams: u32,
    covered_fraction: f64,
}

/// `meets` when capacity clears demand by more than the guard, `fails` when it falls short by more.
fn decide(capacity: f64, demand: f64) -> &'static str {
    if capacity >= demand * (1.0 + GUARD) {
        "meets"
    } else if capacity < demand * (1.0 - GUARD) {
        "fails"
    } else {
        "undetermined"
    }
}

/// Any `fails` fails; otherwise any `undetermined` leaves the whole undetermined.
fn worst(verdicts: &[&str]) -> &'static str {
    ["fails", "undetermined"].into_iter().find(|v| verdicts.contains(v)).unwrap_or("meets")
}

pub(super) fn run(inputs: &Value, env: &mut Envelope) -> Checked<Value> {
    let p = "inputs";
    let o = keys(inputs, p, &["report_interval_min", "capacity_sources", "selected_source", "loss_target", "regions", "modes"])?;
    let reports = reports_per_day(o, p)?;
    let loss_path = join(p, "loss_target");
    let loss = within(&loss_path, field(o, "loss_target", p)?, 1e-6, 0.5, "contention loss")?;
    env.require("loss_target", &loss_path, loss.to_bits() == 0.1_f64.to_bits(), "Only 10% contention loss is supported.");
    let mut sources = list::<WaveformIn>(o, "capacity_sources", p, 1, 1)?;
    let w = sources.remove(0);
    let at = "inputs.capacity_sources[0]";
    let selected: String = field(o, "selected_source", p)?;
    if w.id.trim().is_empty() || w.id != selected {
        return Err(InputError::new(Code::Inconsistent, "inputs.selected_source", "select the single named regional source"));
    }
    if w.basis != "assumed_waveform" {
        return Err(InputError::new(Code::Schema, &join(at, "basis"), "a regional rating requires assumed_waveform"));
    }
    let airtime = within(&join(at, "airtime_s"), w.airtime_s, 1e-3, 60.0, "airtime")?;
    let width = within(&join(at, "signal_width_hz"), w.signal_width_hz, 1.0, 1e8, "signal width")?;
    within_int(&join(at, "replicas"), u64::from(w.replicas), 1, 2, "replicas")?;
    let replicas = f64::from(w.replicas);
    within_int(&join(at, "decoder_gain"), u64::from(w.decoder_gain), 1, 2, "independent decoder layers")?;
    let gain = f64::from(w.decoder_gain);
    if w.locator.trim().is_empty() {
        return Err(InputError::new(Code::Schema, &join(at, "locator"), "state where the assumed waveform numbers come from"));
    }
    let regions: Vec<RegionIn> = list(o, "regions", p, 1, 64)?;
    unique(&join(p, "regions"), regions.iter().map(|r| r.id.as_str()))?;
    for (j, r) in regions.iter().enumerate() {
        within_int(&format!("{p}.regions[{j}].vessels"), r.vessels, 0, 100_000_000, "vessels")?;
    }
    let raw: Vec<Value> = list(o, "modes", p, 1, 4)?;
    let mut modes: Vec<(String, Vec<CellIn>)> = Vec::new();
    for (i, mode) in raw.iter().enumerate() {
        let at = format!("{p}.modes[{i}]");
        let m = keys(mode, &at, &["name", "regions"])?;
        let name: String = field(m, "name", &at)?;
        let cells: Vec<CellIn> = list(m, "regions", &at, 1, 64)?;
        if cells.len() != regions.len() {
            return Err(InputError::new(Code::Inconsistent, &join(&at, "regions"), "list every region once, in `regions` order"));
        }
        for (j, (c, r)) in cells.iter().zip(&regions).enumerate() {
            let at = format!("{at}.regions[{j}]");
            if c.region != r.id {
                return Err(InputError::new(Code::Inconsistent, &join(&at, "region"), format!("expected region `{}`", r.id)));
            }
            let band = within(&join(&at, "usable_band_hz"), c.usable_band_hz, 1.0, 1e10, "usable band")?;
            within_int(&join(&at, "independent_beams"), u64::from(c.independent_beams), 1, 1_000, "independent beams")?;
            within(&join(&at, "covered_fraction"), c.covered_fraction, 0.0, 1.0, "time with all counted beams")?;
            if band < width {
                return Err(InputError::new(Code::Inconsistent, &join(&at, "usable_band_hz"), "narrower than one signal width"));
            }
            env.at_least(
                "band_ratio_min",
                &join(&at, "usable_band_hz"),
                band / width,
                20.0,
                "Allow at least twenty signal widths after guards.",
            );
            if c.covered_fraction > 0.0 {
                env.require(
                    "equal_beam_split",
                    &join(&at, "independent_beams"),
                    r.vessels % u64::from(c.independent_beams) == 0,
                    "Each disjoint beam needs the same whole number of terminals. Model unequal loads as separate regions.",
                );
                env.at_least(
                    "covered_airtimes",
                    &join(&at, "covered_fraction"),
                    c.covered_fraction * SECONDS_PER_DAY / airtime,
                    51.0 * replicas,
                    "Allow a start window of at least fifty airtimes and one guard airtime per replica.",
                );
            }
        }
        modes.push((name, cells));
    }
    unique(&join(p, "modes"), modes.iter().map(|(name, _)| name.as_str()))?;
    env.close()?;

    let hit = loss.powf(1.0 / replicas); // probability that one replica is hit, at the target
    let load = -(-hit).ln_1p(); // mean replicas of other messages in one replica's vulnerable area
    let (mut out, mut verdicts, mut unboosted) = (Vec::new(), Vec::new(), Vec::new());
    for (name, cells) in &modes {
        let (mut rows, mut cell_verdicts, mut controls) = (Vec::new(), Vec::new(), Vec::new());
        for (c, r) in cells.iter().zip(&regions) {
            // The difference between two uniform carrier centres is triangular.
            // Treat the resulting mean interference rate as Poisson.
            let x = width / (c.usable_band_hz - width);
            let overlap = x * (2.0 - x);
            let rate = load * gain / (2.0 * airtime * overlap * replicas);
            let capacity = rate * f64::from(c.independent_beams) * SECONDS_PER_DAY * c.covered_fraction;
            let demand = r.vessels * reports;
            let verdict = decide(capacity, demand as f64);
            let control = decide(capacity / gain, demand as f64);
            controls.push(control);
            cell_verdicts.push(verdict);
            rows.push(json!({
                "region": r.id, "demand_msgs_per_day": demand, "rate_per_beam_msgs_per_s": rate, "capacity_msgs_per_day": capacity,
                "margin_msgs_per_day": capacity - demand as f64, "utilisation": (capacity > 0.0).then_some(demand as f64 / capacity),
                "verdict": verdict, "overlap_probability": overlap,
                "gain_one_capacity_msgs_per_day": capacity / gain,
                "gain_one_verdict": control,
            }));
        }
        let verdict = worst(&cell_verdicts);
        verdicts.push(verdict);
        let control = worst(&controls);
        unboosted.push(control);
        out.push(json!({"mode": name, "verdict": verdict, "gain_one_verdict": control, "regions": rows}));
    }
    Ok(json!({
        "basis": "screening",
        "binding": {
            "status":"bound", "source": w.id, "basis": w.basis, "locator": w.locator,
            "formula": "For x = signal_width / (usable_band - signal_width), two carriers overlap with probability p = x (2 - x). Offered reports per beam per second = -ln(1 - loss_target^(1/replicas)) * decoder_gain / (2 * airtime_s * p * replicas).",
            "loss_basis": "Only random-access contention at 10% loss. This sets offered load once. No other loss factor is applied."
        },
        "operating_point": {"loss_target": loss, "replicas": w.replicas, "decoder_gain": w.decoder_gain, "replica_hit_probability": hit, "mean_overlapping_replicas": load},
        "demand": {"reports_per_day": reports, "unit": "messages/day", "formula": format!("vessels x {reports} reports/day in each region")},
        "modes": out,
        "verdict": worst(&verdicts),
        "gain_one_verdict": worst(&unboosted),
        "assumptions": [
            "Conditional on the assumed waveform. Each reported margin compares daily demand with offered capacity. Regions never pool capacity.",
            "All counted beams are present throughout covered_fraction. They serve equal, disjoint shares of the terminals. Additional satellites seeing the same terminals earn no capacity or diversity credit.",
            "Reports spread uniformly over that covered time. Each replica independently redraws its time, carrier and decoder layer. All replicas fit in separate frames with at least 50 airtimes of random start times and a guard airtime per frame.",
            "Uniform carrier centres over the occupied band less one signal width. Usable band already excludes Doppler and oscillator guards. Each decoder layer is an assumed independent resource."
        ],
        "limits": [
            "Interfering starts are Poisson over two airtimes at the mean overlap probability. The model assumes independent replica hits. Correlation and band edges can change actual losses.",
            "The 1e-9 relative tolerance addresses only numerical rounding. A narrow margin needs a packet simulation with the planned waveform and timing.",
            "This gives no evidence of delivery or receiver performance. Link losses, differential Doppler, capture, burst arrivals after gaps, acknowledgements, queues, downlink and ground outages are outside the calculation."
        ],
    }))
}
