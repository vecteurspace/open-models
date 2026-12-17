//! Input errors. Every rejection names a code, the JSON path and a human message.

use serde_json::{json, Value};
use std::fmt;

/// Category of an input rejection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Code {
    /// The text is not JSON.
    InvalidJson,
    /// Unknown, missing or wrongly typed key.
    Schema,
    /// Value outside the physical or validated envelope.
    Range,
    /// Values that contradict each other.
    Inconsistent,
    /// A valid request this model does not cover.
    Unsupported,
    /// A defect in the engine; never an answer.
    Internal,
}

impl Code {
    /// Stable identifier used in results and by the Python layer.
    pub fn as_str(self) -> &'static str {
        match self {
            Code::InvalidJson => "invalid_json",
            Code::Schema => "schema",
            Code::Range => "range",
            Code::Inconsistent => "inconsistent",
            Code::Unsupported => "unsupported",
            Code::Internal => "internal",
        }
    }
}

/// A rejected input, or a refusal of a valid scenario outside the envelope (`Unsupported`,
/// with the id of the failed envelope check).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InputError {
    /// Category.
    pub code: Code,
    /// JSON path such as `inputs.alternatives[1].walker.phasing`.
    pub path: String,
    /// Explanation for an engineer.
    pub message: String,
    /// Envelope check id for refusals.
    pub check: Option<&'static str>,
}

impl InputError {
    /// Builds an error.
    pub fn new(code: Code, path: &str, message: impl Into<String>) -> Self {
        Self { code, path: path.to_string(), message: message.into(), check: None }
    }

    /// A refusal: the scenario is valid but outside the tested envelope (check `check`).
    pub fn refuse(check: &'static str, path: &str, message: impl Into<String>) -> Self {
        Self { code: Code::Unsupported, path: path.to_string(), message: message.into(), check: Some(check) }
    }

    /// True for a refusal of a valid scenario.
    pub fn is_refusal(&self) -> bool {
        self.code == Code::Unsupported
    }

    /// JSON form `{"status": "invalid", "errors": [{"code", "path", "message"}]}`.
    pub fn to_json(&self) -> Value {
        json!({"status": "invalid", "errors": [{"code": self.code.as_str(), "path": self.path, "message": self.message}]})
    }
}

impl fmt::Display for InputError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} at {}: {}", self.code.as_str(), self.path, self.message)
    }
}

impl std::error::Error for InputError {}

/// Result alias for input handling.
pub type Checked<T> = Result<T, InputError>;

/// Records every envelope check a run makes, so each result states its values and limits.
/// Checks only record; [`Envelope::close`] refuses the scenario, before any computation, when
/// one of them failed, and the result then lists every failed check.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Envelope {
    checks: Vec<Value>,
}

impl Envelope {
    /// Records one check; `test` is `(value, limit, rule, inside)`.
    fn record(&mut self, id: &'static str, path: &str, test: (Value, Value, &str, bool), note: &str) {
        let (value, limit, rule, inside) = test;
        self.checks.push(json!({"id": id, "path": path, "value": value, "limit": limit, "rule": rule, "inside": inside, "note": note}));
    }

    /// Records `value <= limit`.
    pub fn at_most(&mut self, id: &'static str, path: &str, value: f64, limit: f64, note: &str) {
        self.record(id, path, (json!(value), json!(limit), "<=", value <= limit), note);
    }

    /// Records `value >= limit`.
    pub fn at_least(&mut self, id: &'static str, path: &str, value: f64, limit: f64, note: &str) {
        self.record(id, path, (json!(value), json!(limit), ">=", value >= limit), note);
    }

    /// Records a scope condition that must hold (`inside`).
    pub fn require(&mut self, id: &'static str, path: &str, inside: bool, note: &str) {
        self.record(id, path, (json!(inside), json!(true), "==", inside), note);
    }

    /// Refuses when a recorded check failed. Call before computing.
    pub fn close(&self) -> Checked<()> {
        match self.failed().first() {
            None => Ok(()),
            Some(first) => Err(InputError::refuse(
                "envelope",
                first["path"].as_str().unwrap_or(""),
                first["note"].as_str().unwrap_or("outside the tested envelope"),
            )),
        }
    }

    /// The failed checks as `unsupported[]` entries `{code, path, reason}`.
    pub fn failed(&self) -> Vec<Value> {
        self.checks
            .iter()
            .filter(|c| c["inside"] == json!(false))
            .map(|c| {
                json!({
                    "code": c["id"],
                    "path": c["path"],
                    "reason": format!("{} = {} is outside the tested envelope ({} {}): {}", c["id"].as_str().unwrap_or(""), c["value"], c["rule"].as_str().unwrap_or(""), c["limit"], c["note"].as_str().unwrap_or("")),
                })
            })
            .collect()
    }

    /// The recorded checks.
    pub fn json(&self) -> Value {
        json!({"checks": self.checks})
    }
}
