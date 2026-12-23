//! `receipt_audit`: measured receipt logs or separately confirmed maxima, judged per vessel and
//! per required mode. Missing, duplicate or unqualified evidence can never clear the fleet; a
//! single valid breach fails it even when coverage is incomplete.

use crate::error::{Checked, Code, Envelope, InputError};
use crate::exact::Ratio;
use crate::gaps::{judge, summarize, EdgePolicy, Interval, Rule, Status};
use crate::input::{field, fixed, join, keys, list, typed, unique, within, Nullable, PromiseIn};
use crate::probe::UNIT;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;

const MAX_VESSELS: usize = 100_000;
const MAX_ROWS: usize = 2_000_000;

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RecordIn {
    vessel: String,
    mode: String,
    message_id: String,
    receipt_min: f64,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct MaximumIn {
    vessel: String,
    mode: String,
    max_gap_min: f64,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Report {
    AllPairs,
    ExceptionsOnly,
}

fn minutes(v: i64) -> f64 {
    v as f64 / UNIT as f64
}

fn exact(v: i64) -> String {
    Ratio::new(i128::from(v), UNIT).map_or_else(|| minutes(v).to_string(), Ratio::exact_text)
}

fn time(path: &str, value: f64, what: &str) -> Checked<i64> {
    within(path, value, -1.0e6, 1.0e6, what)?;
    fixed(path, value, UNIT, what)
}

struct Pair {
    status: Status,
    margin: Option<i64>,
    row: Value,
}

/// Runs a `receipt_audit` scenario.
pub fn run(inputs: &Value, env: &mut Envelope) -> Checked<Value> {
    let p = "inputs";
    let o = keys(
        inputs,
        p,
        &[
            "receiver_clock",
            "message_identity",
            "source_locator",
            "logging_complete",
            "window_min",
            "required_vessels",
            "required_modes",
            "promise",
            "records",
            "maxima",
            "report",
        ],
    )?;
    let clock: String = field(o, "receiver_clock", p)?;
    let identity: String = field(o, "message_identity", p)?;
    let locator: String = field(o, "source_locator", p)?;
    let logging_complete: bool = field(o, "logging_complete", p)?;
    let report: Report = field(o, "report", p)?;
    let window_raw: [f64; 2] = field(o, "window_min", p)?;
    let window = Interval {
        from: time(&join(p, "window_min"), window_raw[0], "window start")?,
        to: time(&join(p, "window_min"), window_raw[1], "window end")?,
    };
    if window.to <= window.from {
        return Err(InputError::new(Code::Inconsistent, &join(p, "window_min"), "window end must follow its start"));
    }
    let vessels: Vec<String> = list(o, "required_vessels", p, 1, MAX_VESSELS)?;
    unique(&join(p, "required_vessels"), vessels.iter().map(String::as_str))?;
    let modes: Vec<String> = list(o, "required_modes", p, 1, 8)?;
    unique(&join(p, "required_modes"), modes.iter().map(String::as_str))?;
    let promise: PromiseIn = typed(o.get("promise").unwrap_or(&Value::Null), &join(p, "promise"))?;
    within(&join(p, "promise.max_gap_min"), promise.max_gap_min, 1e-6, 1.0e6, "promise gap")?;
    let limit = fixed(&join(p, "promise.max_gap_min"), promise.max_gap_min, UNIT, "promise gap")?;
    env.require(
        "audit_gap_only",
        &join(p, "promise.freshness_limit_min"),
        promise.freshness_limit_min.0.is_none(),
        "receipt audits judge receipt gaps only; message generation times are not part of the log contract (use null)",
    );
    let records: Nullable<Vec<Value>> = field(o, "records", p)?;
    let maxima: Nullable<Vec<Value>> = field(o, "maxima", p)?;
    let (records, maxima) = match (records.0, maxima.0) {
        (Some(r), None) => (Some(r), None),
        (None, Some(m)) => (None, Some(m)),
        _ => {
            return Err(InputError::new(
                Code::Inconsistent,
                &join(p, "records"),
                "give exactly one of `records` and `maxima`; the other must be null",
            ))
        }
    };
    let comparison = promise.comparison.core();
    let policy = promise.edge_policy.core();
    let required: BTreeMap<(&str, &str), ()> =
        vessels.iter().flat_map(|v| modes.iter().map(move |m| ((v.as_str(), m.as_str()), ()))).collect();
    let mut missing_evidence: Vec<&str> = Vec::new();
    let mut pairs: BTreeMap<(String, String), Pair> = BTreeMap::new();
    let mut duplicated: Vec<Value> = Vec::new();
    let source = if records.is_some() { "records" } else { "maxima" };
    if let Some(rows) = records {
        env.at_most("audit_rows", &join(p, "records"), rows.len() as f64, MAX_ROWS as f64, "records one audit reads");
        env.close()?;
        if clock.trim().is_empty() {
            missing_evidence.push("receiver clock definition");
        }
        if identity.trim().is_empty() {
            missing_evidence.push("accepted message identity");
        }
        if locator.trim().is_empty() {
            missing_evidence.push("link to the source events");
        }
        if !logging_complete {
            missing_evidence.push("logging completeness (a missing log record leaves uncertainty)");
        }
        let mut grouped: BTreeMap<(String, String), BTreeMap<String, i64>> = BTreeMap::new();
        let mut dupes: BTreeMap<(String, String), u64> = BTreeMap::new();
        for (i, row) in rows.iter().enumerate() {
            let at = format!("{p}.records[{i}]");
            let r: RecordIn = typed(row, &at)?;
            let t = time(&join(&at, "receipt_min"), r.receipt_min, "receipt time")?;
            let key = (r.vessel, r.mode);
            let ids = grouped.entry(key.clone()).or_default();
            match ids.get_mut(&r.message_id) {
                Some(first) => {
                    *first = (*first).min(t);
                    *dupes.entry(key).or_default() += 1;
                }
                None => {
                    ids.insert(r.message_id, t);
                }
            }
        }
        for (key, ids) in grouped {
            let mut times: Vec<i64> = ids.into_values().collect();
            times.sort_unstable();
            let rule = Rule { limit, comparison, policy };
            let s = summarize(&times, window, rule);
            let (observed_status, margin) = judge(&s, rule);
            let (status, reason) = if !missing_evidence.is_empty() {
                (Status::Undetermined, format!("observed only; missing evidence: {}", missing_evidence.join("; ")))
            } else {
                (
                    observed_status,
                    String::from(match observed_status {
                        Status::Meets => "complete log within the limit",
                        Status::Fails if s.edge_breach => {
                            "complete log silent at a window edge for longer than the limit: a breach whatever lies outside the window"
                        }
                        Status::Fails => "confirmed missed delivery: the logged gap breaches the limit",
                        Status::Undetermined if s.open != [false, false] => {
                            "a gap at the edge of the window has no receipt beyond it in the log, so it can be longer than observed"
                        }
                        Status::Undetermined => {
                            "fewer than two receipts inside the window for an interior-only promise and no edge breaches the limit"
                        }
                    }),
                )
            };
            let span = |i: Interval| json!({"from_min": minutes(i.from), "to_min": minutes(i.to)});
            let row = json!({
                "vessel": key.0, "mode": key.1, "receipts": s.receipts, "duplicates": dupes.get(&key).copied().unwrap_or(0),
                "observed_max_gap_min": s.governing.map(|g| minutes(g.length())),
                "interior_max_gap_min": s.interior.map(|g| minutes(g.length())),
                "leading_edge_min": minutes(s.leading.length()), "trailing_edge_min": minutes(s.trailing.length()),
                "governing": s.governing.map(span), "edge_breach": s.edge_breach,
                "open_edges": (policy == EdgePolicy::Whole).then(|| json!({"start": s.open[0], "end": s.open[1]})),
                "status": status.as_str(), "margin_min": margin.map(minutes), "margin_exact": margin.map(exact), "reason": reason,
            });
            let margin = (status != Status::Undetermined).then_some(margin).flatten();
            pairs.insert(key, Pair { status, margin, row });
        }
    }
    if let Some(rows) = maxima {
        env.at_most("audit_rows", &join(p, "maxima"), rows.len() as f64, MAX_ROWS as f64, "readings one audit reads");
        env.close()?;
        let mut readings: BTreeMap<(String, String), Vec<i64>> = BTreeMap::new();
        for (i, row) in rows.iter().enumerate() {
            let at = format!("{p}.maxima[{i}]");
            let r: MaximumIn = typed(row, &at)?;
            within(&join(&at, "max_gap_min"), r.max_gap_min, 0.0, 1.0e6, "maximum gap")?;
            let v = fixed(&join(&at, "max_gap_min"), r.max_gap_min, UNIT, "maximum gap")?;
            readings.entry((r.vessel, r.mode)).or_default().push(v);
        }
        for (key, values) in readings {
            let (status, margin, reason) = if values.len() > 1 {
                duplicated.push(json!({"vessel": key.0, "mode": key.1, "readings": values.len()}));
                (Status::Undetermined, None, "duplicate readings for one vessel and mode cannot clear it".to_string())
            } else {
                let ok = comparison.accepts(values[0].cmp(&limit));
                let status = if ok { Status::Meets } else { Status::Fails };
                (status, Some(limit - values[0]), format!("confirmed maximum {}", comparison.as_str()))
            };
            let row = json!({
                "vessel": key.0, "mode": key.1, "readings": values.len(),
                "observed_max_gap_min": values.iter().copied().max().map(minutes),
                "status": status.as_str(), "margin_min": margin.map(minutes), "margin_exact": margin.map(exact), "reason": reason,
            });
            pairs.insert(key, Pair { status, margin, row });
        }
    }
    let missing: Vec<Value> = required
        .keys()
        .filter(|(v, m)| !pairs.contains_key(&((*v).to_string(), (*m).to_string())))
        .map(|(v, m)| json!({"vessel": v, "mode": m}))
        .collect();
    // A complete log with no record of a required pair proves the pair silent for the whole
    // window; when the window alone breaches the limit, that is a breach under every policy.
    let silence = Rule { limit, comparison, policy };
    if source == "records" && missing_evidence.is_empty() && silence.breached_by(window) {
        for entry in &missing {
            let (vessel, mode) = (entry["vessel"].as_str().unwrap_or_default(), entry["mode"].as_str().unwrap_or_default());
            let margin = limit - window.length();
            let row = json!({
                "vessel": vessel, "mode": mode, "receipts": 0, "duplicates": 0,
                "observed_max_gap_min": minutes(window.length()), "interior_max_gap_min": null,
                "leading_edge_min": minutes(window.length()), "trailing_edge_min": minutes(window.length()),
                "governing": {"from_min": minutes(window.from), "to_min": minutes(window.to)}, "edge_breach": true,
                "status": Status::Fails.as_str(), "margin_min": minutes(margin), "margin_exact": exact(margin),
                "reason": "complete log with no receipt in the window, which alone breaches the limit",
            });
            pairs.insert((vessel.to_string(), mode.to_string()), Pair { status: Status::Fails, margin: Some(margin), row });
        }
    }
    let unexpected: Vec<Value> = pairs
        .keys()
        .filter(|(v, m)| !required.contains_key(&(v.as_str(), m.as_str())))
        .map(|(v, m)| json!({"vessel": v, "mode": m}))
        .collect();
    let judged: Vec<&Pair> = pairs.iter().filter(|(k, _)| required.contains_key(&(k.0.as_str(), k.1.as_str()))).map(|(_, v)| v).collect();
    let failing = judged.iter().filter(|p| p.status == Status::Fails).count();
    let undetermined = judged.iter().filter(|p| p.status == Status::Undetermined).count();
    let complete = missing.is_empty() && undetermined == 0;
    let limiting = judged.iter().filter(|p| p.margin.is_some()).min_by_key(|p| p.margin);
    let worst_margin = limiting.and_then(|p| p.margin);
    let (status, margin, reason) = if failing > 0 {
        let margin = complete.then_some(worst_margin).flatten();
        let reason = if complete {
            format!("{failing} required vessel-mode pair(s) breach the limit")
        } else {
            format!("{failing} valid breach(es) fail the fleet; exact overall margin withheld because coverage is incomplete ({} missing, {undetermined} undetermined)", missing.len())
        };
        (Status::Fails, margin, reason)
    } else if complete {
        (Status::Meets, worst_margin, format!("every required vessel in every required mode within the limit ({} pairs)", required.len()))
    } else {
        let reason = format!(
            "cannot clear: {} required pair(s) missing, {} undetermined{}",
            missing.len(),
            undetermined,
            if missing_evidence.is_empty() { String::new() } else { format!("; missing evidence: {}", missing_evidence.join("; ")) }
        );
        (Status::Undetermined, None, reason)
    };
    let rows: Vec<&Value> = pairs.values().filter(|p| report == Report::AllPairs || p.status != Status::Meets).map(|p| &p.row).collect();
    Ok(json!({
        "basis": "measured_audit",
        "source": source,
        "promise_text": promise.text(),
        "evidence": {
            "receiver_clock": clock, "message_identity": identity, "source_locator": locator,
            "logging_complete": logging_complete, "missing": missing_evidence,
            "duplicate_rule": "a repeated message_id is a retry or duplicate: only its first receipt counts",
            "edge_policy": promise.edge_policy.as_str(),
        },
        "coverage": {
            "required_pairs": required.len(), "observed_required_pairs": judged.len(),
            "missing_count": missing.len(), "missing": missing.iter().take(200).collect::<Vec<_>>(),
            "duplicated": duplicated.iter().take(200).collect::<Vec<_>>(), "duplicated_count": duplicated.len(),
            "unexpected": unexpected.iter().take(200).collect::<Vec<_>>(), "unexpected_count": unexpected.len(),
        },
        "per": rows,
        "overall": {
            "status": status.as_str(), "margin_min": margin.map(minutes), "margin_exact": margin.map(exact), "reason": reason,
            "failing_pairs": failing, "undetermined_pairs": undetermined,
            "limiting": limiting.map(|p| json!({"vessel": p.row["vessel"], "mode": p.row["mode"]})),
        },
        "assumptions": [
            "Receipt times are on the stated receiver clock; a repeated message_id counts once, at its first receipt.",
            "Gaps are judged over the stated window. Its edges follow the promise's edge policy, and an edge that alone breaches the limit fails the pair under every policy.",
        ],
        "limits": [
            "The audit judges the records given. Incomplete logging or an absent clock, identity or source locator leaves the verdict undetermined, never met; so does a required pair with no record, unless the log is complete and the window alone breaches the limit, which fails the pair.",
            "It judges receipt gaps only: no freshness, latency or delivery to anything other than the logged receiver.",
        ],
    }))
}
