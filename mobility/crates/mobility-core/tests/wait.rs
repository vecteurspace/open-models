//! A wait before the first firing. The orbit coasts, so the flight is the one that starts later from an orbit whose node and
//! perigee J2 has turned by then. The expected angles come from the textbook rates, written out here.

use mobility_core::orbit::Classical;
use mobility_core::simulate_json;
use serde_json::{json, Value};

/// Electric only, from a transfer orbit at 27 degrees. Full power throughout, so that only the orbit and the date count.
fn flight(epoch: &str, raan_deg: f64, argp_deg: f64, wait_days: f64, j2: bool) -> f64 {
    let case = json!({
        "schema": "vecteur.mobility.scenario/1",
        "case": {"id": "wait", "title": "A wait before the first firing", "origin": "Synthetic"},
        "epoch_utc": epoch,
        "spacecraft": {"separated_mass_kg": 2000.0, "chemical_propellant_loaded_kg": 0.0, "electric_propellant_loaded_kg": 600.0},
        "initial_orbit": {"perigee_altitude_km": 250.0, "apogee_altitude_km": 35786.0, "inclination_deg": 27.0, "raan_deg": raan_deg, "argument_of_perigee_deg": argp_deg},
        "chemical_engine": {"thrust_n": 400.0, "isp_s": 318.0},
        "chemical_phase": {"target_perigee_altitude_km": 250.0, "target_inclination_deg": 27.0, "burns": 0, "revolutions_before_first_burn": 0, "revolutions_between_burns": 1},
        "electric_propulsion": {"thrusters_installed": 2, "thrust_per_thruster_mn": 150.0, "isp_s": 1800.0, "input_power_per_thruster_w": 2700.0, "array_power_bol_w": 9000.0, "bus_power_w": 900.0, "array_power_loss_per_year": 0.0, "duty_cycle": 0.95, "start_delay_days": wait_days},
        "electric_steering": {"law": "q_law", "weights": {"semi_major_axis": 1.0, "eccentricity": 1.0, "inclination": 1.0}, "coast_effectivity_threshold": 0.0},
        "arrival": {"semi_major_axis_tolerance_km": 25.0, "eccentricity_tolerance": 0.001, "inclination_tolerance_deg": 0.05, "max_transfer_days": 500.0},
        "force_model": {"j2": j2, "earth_shadow": true},
        "numerics": {"step_days": 0.5, "nodes_per_orbit": 96},
        "requirements": {"min_arrival_mass_kg": 1.0, "arrival_deadline_day": 500.0, "arrival_deadline_rule": "on_or_before"},
        "service": null,
        "study": null
    });
    let result: Value = serde_json::from_str(&simulate_json(&case.to_string())).expect("valid JSON");
    assert_eq!(result["status"], "computed", "{result}");
    let electric = &result["transfer"]["electric"];
    assert_eq!(electric["start_day"], json!(wait_days));
    electric["duration_days"].as_f64().expect("a duration")
}

#[test]
fn the_node_and_the_perigee_turn_during_the_wait() {
    let (mu, re, j2, days) = (398_600.441_8_f64, 6_378.137_f64, 1.082_626_7e-3_f64, 60.0);
    let (rp, ra, i) = (re + 250.0, re + 35_786.0, 27.0_f64.to_radians());
    let (a, p) = (0.5 * (rp + ra), 2.0 * rp * ra / (rp + ra));
    let turn = (mu / a.powi(3)).sqrt() * j2 * (re / p).powi(2) * days * 86_400.0;
    let (node, perigee) = ((-1.5 * turn * i.cos()).to_degrees(), (0.75 * turn * (5.0 * i.cos().powi(2) - 1.0)).to_degrees());
    let before = Classical::from_apsides(rp * 1000.0, ra * 1000.0, i, 0.0, 0.0);
    let after = before.coasted(days * 86_400.0);
    assert!(
        (after.raan.to_degrees() - node).abs() < 1e-4 && (after.argp.to_degrees() - perigee).abs() < 1e-4,
        "{after:?} {node} {perigee}"
    );
    assert_eq!((after.a, after.e, after.i), (before.a, before.e, before.i));
    assert!(node < -20.0 && perigee > 30.0, "{node} {perigee}");

    let waited = flight("2027-01-01T00:00:00Z", 100.0, 178.0, 60.0, true);
    let started_later = flight("2027-03-02T00:00:00Z", 100.0 + node, 178.0 + perigee, 0.0, true);
    let still = flight("2027-03-02T00:00:00Z", 100.0, 178.0, 0.0, true);
    assert!((waited - started_later).abs() < 1e-3, "{waited} {started_later}");
    assert!((waited - still).abs() > 1.0, "{waited} {still}");
}

#[test]
fn without_j2_the_orbit_stands_still_during_the_wait() {
    let waited = flight("2027-01-01T00:00:00Z", 100.0, 178.0, 60.0, false);
    let started_later = flight("2027-03-02T00:00:00Z", 100.0, 178.0, 0.0, false);
    assert!((waited - started_later).abs() < 1e-3, "{waited} {started_later}");
}
