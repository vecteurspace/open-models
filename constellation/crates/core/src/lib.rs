//! Store-and-forward constellation service model: circular Walker geometry with J2 and Earth
//! rotation, certified access windows, slotted vessel-satellite-gateway queues, exact
//! screening, queue probes and measured-receipt audits. One JSON scenario in, one JSON result
//! out; every input is required and checked.
#![forbid(unsafe_code)]

pub mod access;
pub mod audit;
pub mod capacity_screen;
pub mod constants;
mod contention;
pub mod coverage;
pub mod coverage_screen;
pub mod error;
pub mod exact;
pub mod fleet_access;
pub mod gaps;
pub mod input;
pub mod network;
pub mod orbit;
pub mod probe;
pub mod rng;
pub mod service;
pub mod sha256;
pub mod site;
pub mod stats;
pub mod units;

use error::{Code, Envelope, InputError};
use serde_json::{json, Map, Value};

/// Core version.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// Scenario kinds this engine runs.
pub const KINDS: &str =
    "fleet_service, fleet_access, bent_pipe_access, daily_capacity_screen, coverage_screen, queue_probe or receipt_audit";
/// Schema identifier of results.
pub const RESULT_SCHEMA: &str = "vecteur.constellation.result/1";
/// Distribution name of the package that carries this core.
pub const PACKAGE: &str = "vecteur-constellation";

/// Bundled example scenarios: `(name, JSON text)`. The first is the default.
pub const EXAMPLES: [(&str, &str); 8] = [
    ("fleet_service", include_str!("../../../examples/fleet_service.json")),
    ("daily_capacity_screen", include_str!("../../../examples/daily_capacity_screen.json")),
    ("regional_capacity", include_str!("../../../examples/regional_capacity.json")),
    ("fleet_access", include_str!("../../../examples/fleet_access.json")),
    ("coverage_screen", include_str!("../../../examples/coverage_screen.json")),
    ("queue_probe", include_str!("../../../examples/queue_probe.json")),
    ("receipt_audit", include_str!("../../../examples/receipt_audit.json")),
    ("paper_capez_table5_approach", include_str!("../../../examples/paper_capez_table5_approach.json")),
];

/// Text of a bundled example; `None` for an unknown name.
pub fn example(name: &str) -> Option<&'static str> {
    EXAMPLES.iter().find(|(n, _)| *n == name).map(|(_, text)| *text)
}

fn engine() -> Value {
    json!({
        "package": PACKAGE,
        "name": "vecteur-constellation-core",
        "version": VERSION,
        "build": {
            "profile": if cfg!(debug_assertions) { "debug" } else { "release" },
            "target": format!("{}-{}", std::env::consts::ARCH, std::env::consts::OS),
        },
        "constants": {
            "mu_earth_km3_s2": constants::MU_EARTH_KM3_S2,
            "earth_radius_km": constants::EARTH_RADIUS_KM,
            "j2": constants::J2,
            "earth_rotation_rad_s": constants::EARTH_ROTATION_RAD_S,
        },
        "conventions": constants::CONVENTIONS,
    })
}

fn internal(path: &str, message: String) -> InputError {
    InputError::new(Code::Internal, path, message)
}

/// Runs a scenario JSON text. `Ok` holds a result with status `computed`, or `unsupported`
/// for a valid scenario outside the tested envelope (every failed check listed, no outputs).
/// `Err` is an invalid scenario, or an internal fault (`Code::Internal`), which is a defect.
pub fn run_json(text: &str) -> Result<String, InputError> {
    let scenario = input::scenario(text)?;
    let mut env = Envelope::default();
    let ran = match scenario.kind.as_str() {
        "fleet_service" => service::run(&scenario.inputs, &mut env),
        "daily_capacity_screen" => capacity_screen::run(&scenario.inputs, &mut env),
        "fleet_access" => fleet_access::run(&scenario.inputs, &mut env, false),
        "bent_pipe_access" => fleet_access::run(&scenario.inputs, &mut env, true),
        "coverage_screen" => coverage_screen::run(&scenario.inputs, &mut env),
        "queue_probe" => probe::run(&scenario.inputs, &mut env),
        "receipt_audit" => audit::run(&scenario.inputs, &mut env),
        other => return Err(InputError::new(Code::Schema, "kind", format!("unknown kind `{other}`; expected {KINDS}"))),
    };
    let unsupported = env.failed();
    let body = match ran {
        Ok(Value::Object(fields)) if unsupported.is_empty() => Some(fields),
        Ok(_) if unsupported.is_empty() => return Err(internal("", "a scenario kind returned a non-object result".into())),
        Ok(_) => return Err(internal("", "a failed envelope check did not stop the computation".into())),
        Err(e) if e.is_refusal() && !unsupported.is_empty() => None,
        Err(e) if e.is_refusal() => return Err(internal(&e.path, format!("refusal without a failed envelope check: {}", e.message))),
        Err(e) => return Err(e),
    };
    let mut result = Map::new();
    result.insert("schema".into(), json!(RESULT_SCHEMA));
    result.insert("status".into(), json!(if body.is_some() { "computed" } else { "unsupported" }));
    result.insert("unsupported".into(), Value::Array(unsupported));
    result.insert("kind".into(), json!(scenario.kind));
    result.insert("label".into(), json!(scenario.label));
    result.insert("input_sha256".into(), json!(sha256::hex_digest(text.as_bytes())));
    let mut identity = engine();
    if matches!(scenario.kind.as_str(), "fleet_access" | "bent_pipe_access") {
        identity["conventions"] = json!([
            "SGP4 WGS72 AFSPC, per-satellite epochs, GMST with UT1 = UTC. The spherical station radius is the only shared constant used."
        ]);
    }
    result.insert("engine".into(), identity);
    result.insert("envelope".into(), env.json());
    match body {
        Some(fields) => {
            for (key, value) in fields {
                if result.contains_key(&key) {
                    return Err(internal("", format!("result key `{key}` collides with the result header")));
                }
                result.insert(key, value);
            }
        }
        None => {
            result.insert(
                "limits".into(),
                json!(["The scenario is valid but outside the tested envelope, so no output is computed; change the inputs named in `unsupported`."]),
            );
        }
    }
    serde_json::to_string(&Value::Object(result)).map_err(|e| internal("", format!("result serialisation failed: {e}")))
}
