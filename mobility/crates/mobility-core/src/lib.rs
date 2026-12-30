//! Hybrid chemical/electric transfer from a geostationary transfer orbit to the geostationary
//! orbit, with ordered customer handovers, reserve and contract balance.
//!
//! The public entry is [`simulate_json`]: scenario JSON text in, result JSON text out. Every
//! input key is required, except `force_model.sun_moon`, which counts as false when it is absent.
//! An input outside the tested envelope gets a typed refusal instead of numbers. See `API.md` for
//! the contract.

#![forbid(unsafe_code)]

pub mod chemical;
pub mod constants;
pub mod drift;
pub mod electric;
pub mod engine;
pub mod orbit;
pub mod qlaw;
pub mod rocket;
pub mod scenario;
pub mod service;
pub mod sha256;
pub mod sun;
pub mod units;

/// Digest of the engine source this library was compiled from (see `build.rs`).
pub const ENGINE_BUILD: &str = env!("MOBILITY_ENGINE_BUILD");

use serde::de::{self, Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Number, Value};
use std::fmt;

/// A JSON value parsed with duplicate object keys refused (serde_json keeps the last silently).
struct Strict(Value);

impl<'de> Deserialize<'de> for Strict {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        d.deserialize_any(StrictVisitor)
    }
}

struct StrictVisitor;

impl<'de> Visitor<'de> for StrictVisitor {
    type Value = Strict;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a JSON value")
    }
    fn visit_bool<E: de::Error>(self, v: bool) -> Result<Strict, E> {
        Ok(Strict(Value::Bool(v)))
    }
    fn visit_i64<E: de::Error>(self, v: i64) -> Result<Strict, E> {
        Ok(Strict(Value::Number(v.into())))
    }
    fn visit_u64<E: de::Error>(self, v: u64) -> Result<Strict, E> {
        Ok(Strict(Value::Number(v.into())))
    }
    fn visit_f64<E: de::Error>(self, v: f64) -> Result<Strict, E> {
        Number::from_f64(v).map(|n| Strict(Value::Number(n))).ok_or_else(|| E::custom("non-finite number"))
    }
    fn visit_str<E: de::Error>(self, v: &str) -> Result<Strict, E> {
        Ok(Strict(Value::String(v.to_string())))
    }
    fn visit_string<E: de::Error>(self, v: String) -> Result<Strict, E> {
        Ok(Strict(Value::String(v)))
    }
    fn visit_unit<E: de::Error>(self) -> Result<Strict, E> {
        Ok(Strict(Value::Null))
    }
    fn visit_none<E: de::Error>(self) -> Result<Strict, E> {
        Ok(Strict(Value::Null))
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Strict, A::Error> {
        let mut items = Vec::new();
        while let Some(Strict(v)) = seq.next_element()? {
            items.push(v);
        }
        Ok(Strict(Value::Array(items)))
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Strict, A::Error> {
        let mut obj = Map::new();
        while let Some(key) = map.next_key::<String>()? {
            if obj.contains_key(&key) {
                return Err(de::Error::custom(format!("duplicate key {key:?}")));
            }
            let Strict(v) = map.next_value()?;
            obj.insert(key, v);
        }
        Ok(Strict(Value::Object(obj)))
    }
}

/// Parse JSON text strictly (no duplicate keys, finite numbers only).
pub fn parse_strict(text: &str) -> Result<Value, String> {
    serde_json::from_str::<Strict>(text).map(|s| s.0).map_err(|e| format!("not valid JSON: {e}"))
}

/// Run a scenario given as JSON text and return the result document as JSON text.
///
/// The document's `status` is `computed`, `unsupported` (typed refusal outside the tested
/// envelope), `invalid` (input errors listed with their paths) or `error` (internal fault).
pub fn simulate_json(text: &str) -> String {
    let doc = match parse_strict(text) {
        Err(message) => engine::invalid(&[scenario::FieldError { code: "invalid_json", path: "$".into(), message }]),
        Ok(value) => match scenario::read(&value) {
            Err(errors) => engine::invalid(&errors),
            Ok(sc) => {
                // Identity of the scenario as read: re-serialised with sorted keys, no
                // whitespace, UTF-8 and shortest round-trip numbers, so the same scenario gives
                // the same digest from a file, from stdin or from a Python dict.
                let input_sha256 = sha256::hex_digest(value.to_string().as_bytes());
                let out = units::Out::default();
                let result = engine::simulate(&sc, &input_sha256, &out);
                let faults = out.faults();
                if faults.is_empty() {
                    result
                } else {
                    engine::internal_error(&faults)
                }
            }
        },
    };
    doc.to_string()
}
