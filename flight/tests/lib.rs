use super::*;
use serde_json::json;

#[test]
fn a_panic_becomes_a_sentence() {
    let none: Vec<f64> = Vec::new();
    let stop = guarded("orbit", || Ok(none[3]));
    assert!(matches!(stop, Err(Stop::Defect(why)) if why.starts_with("orbit stopped on a defect of flight: index out of bounds")));
    assert_eq!(call("orbit", &json!({"altitude_km": 700})), Err(Stop::Input("epoch is missing.".into())));
}

#[test]
fn a_fleet_gives_the_same_numbers_each_time() {
    let case = json!({"altitude_km": 550, "inclination_deg": 53, "epoch": "2027-03-21", "planes": 5, "per_plane": 4, "days": 1,
        "mask_deg": 10, "places": [[10, 20], [48, 2], [-33, 151]]});
    assert_eq!(call("cover", &case), call("cover", &case));
}

#[test]
fn days_on_a_kept_ground_are_those_of_a_new_one() {
    let base = json!({"altitude_km": 550, "inclination_deg": 97.5, "epoch": "2027-03-21T00:00:00Z", "days": 1, "loads": {"base_w": 90, "radio_w": 60},
        "stations": [{"name": "one", "lat": 78, "lon": 15, "rate_mbps": 80}], "imaging_share": 0.3, "camera": {"seconds": 60, "gb": 2},
        "array": {"power_w": 300, "tracking": "fixed", "normal": [0, 0, 1]}, "battery": {"wh": 400}, "recorder": {"gb": 60}});
    for (part, key, value) in [
        ("loads", "base_w", json!(140)),
        ("battery", "wh", json!(90)),
        ("array", "power_w", json!(200)),
        ("array", "normal", json!([0, 1, 0])),
        ("recorder", "gb", json!(9)),
        ("camera", "gb", json!(5)),
        ("", "altitude_km", json!(700)),
        ("", "imaging_share", json!(0.6)),
        ("", "step_s", json!(30)),
    ] {
        let mut other = base.clone();
        (if part.is_empty() { &mut other } else { &mut other[part] })[key] = value;
        let ask = |case| call("day", case).expect("days").0;
        let anew = |case| {
            day::forget();
            ask(case)
        };
        let (first, second) = (anew(&base), anew(&other));
        assert_ne!(first, second, "{part} {key}");
        assert_eq!([ask(&base), ask(&other), ask(&base)], [first.clone(), second, first], "{part} {key}");
    }
}
