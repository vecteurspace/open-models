//! Strict input handling shared by every scenario kind: the scenario wrapper, required-nullable values,
//! path-qualified errors and range checks. No field has a default anywhere.

use crate::error::{Checked, Code, Envelope, InputError};
use crate::exact::Ratio;
use crate::gaps::{Comparison, EdgePolicy};
use crate::orbit::{Pattern, Perturbation, WalkerConfig};
use crate::units::{Kilometres, Radians};
use serde::de::{DeserializeOwned, DeserializeSeed, Error as _, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer};
use serde_json::{Map, Number, Value};
use std::fmt;

/// Schema identifier of scenarios (`vecteur.<package>.<object>/<major>`).
pub const SCENARIO_SCHEMA: &str = "vecteur.constellation.scenario/1";

/// A value that must be present and may be `null`. Unlike `Option`, a missing key is an
/// error, so absence can never become a silent default.
#[derive(Clone, Debug, PartialEq)]
pub struct Nullable<T>(pub Option<T>);

impl<'de, T: DeserializeOwned> Deserialize<'de> for Nullable<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        if value.is_null() {
            return Ok(Nullable(None));
        }
        T::deserialize(value).map(|v| Nullable(Some(v))).map_err(D::Error::custom)
    }
}

/// A parsed scenario: schema checked, kind, label and the kind-specific inputs.
#[derive(Clone, Debug, PartialEq)]
pub struct Scenario {
    /// Scenario kind.
    pub kind: String,
    /// Free-text label.
    pub label: String,
    /// Kind-specific inputs.
    pub inputs: Value,
}

/// JSON reader that refuses an object holding the same key twice, which a plain parse would
/// silently resolve to the last value.
struct Strict;

impl<'de> DeserializeSeed<'de> for Strict {
    type Value = Value;
    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Value, D::Error> {
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Strict {
    type Value = Value;
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a JSON value")
    }
    fn visit_bool<E>(self, v: bool) -> Result<Value, E> {
        Ok(Value::Bool(v))
    }
    fn visit_i64<E>(self, v: i64) -> Result<Value, E> {
        Ok(Value::Number(v.into()))
    }
    fn visit_u64<E>(self, v: u64) -> Result<Value, E> {
        Ok(Value::Number(v.into()))
    }
    fn visit_f64<E: serde::de::Error>(self, v: f64) -> Result<Value, E> {
        Number::from_f64(v).map(Value::Number).ok_or_else(|| E::custom("number is not finite"))
    }
    fn visit_str<E>(self, v: &str) -> Result<Value, E> {
        Ok(Value::String(v.to_string()))
    }
    fn visit_string<E>(self, v: String) -> Result<Value, E> {
        Ok(Value::String(v))
    }
    fn visit_unit<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Value, A::Error> {
        let mut items = Vec::new();
        while let Some(item) = seq.next_element_seed(Strict)? {
            items.push(item);
        }
        Ok(Value::Array(items))
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Value, A::Error> {
        let mut object = Map::new();
        while let Some(key) = map.next_key::<String>()? {
            if object.contains_key(&key) {
                return Err(A::Error::custom(format!("duplicate key `{key}`")));
            }
            let value = map.next_value_seed(Strict)?;
            object.insert(key, value);
        }
        Ok(Value::Object(object))
    }
}

/// Parses JSON text, refusing duplicate keys and trailing characters.
pub fn parse_strict(text: &str) -> Checked<Value> {
    let invalid = |e: serde_json::Error| InputError::new(Code::InvalidJson, "", e.to_string());
    let mut deserializer = serde_json::Deserializer::from_str(text);
    let value = Strict.deserialize(&mut deserializer).map_err(invalid)?;
    deserializer.end().map_err(invalid)?;
    Ok(value)
}

/// Reads and checks the scenario wrapper (`schema`, `kind`, `label`, `inputs`).
pub fn scenario(text: &str) -> Checked<Scenario> {
    let value = parse_strict(text)?;
    let object = keys(&value, "", &["schema", "kind", "label", "inputs"])?;
    let schema: String = field(object, "schema", "")?;
    if schema != SCENARIO_SCHEMA {
        let hint = if schema.starts_with("vecteur.constellation.scenario/") { "; this engine reads major 1 only" } else { "" };
        return Err(InputError::new(Code::Schema, "schema", format!("expected `{SCENARIO_SCHEMA}`, got `{schema}`{hint}")));
    }
    Ok(Scenario {
        kind: field(object, "kind", "")?,
        label: field(object, "label", "")?,
        inputs: object.get("inputs").cloned().unwrap_or(Value::Null),
    })
}

/// Joins a path and a key.
pub fn join(path: &str, key: &str) -> String {
    if path.is_empty() {
        key.to_string()
    } else {
        format!("{path}.{key}")
    }
}

/// Checks that `value` is an object with exactly `expected` keys.
pub fn keys<'a>(value: &'a Value, path: &str, expected: &[&str]) -> Checked<&'a Map<String, Value>> {
    let object =
        value.as_object().ok_or_else(|| InputError::new(Code::Schema, path, format!("expected an object, got {}", type_name(value))))?;
    if let Some(unknown) = object.keys().find(|k| !expected.contains(&k.as_str())) {
        return Err(InputError::new(
            Code::Schema,
            &join(path, unknown),
            format!("unknown key `{unknown}`; expected keys: {}", expected.join(", ")),
        ));
    }
    if let Some(missing) = expected.iter().find(|k| !object.contains_key(**k)) {
        return Err(InputError::new(
            Code::Schema,
            &join(path, missing),
            format!("missing key `{missing}` (no defaults; use null where allowed)"),
        ));
    }
    Ok(object)
}

fn type_name(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "a boolean",
        Value::Number(_) => "a number",
        Value::String(_) => "a string",
        Value::Array(_) => "an array",
        Value::Object(_) => "an object",
    }
}

/// Deserializes `value` (strict, typed) reporting errors at `path`.
pub fn typed<T: DeserializeOwned>(value: &Value, path: &str) -> Checked<T> {
    T::deserialize(value).map_err(|e| InputError::new(Code::Schema, path, e.to_string()))
}

/// Deserializes key `key` of an object already checked by [`keys`].
pub fn field<T: DeserializeOwned>(object: &Map<String, Value>, key: &str, path: &str) -> Checked<T> {
    let at = join(path, key);
    let value = object.get(key).ok_or_else(|| InputError::new(Code::Schema, &at, format!("missing key `{key}`")))?;
    typed(value, &at)
}

/// Deserializes a list element by element so errors carry the index.
pub fn list<T: DeserializeOwned>(object: &Map<String, Value>, key: &str, path: &str, min: usize, max: usize) -> Checked<Vec<T>> {
    let at = join(path, key);
    let items: Vec<Value> = field(object, key, path)?;
    if items.len() < min || items.len() > max {
        return Err(InputError::new(Code::Range, &at, format!("expected {min} to {max} items, got {}", items.len())));
    }
    items.iter().enumerate().map(|(i, item)| typed(item, &format!("{at}[{i}]"))).collect()
}

/// Inclusive range check for a finite number.
pub fn within(path: &str, value: f64, low: f64, high: f64, what: &str) -> Checked<f64> {
    if value.is_finite() && value >= low && value <= high {
        Ok(value)
    } else {
        Err(InputError::new(Code::Range, path, format!("{what} must be within [{low}, {high}], got {value}")))
    }
}

/// Inclusive range check for an integer.
pub fn within_int(path: &str, value: u64, low: u64, high: u64, what: &str) -> Checked<u64> {
    if (low..=high).contains(&value) {
        Ok(value)
    } else {
        Err(InputError::new(Code::Range, path, format!("{what} must be within [{low}, {high}], got {value}")))
    }
}

/// Exact rational for a decision input.
pub fn exact(path: &str, value: f64) -> Checked<Ratio> {
    Ratio::from_f64(value).ok_or_else(|| InputError::new(Code::Range, path, format!("{value} has no exact decimal form within 30 digits")))
}

/// Integer count of `unit` in `value` (e.g. micro-minutes), rejecting finer precision.
pub fn fixed(path: &str, value: f64, per_unit: i128, what: &str) -> Checked<i64> {
    exact(path, value)?
        .scaled_integer(per_unit)
        .and_then(|v| i64::try_from(v).ok())
        .ok_or_else(|| InputError::new(Code::Range, path, format!("{what} {value} is finer than 1/{per_unit} or too large")))
}

/// Rejects duplicate identifiers.
pub fn unique<'a>(path: &str, ids: impl IntoIterator<Item = &'a str>) -> Checked<()> {
    let mut seen = std::collections::BTreeSet::new();
    for id in ids {
        if id.is_empty() {
            return Err(InputError::new(Code::Schema, path, "identifiers must be non-empty"));
        }
        if !seen.insert(id) {
            return Err(InputError::new(Code::Inconsistent, path, format!("duplicate identifier `{id}`")));
        }
    }
    Ok(())
}

/// Walker pattern name.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PatternIn {
    /// 360-degree node spread.
    Delta,
    /// 180-degree node spread.
    Star,
}

/// Orbit model name.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PerturbationIn {
    /// J2 secular.
    J2Secular,
    /// Two-body.
    TwoBody,
}

/// Walker input object.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct WalkerIn {
    /// Plane distribution.
    pub pattern: PatternIn,
    /// Total satellites.
    pub satellites: u32,
    /// Planes.
    pub planes: u32,
    /// Phasing factor.
    pub phasing: u32,
    /// Altitude, km.
    pub altitude_km: f64,
    /// Inclination, degrees.
    pub inclination_deg: f64,
    /// First node, degrees.
    pub raan0_deg: f64,
    /// First argument of latitude, degrees.
    pub arg_lat0_deg: f64,
    /// Orbit model.
    pub perturbation: PerturbationIn,
}

/// Largest constellation accepted.
pub const MAX_SATELLITES: u64 = 600;

impl WalkerIn {
    /// Validates and converts.
    pub fn config(&self, path: &str, env: &mut Envelope) -> Checked<WalkerConfig> {
        within_int(&join(path, "satellites"), u64::from(self.satellites), 1, MAX_SATELLITES, "satellites")?;
        within_int(&join(path, "planes"), u64::from(self.planes), 1, u64::from(self.satellites), "planes")?;
        if self.satellites % self.planes != 0 {
            return Err(InputError::new(
                Code::Inconsistent,
                &join(path, "planes"),
                format!("{} planes do not divide {} satellites", self.planes, self.satellites),
            ));
        }
        if self.phasing >= self.planes {
            return Err(InputError::new(
                Code::Inconsistent,
                &join(path, "phasing"),
                format!("phasing must be below the plane count {}", self.planes),
            ));
        }
        let altitude = within(&join(path, "altitude_km"), self.altitude_km, 100.0, 40_000.0, "altitude")?;
        env.at_least(
            "altitude_min",
            &join(path, "altitude_km"),
            altitude,
            300.0,
            "drag is not modelled; below 300 km circular orbits decay within days",
        );
        env.at_most(
            "altitude_max",
            &join(path, "altitude_km"),
            altitude,
            2_000.0,
            "tests and cross-checks cover circular low Earth orbits up to 2,000 km",
        );
        let inclination = within(&join(path, "inclination_deg"), self.inclination_deg, 0.0, 180.0, "inclination")?;
        let raan0 = within(&join(path, "raan0_deg"), self.raan0_deg, -360.0, 360.0, "first node")?;
        let arg_lat0 = within(&join(path, "arg_lat0_deg"), self.arg_lat0_deg, -360.0, 360.0, "first argument of latitude")?;
        let finite = |v: Option<Radians>| v.ok_or_else(|| InputError::new(Code::Range, path, "angle not finite"));
        Ok(WalkerConfig {
            pattern: match self.pattern {
                PatternIn::Delta => Pattern::Delta,
                PatternIn::Star => Pattern::Star,
            },
            satellites: self.satellites,
            planes: self.planes,
            phasing: self.phasing,
            altitude: Kilometres::new(altitude).ok_or_else(|| InputError::new(Code::Range, path, "altitude not finite"))?,
            inclination: finite(Radians::from_degrees(inclination))?,
            raan0: finite(Radians::from_degrees(raan0))?,
            arg_lat0: finite(Radians::from_degrees(arg_lat0))?,
            perturbation: match self.perturbation {
                PerturbationIn::J2Secular => Perturbation::J2Secular,
                PerturbationIn::TwoBody => Perturbation::TwoBody,
            },
        })
    }
}

/// Promise comparison name.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ComparisonIn {
    /// <=.
    AtMost,
    /// <.
    LessThan,
}

impl ComparisonIn {
    /// Core form.
    pub fn core(self) -> Comparison {
        match self {
            ComparisonIn::AtMost => Comparison::AtMost,
            ComparisonIn::LessThan => Comparison::LessThan,
        }
    }
}

/// Edge policy name.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum EdgePolicyIn {
    /// Window boundaries count as receipts.
    IncludeEdges,
    /// Interior gaps only.
    InteriorOnly,
    /// Every gap that touches the window, whole.
    Whole,
}

impl EdgePolicyIn {
    /// Core form.
    pub fn core(self) -> EdgePolicy {
        match self {
            EdgePolicyIn::IncludeEdges => EdgePolicy::IncludeEdges,
            EdgePolicyIn::InteriorOnly => EdgePolicy::InteriorOnly,
            EdgePolicyIn::Whole => EdgePolicy::Whole,
        }
    }

    /// Stable identifier.
    pub fn as_str(self) -> &'static str {
        match self {
            EdgePolicyIn::IncludeEdges => "include_edges",
            EdgePolicyIn::InteriorOnly => "interior_only",
            EdgePolicyIn::Whole => "whole",
        }
    }
}

/// Update promise.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct PromiseIn {
    /// Largest acceptable gap between updates, minutes.
    pub max_gap_min: f64,
    /// Comparison with the limit.
    pub comparison: ComparisonIn,
    /// Edge policy.
    pub edge_policy: EdgePolicyIn,
    /// Receipts older than this at arrival are not updates; `null` counts every receipt.
    pub freshness_limit_min: Nullable<f64>,
}

impl PromiseIn {
    /// Human text of the promise.
    pub fn text(&self) -> String {
        let cmp = match self.comparison {
            ComparisonIn::AtMost => "at most",
            ComparisonIn::LessThan => "less than",
        };
        let fresh = match self.freshness_limit_min.0 {
            Some(limit) => format!(", counting only receipts at most {limit} min old"),
            None => String::new(),
        };
        let edges = match self.edge_policy {
            EdgePolicyIn::Whole => "whole gaps".to_string(),
            policy => format!("{} edges", policy.as_str()),
        };
        format!("every vessel's gap between server receipts is {cmp} {} min ({edges}){fresh}", self.max_gap_min)
    }
}

/// Launch package for an exact plane count.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct PackageIn {
    /// Plane count the package deploys.
    pub planes: u32,
    /// Price, EUR.
    pub price_eur: u64,
}

/// Illustrative build and launch prices.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct CostIn {
    /// Build price per satellite, EUR.
    pub build_per_satellite_eur: u64,
    /// Launch price per orbital plane, EUR.
    pub launch_per_plane_eur: u64,
    /// Packages priced for an exact plane count.
    pub plane_packages: Vec<PackageIn>,
}

/// Cost of one configuration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CostOut {
    /// Build, EUR.
    pub build_eur: u128,
    /// Launch, EUR.
    pub launch_eur: u128,
    /// `per_plane` or `package_<planes>`.
    pub launch_basis: String,
    /// Build plus launch, EUR.
    pub total_eur: u128,
}

impl CostIn {
    /// Validates magnitudes.
    pub fn check(&self, path: &str) -> Checked<()> {
        let limit = 1_000_000_000_000;
        within_int(&join(path, "build_per_satellite_eur"), self.build_per_satellite_eur, 0, limit, "build price")?;
        within_int(&join(path, "launch_per_plane_eur"), self.launch_per_plane_eur, 0, limit, "launch price")?;
        for (i, p) in self.plane_packages.iter().enumerate() {
            let at = format!("{path}.plane_packages[{i}]");
            within_int(&join(&at, "planes"), u64::from(p.planes), 1, 1_000, "package planes")?;
            within_int(&join(&at, "price_eur"), p.price_eur, 0, limit, "package price")?;
        }
        Ok(())
    }

    /// Cheapest launch: per plane, or a package for exactly this plane count.
    pub fn cost(&self, satellites: u32, planes: u32) -> CostOut {
        let build_eur = u128::from(satellites) * u128::from(self.build_per_satellite_eur);
        let mut launch_eur = u128::from(planes) * u128::from(self.launch_per_plane_eur);
        let mut launch_basis = "per_plane".to_string();
        for package in self.plane_packages.iter().filter(|p| p.planes == planes) {
            if u128::from(package.price_eur) < launch_eur {
                launch_eur = u128::from(package.price_eur);
                launch_basis = format!("package_{}_planes", package.planes);
            }
        }
        CostOut { build_eur, launch_eur, launch_basis, total_eur: build_eur + launch_eur }
    }
}

impl CostOut {
    /// JSON form.
    pub fn json(&self) -> Value {
        serde_json::json!({
            "build_eur": self.build_eur as f64, "launch_eur": self.launch_eur as f64,
            "launch_basis": self.launch_basis, "total_eur": self.total_eur as f64,
            "label": "illustrative example prices, not quotes"
        })
    }
}
