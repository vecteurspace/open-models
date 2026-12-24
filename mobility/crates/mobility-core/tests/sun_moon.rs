//! The pull of the Sun and the Moon. Every expected value comes from outside this crate: the places from ERFA, the averaged pull
//! from the closed form of its quadrupole, the arrivals and the perigee from a program that integrates position and velocity
//! with the full J2, ERFA's Sun and Moon and sunlight pressure.

use mobility_core::orbit::{Classical, Equinoctial};
use mobility_core::simulate_json;
use mobility_core::sun::sun_and_moon;
use serde_json::{json, Value};

type Vector = [f64; 3];

fn dot(a: Vector, b: Vector) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: Vector, b: Vector) -> Vector {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

/// Electric only, both thrusters lit throughout. `orbit` is perigee, apogee, inclination, node and argument of perigee.
#[allow(clippy::too_many_arguments)]
fn scenario(epoch: &str, mass: f64, thrust: f64, isp: f64, duty: f64, orbit: [f64; 5], weights: [f64; 3], wait: f64) -> Value {
    json!({
        "schema": "vecteur.mobility.scenario/1",
        "case": {"id": "pull", "title": "The pull of the Sun and the Moon", "origin": "Synthetic"},
        "epoch_utc": epoch,
        "spacecraft": {"separated_mass_kg": mass, "chemical_propellant_loaded_kg": 0.0, "electric_propellant_loaded_kg": 0.45 * mass},
        "initial_orbit": {"perigee_altitude_km": orbit[0], "apogee_altitude_km": orbit[1], "inclination_deg": orbit[2], "raan_deg": orbit[3], "argument_of_perigee_deg": orbit[4]},
        "chemical_engine": {"thrust_n": 400.0, "isp_s": 318.0},
        "chemical_phase": {"target_perigee_altitude_km": orbit[0], "target_inclination_deg": orbit[2], "burns": 0, "revolutions_before_first_burn": 0, "revolutions_between_burns": 1},
        "electric_propulsion": {"thrusters_installed": 2, "thrust_per_thruster_mn": thrust, "isp_s": isp, "input_power_per_thruster_w": 1500.0, "array_power_bol_w": 4250.0, "bus_power_w": 500.0, "array_power_loss_per_year": 0.0, "duty_cycle": duty, "start_delay_days": wait},
        "electric_steering": {"law": "q_law", "weights": {"semi_major_axis": weights[0], "eccentricity": weights[1], "inclination": weights[2]}, "coast_effectivity_threshold": 0.0},
        "arrival": {"semi_major_axis_tolerance_km": 25.0, "eccentricity_tolerance": 0.001, "inclination_tolerance_deg": 0.05, "max_transfer_days": 600.0},
        "force_model": {"j2": true, "earth_shadow": true, "sun_moon": true},
        "numerics": {"step_days": 0.5, "nodes_per_orbit": 96},
        "requirements": {"min_arrival_mass_kg": 1.0, "arrival_deadline_day": 600.0, "arrival_deadline_rule": "on_or_before"},
        "service": null,
        "study": null
    })
}

fn run(case: &Value) -> Value {
    serde_json::from_str(&simulate_json(&case.to_string())).expect("valid JSON")
}

fn arrival(case: &Value) -> f64 {
    let result = run(case);
    result["answer"]["arrival_day"].as_f64().unwrap_or_else(|| panic!("no arrival: {result}"))
}

#[test]
fn the_sun_and_the_moon_stand_where_erfa_puts_them() {
    // Days after J2000.0 of three midnights, then km in the mean equator of date from ERFA 2.0.1, `moon98` and `epv00`.
    let places = [
        (9_861.5, [-354_779.0, -136_577.0, -93_540.0], [26.36e6, -132.79e6, -57.56e6]),
        (12_589.5, [-331_671.0, 185_627.0, 62_704.0], [0.70e6, 139.48e6, 60.46e6]),
        (16_059.5, [-334_578.0, 155_462.0, 80_912.0], [-2.60e6, -135.01e6, -58.52e6]),
    ];
    for (day, moon, sun) in places {
        let [(_, near_sun), (_, near_moon)] = sun_and_moon(day);
        for (got, want, share) in [(near_sun, sun, 0.001), (near_moon, moon, 0.008)] {
            let miss = std::array::from_fn(|j| got[j] / 1000.0 - want[j]);
            assert!(dot(miss, miss).sqrt() < share * dot(want, want).sqrt(), "day {day}: {got:?} for {want:?} km");
        }
    }
}

/// Angular momentum over sqrt(mu a), and the eccentricity vector.
fn shape(x: &Equinoctial) -> (Vector, Vector) {
    let s2 = 1.0 + x.h * x.h + x.k * x.k;
    let along = [(1.0 + x.h * x.h - x.k * x.k) / s2, 2.0 * x.h * x.k / s2, -2.0 * x.k / s2];
    let ahead = [2.0 * x.h * x.k / s2, (1.0 - x.h * x.h + x.k * x.k) / s2, 2.0 * x.h / s2];
    let size = (1.0 - x.f * x.f - x.g * x.g).sqrt();
    (cross(along, ahead).map(|c| c * size), std::array::from_fn(|j| x.f * along[j] + x.g * ahead[j]))
}

#[test]
fn the_averaged_pull_is_the_quadrupole_of_a_distant_body() {
    const MU: f64 = 3.986_004_418e14;
    let (mu, place) = sun_and_moon(9_861.5)[0];
    let far = dot(place, place).sqrt();
    let s = place.map(|c| c / far);
    for (rp, ra, i, raan, argp) in
        [(7.0e6, 7.5e7, 27.0_f64, 100.0_f64, 178.0_f64), (4.2e7, 4.22e7, 5.0, 250.0, 40.0), (1.5e7, 4.2e7, 63.0, 20.0, 300.0)]
    {
        let x = Classical::from_apsides(rp, ra, i.to_radians(), raan.to_radians(), argp.to_radians()).to_equinoctial();
        let (j, e) = shape(&x);
        // Potential -k [1 - 6 e^2 + 15 (e.s)^2 - 3 (j.s)^2] and the vector form of the averaged equations.
        let a = x.a();
        let k = mu * a * a / (4.0 * far.powi(3));
        let (of_j, of_e) = (s.map(|c| 6.0 * k * dot(j, s) * c), std::array::from_fn(|n| k * (12.0 * e[n] - 30.0 * dot(e, s) * s[n])));
        let turn = |u: Vector, v: Vector, w: Vector, z: Vector| -> Vector {
            let (one, two) = (cross(u, v), cross(w, z));
            std::array::from_fn(|n| -(one[n] + two[n]) / (MU * a).sqrt())
        };
        let (dj, de) = (turn(j, of_j, e, of_e), turn(e, of_j, j, of_e));
        let (rates, h) = (x.third_body_derivative(&[(mu, place)]), 1000.0);
        let moved = |sign: f64| {
            let y: [f64; 5] = std::array::from_fn(|n| x.to_array()[n] + sign * h * rates[n]);
            Equinoctial::from_array(&y)
        };
        let ((j1, e1), (j0, e0)) = (shape(&moved(1.0)), shape(&moved(-1.0)));
        for (up, down, want) in [(j1, j0, dj), (e1, e0, de)] {
            let miss: Vector = std::array::from_fn(|n| (up[n] - down[n]) / (2.0 * h) - want[n]);
            assert!(dot(miss, miss).sqrt() < 2e-3 * dot(dj, dj).sqrt().max(dot(de, de).sqrt()), "{x:?}: {miss:?} beside {want:?}");
        }
        assert!((moved(1.0).a() / a - 1.0).abs() < 1e-9, "the size of the orbit moves");
    }
}

#[test]
fn a_flight_arrives_when_the_step_by_step_one_does() {
    let equal = [1.0, 1.0, 1.0];
    // The day of arrival step by step, and by how much the flight without the pull misses it.
    let flights = [
        (scenario("2027-01-01T00:00:00Z", 1336.0, 46.61, 1800.0, 0.8, [860.1, 35_786.0, 22.6, 306.5, 3.0], equal, 0.0), 537.92, 18.9),
        (
            scenario("2027-06-21T00:00:00Z", 4885.0, 125.97, 2500.0, 0.95, [7_483.7, 35_786.0, 18.63, 59.5, 158.9], equal, 0.0),
            499.68,
            -18.3,
        ),
        (
            scenario("2043-06-21T00:00:00Z", 2000.0, 70.4, 2500.0, 0.95, [7_949.1, 64_743.8, 27.35, 106.78, 83.42], equal, 60.0),
            541.25,
            -21.9,
        ),
    ];
    for (mut case, day, without) in flights {
        assert!((arrival(&case) - day).abs() < 1.0, "{} for {day}", arrival(&case));
        case["force_model"]["sun_moon"] = json!(false);
        assert!((arrival(&case) - day - without).abs() < 2.0, "{} for {day} without the pull", arrival(&case));
    }
}

#[test]
fn a_perigee_that_the_moon_lowers_too_far_is_refused_with_the_day() {
    // Step by step the perigee falls from 241 km to 44 km during this wait.
    let case =
        scenario("2034-03-20T00:00:00Z", 5000.0, 150.0, 2500.0, 0.95, [240.6, 59_618.2, 26.82, 252.27, 180.0], [1.0, 1.0, 1.0], 60.0);
    let result = run(&case);
    assert_eq!(
        (&result["status"], &result["unsupported"][0]["code"]),
        (&json!("unsupported"), &json!("min_perigee_altitude_km")),
        "{result}"
    );
    let check = result["envelope"]["checks"]
        .as_array()
        .and_then(|rows| rows.iter().find(|c| c["id"] == "min_perigee_altitude_km"))
        .expect("the check");
    assert!((check["value"].as_f64().expect("a height") - 44.0).abs() < 5.0, "{check}");
    let words = result["unsupported"][0]["reason"].as_str().expect("words");
    assert!(
        words.contains("The Sun and the Moon lower the perigee to 4") && words.contains("km on day 60.") && words.contains("Fire earlier"),
        "{words}"
    );
}

#[test]
fn a_scenario_that_does_not_ask_for_the_pull_flies_without_it() {
    let mut case =
        scenario("2027-01-01T00:00:00Z", 2000.0, 150.0, 1800.0, 0.95, [250.0, 35_786.0, 27.0, 100.0, 178.0], [1.0, 1.0, 1.0], 20.0);
    case["force_model"] = json!({"j2": true, "earth_shadow": true});
    let absent = run(&case);
    case["force_model"]["sun_moon"] = json!(false);
    let mut off = run(&case);
    off["model"]["input_sha256"] = absent["model"]["input_sha256"].clone();
    assert_eq!(absent, off);
    assert!(!absent.to_string().contains("mu_moon"), "a constant that the flight does not use");
    case["force_model"]["sun_moon"] = json!("yes");
    assert_eq!(run(&case)["errors"][0]["path"], "force_model.sun_moon");
}

#[test]
fn a_slow_transfer_shows_what_the_pull_left_out_can_cost() {
    // Step by step it arrives on day 314.15 with the pull and on day 397.79 without.
    let mut case =
        scenario("2024-07-26T07:05:34Z", 4130.0, 20.96, 1384.0, 0.8955, [35_312.5, 35_786.0, 3.773, 272.39, 72.62], [1.0, 1.0, 1.0], 0.0);
    assert!((arrival(&case) - 314.15).abs() < 0.5, "{}", arrival(&case));
    case["force_model"]["sun_moon"] = json!(false);
    assert!((arrival(&case) - 397.79).abs() < 0.5, "{}", arrival(&case));
    let words = run(&case).to_string();
    assert!(words.contains("from day 314 to day 398. Set force_model.sun_moon to true"), "{words}");
}

#[test]
fn a_launch_can_have_two_arrival_days_far_from_ninety_degrees() {
    // The perigee stands 56 degrees from the node at the first firing. Step by step, half a degree moves the arrival from day 718.82 to 615.06.
    for (argp, day) in [(47.9, 718.82), (48.4, 615.06)] {
        let mut case =
            scenario("2021-01-05T05:46:55Z", 2357.0, 82.24, 2150.0, 0.9625, [1_372.0, 30_640.0, 27.0, 124.5, argp], [1.0, 0.5, 2.0], 14.0);
        case["arrival"]["max_transfer_days"] = json!(900.0);
        case["requirements"]["arrival_deadline_day"] = json!(900.0);
        assert!((arrival(&case) - day).abs() < 1.5, "{} for {day}", arrival(&case));
        let result = run(&case);
        let rows = result["requirements"].as_array().expect("the requirements");
        assert!(rows.iter().all(|r| r["settled"] == true), "{rows:?}");
    }
}

#[test]
fn a_perigee_of_exactly_150_km_is_accepted() {
    // a (1 - e) brings 55 of these 140 perigees back some nanometres below the altitude given.
    for (apogee, pull) in (1_000..=70_000).step_by(500).chain([35_786]).flat_map(|a| [(a, false), (a, true)]) {
        let mut case = scenario(
            "2024-07-26T07:05:34Z",
            2000.0,
            100.0,
            1384.0,
            0.9,
            [150.0, f64::from(apogee), 10.0, 100.0, 20.0],
            [1.0, 1.0, 1.0],
            0.0,
        );
        case["arrival"]["max_transfer_days"] = json!(1.0);
        case["force_model"]["sun_moon"] = json!(pull);
        let result = run(&case);
        assert_eq!(result["status"], "computed", "apogee {apogee} km, pull {pull}: {}", result["unsupported"]);
    }
}

#[test]
fn a_missing_key_says_that_it_has_no_default() {
    let mut case =
        scenario("2027-01-01T00:00:00Z", 2000.0, 150.0, 1800.0, 0.95, [250.0, 35_786.0, 27.0, 100.0, 178.0], [1.0, 1.0, 1.0], 0.0);
    case["force_model"] = json!({"earth_shadow": true});
    let result = run(&case);
    let errors = result["errors"].as_array().expect("the errors");
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert_eq!(
        (&errors[0]["path"], &errors[0]["message"]),
        (&json!("force_model.j2"), &json!("missing (this key is required and has no default)"))
    );
}
