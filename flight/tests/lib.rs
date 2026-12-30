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
