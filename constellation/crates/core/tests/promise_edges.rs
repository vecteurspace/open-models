//! What the public results say about a vessel that hears nothing, about gaps that cross the
//! measurement window, and about a queue or a log whose receipts decide nothing. The last test
//! holds the receipts of the bundled fleets.

use serde_json::{json, Value};
use vecteur_constellation_core::{example, run_json};

fn case(name: &str) -> Value {
    serde_json::from_str(example(name).expect("a bundled example")).expect("valid JSON")
}

fn run(case: &Value) -> Value {
    let result = run_json(&case.to_string()).expect("a valid scenario");
    let result: Value = serde_json::from_str(&result).expect("valid JSON");
    assert_eq!(result["status"], "computed", "{}", result["unsupported"]);
    result
}

fn with(name: &str, inputs: &[(&str, Value)], max_gap_min: f64, policy: &str, freshness: Value) -> Value {
    let mut case = case(name);
    for (key, value) in inputs {
        case["inputs"][*key] = value.clone();
    }
    case["inputs"]["promise"] =
        json!({"max_gap_min": max_gap_min, "comparison": "at_most", "edge_policy": policy, "freshness_limit_min": freshness});
    run(&case)
}

/// One vessel that reports from minute 10, two satellites that never rise above 45 degrees of latitude, one seed.
fn one_vessel(lat_deg: f64, policy: &str, window_h: [f64; 2], horizon_h: f64, max_gap_min: f64) -> Value {
    let inputs = case("fleet_service")["inputs"].clone();
    let mut fleet = inputs["alternatives"][0].clone();
    for (key, value) in [("satellites", json!(2)), ("planes", json!(1)), ("phasing", json!(0)), ("inclination_deg", json!(30.0))] {
        fleet["walker"][key] = value;
    }
    let mut vessel = inputs["vessels"][0].clone();
    vessel["lat_deg"] = json!(lat_deg);
    vessel["motion"] = json!({"kind": "stationary"});
    vessel["report_phase_s"] = json!(600);
    let mut mode = inputs["modes"][0].clone();
    mode["failed_satellites"] = json!([]);
    mode["unavailable_gateways"] = json!([]);
    let changes = [
        ("alternatives", json!([fleet])),
        ("vessels", json!([vessel])),
        ("modes", json!([mode])),
        ("seeds", json!([1])),
        ("horizon_h", json!(horizon_h)),
        ("measurement_window_h", json!(window_h)),
        (
            "outputs",
            json!({"per_vessel": true, "per_satellite": false, "ground_track": null, "timeline_vessels": [], "queue_trace_vessel": null}),
        ),
    ];
    with("fleet_service", &changes, max_gap_min, policy, Value::Null)
}

fn first_run(result: &Value) -> &Value {
    &result["alternatives"][0]["modes"][0]["runs"][0]
}

fn close(value: &Value, expected: f64) -> bool {
    value.as_f64().is_some_and(|v| (v - expected).abs() < 1e-9)
}

#[test]
fn a_silent_vessel_counts_once() {
    for policy in ["include_edges", "interior_only", "whole"] {
        let result = one_vessel(80.0, policy, [2.0, 26.0], 26.0, 60.0);
        let fleet = &first_run(&result)["fleet"];
        assert_eq!((&fleet["vessels_failing"], &fleet["gap_min"]["count"]), (&json!(1), &json!(1)), "{policy}");
        assert!(close(&fleet["time_out_of_promise_fraction"], 1_380.0 / 1_440.0), "{policy}");
        // No news since t = 0, at hour 26.
        assert!(close(&fleet["age_peak_min"], 1_560.0), "{policy}");
    }
}

#[test]
fn the_age_of_the_last_news_counts_the_time_before_the_first_receipt() {
    let result = one_vessel(10.0, "whole", [0.0, 6.0], 84.0, 6_000.0);
    let run = first_run(&result);
    let first_receipt = &run["vessels"][0]["leading_edge_min"];
    assert!(first_receipt.as_f64().unwrap() > 60.0);
    assert_eq!(&run["fleet"]["age_peak_min"], first_receipt);
}

#[test]
fn a_whole_gap_does_not_depend_on_where_the_window_cuts_it() {
    // The longest gap of a long window. Other windows end, start or lie in its middle.
    let long = one_vessel(10.0, "whole", [12.0, 60.0], 84.0, 60.0);
    let gap = &first_run(&long)["fleet"]["limiting_gap"];
    let (from, to) = (gap["from_min"].as_f64().unwrap(), gap["to_min"].as_f64().unwrap());
    let middle = ((from + to) / 120.0 * 8.0).round() / 8.0;
    assert!(from < middle * 60.0 && (middle + 0.25) * 60.0 < to, "the other windows cut the gap");
    for window in [[12.0, middle], [middle, 60.0], [middle, middle + 0.25]] {
        let result = one_vessel(10.0, "whole", window, 84.0, 60.0);
        let fleet = &first_run(&result)["fleet"];
        let seen = &fleet["limiting_gap"];
        assert_eq!((&seen["from_min"], &seen["to_min"]), (&gap["from_min"], &gap["to_min"]), "{window:?}");
        assert_eq!(fleet["open_edges"], json!({"start": 0, "end": 0}), "{window:?}");
        // The reason names the receipt that ends the gap, also after the window.
        assert_eq!(seen["cause"]["closing_message"]["received_min"], gap["to_min"], "{window:?}");
        assert!(!fleet["limiting_reason"].as_str().unwrap().contains("no receipt"), "{window:?}");
    }
    // A window inside the gap is out of promise from end to end, and holds this one gap whatever the limit.
    for (limit, share) in [(60.0, 1.0), (6_000.0, 0.0)] {
        let result = one_vessel(10.0, "whole", [middle, middle + 0.25], 84.0, limit);
        let fleet = &first_run(&result)["fleet"];
        assert!(close(&fleet["time_out_of_promise_fraction"], share));
        assert_eq!((&fleet["gap_min"]["count"], &fleet["gap_min"]["max"]), (&json!(1), &gap["length_min"]));
    }
    // The vessel table shows the same edge cut by the older rule.
    let cut = one_vessel(10.0, "include_edges", [middle, 60.0], 84.0, 60.0);
    let edge = first_run(&cut)["vessels"][0]["leading_edge_min"].as_f64().unwrap();
    assert!((edge - (to - middle * 60.0)).abs() < 1e-6 && edge < to - from);
}

#[test]
fn an_edge_that_no_receipt_closes_is_named() {
    // The simulation ends with the window, so nothing can close the last gap.
    let result = one_vessel(10.0, "whole", [12.0, 60.0], 60.0, 6_000.0);
    let run = first_run(&result);
    assert_eq!(run["fleet"]["open_edges"], json!({"start": 0, "end": 1}));
    assert_eq!(run["vessels"][0]["open_edges"], json!({"start": false, "end": true}));
    assert_eq!(run["vessels"][0]["status"], "undetermined");
    assert!(result["answer"]["promise_text"].as_str().unwrap().contains("(whole gaps)"));
    assert!(result["limits"].as_array().unwrap().iter().any(|l| l.as_str().unwrap().contains("from receipt to receipt")));
}

/// A queue that sends one message in each slot. `ready` gives the minute of each message.
fn queue(ready: &[f64], slots: &[f64], window_min: [f64; 2], max_gap_min: f64, policy: &str, freshness: Value) -> Value {
    let messages: Vec<Value> = ready.iter().enumerate().map(|(i, t)| json!({"id": i.to_string(), "ready_min": t})).collect();
    let changes = [
        ("messages", json!(messages)),
        ("initial_backlog", json!([])),
        ("slots_min", json!(slots)),
        ("slot_capacity", json!(1)),
        ("buffer_capacity", json!(3)),
        ("transit_min", json!(0.0)),
        ("expiry_min", Value::Null),
        ("window_min", json!(window_min)),
        ("enumerate", json!(true)),
    ];
    with("queue_probe", &changes, max_gap_min, policy, freshness)
}

#[test]
fn an_undecided_queue_is_never_read_as_a_success() {
    let one = queue(&[0.0], &[10.0, 20.0], [0.0, 30.0], 25.0, "interior_only", Value::Null);
    assert_eq!((&one["verdict"], &one["enumeration"]["complete_feasible_schedules"]), (&json!("undetermined"), &json!(2)));
    assert_eq!(one["enumeration"]["reading"], "the receipts of first-in-first-out cannot decide the promise");
}

#[test]
fn every_schedule_of_a_queue_is_judged_by_the_same_whole_gaps() {
    // Receipts at 10, 20 and 40. The window sees 15 of the 20 minutes that follow the second one.
    let whole = queue(&[0.0, 5.0, 30.0], &[10.0, 20.0, 40.0], [15.0, 35.0], 20.0, "whole", Value::Null);
    assert_eq!((&whole["verdict"], &whole["max_gap_min"]), (&json!("meets"), &json!(20.0)));
    assert_eq!(whole["enumeration"]["min_achievable_max_gap_min"], 20.0);
    // Nothing is received after minute 40, so no schedule can meet a promise that runs to minute 60.
    let open = queue(&[0.0, 5.0, 30.0], &[10.0, 20.0, 40.0], [15.0, 60.0], 20.0, "whole", Value::Null);
    assert_eq!((&open["verdict"], &open["gaps"]["open_edges"]), (&json!("undetermined"), &json!({"start": false, "end": true})));
    assert_eq!(open["enumeration"]["schedules_meeting_promise"], 0);
}

#[test]
fn another_service_order_that_meets_the_promise_is_told() {
    // First in, first out sends a stale report at minute 20. The other order sends the fresh one.
    let queue = queue(&[0.0, 20.0], &[20.0, 30.0], [0.0, 45.0], 25.0, "include_edges", json!(10.0));
    assert_eq!((&queue["verdict"], &queue["enumeration"]["schedules_meeting_promise"]), (&json!("fails"), &json!(1)));
    let reading = queue["enumeration"]["reading"].as_str().unwrap();
    assert!(reading.starts_with("another service order meets the promise"), "{reading}");
}

#[test]
fn a_log_is_judged_by_the_receipts_around_its_window() {
    let audit = |receipts: &[f64]| {
        let records: Vec<Value> =
            receipts.iter().map(|t| json!({"vessel": "V1", "mode": "nominal", "message_id": t.to_string(), "receipt_min": t})).collect();
        with("receipt_audit", &[("window_min", json!([5.0, 60.0])), ("records", json!(records))], 30.0, "whole", Value::Null)["per"][0]
            .clone()
    };
    let open = audit(&[0.0, 15.0, 45.0]);
    assert_eq!((&open["status"], &open["open_edges"]), (&json!("undetermined"), &json!({"start": false, "end": true})));
    assert!(open["reason"].as_str().unwrap().contains("no receipt beyond it"));
    assert_eq!(audit(&[0.0, 15.0, 45.0, 75.0])["status"], "meets");
    // 15 of these 35 minutes lie inside the window.
    assert_eq!(audit(&[0.0, 15.0, 45.0, 80.0])["status"], "fails");
}

#[test]
fn the_bundled_fleets_keep_their_receipts() {
    // First receipts, repeated ones and busy gateway slots, as version 0.3.0 gave them for a stored and
    // a relayed fleet: as bundled, then with a narrow uplink and, in the second mode, one gateway
    // that sees no satellite for hours.
    let receipts = |case: &Value| {
        let mut seen = Vec::new();
        for fleet in run(case)["alternatives"].as_array().unwrap() {
            for mode in fleet["modes"].as_array().unwrap() {
                let run = &mode["runs"][0];
                let busy: u64 = run["gateways"].as_array().unwrap().iter().map(|g| g["busy_slots"].as_u64().unwrap()).sum();
                let [first, repeated] = ["delivered_unique", "duplicate_receipts"].map(|key| run["counts"][key].as_u64().unwrap());
                seen.push([first, repeated, busy]);
            }
        }
        seen
    };
    let mut case = case("fleet_service");
    case["inputs"]["alternatives"] = json!([case["inputs"]["alternatives"][1], case["inputs"]["alternatives"][5]]);
    case["inputs"]["seeds"] = json!([1]);
    assert_eq!(receipts(&case), [[4_853, 108, 1_947], [4_815, 107, 1_610], [4_071, 89, 242_167], [3_819, 86, 222_859]]);
    case["inputs"]["uplink"]["rating_msgs_per_sat_per_day"] = json!(2_500.0);
    let others: Vec<Value> =
        case["inputs"]["gateways"].as_array().unwrap().iter().map(|g| g["id"].clone()).filter(|id| id != "Singapore").collect();
    case["inputs"]["modes"][1]["unavailable_gateways"] = json!(others);
    assert_eq!(receipts(&case), [[4_849, 108, 1_930], [4_168, 94, 441], [3_815, 85, 242_167], [505, 6, 14_874]]);
}
