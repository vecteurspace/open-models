//! Unit-carrying scalars for the propulsion bookkeeping, and the finite-number guard used when
//! results are written. A non-finite value never leaves the engine as a JSON `null`.

use std::cell::RefCell;

/// Mass in kilograms.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
pub struct Kg(pub f64);
/// Speed or velocity change in metres per second.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
pub struct Mps(pub f64);
/// Duration in seconds; also the unit of specific impulse.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
pub struct Seconds(pub f64);
/// Force in newtons.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
pub struct Newtons(pub f64);

/// Builds JSON numbers and records any non-finite value instead of silently writing `null`.
#[derive(Default)]
pub struct Out {
    bad: RefCell<Vec<String>>,
}

impl Out {
    /// A finite JSON number, or a recorded fault naming `what`.
    pub fn n(&self, what: &str, x: f64) -> serde_json::Value {
        match serde_json::Number::from_f64(x) {
            Some(num) => serde_json::Value::Number(num),
            None => {
                self.bad.borrow_mut().push(format!("{what} = {x}"));
                serde_json::Value::Null
            }
        }
    }

    /// An optional number: `None` is written as an explicit `null` (a declared absence).
    pub fn opt(&self, what: &str, x: Option<f64>) -> serde_json::Value {
        x.map_or(serde_json::Value::Null, |v| self.n(what, v))
    }

    /// A column of finite numbers.
    pub fn column(&self, what: &str, xs: &[f64]) -> serde_json::Value {
        serde_json::Value::Array(xs.iter().map(|&x| self.n(what, x)).collect())
    }

    /// The recorded faults; empty when every number was finite.
    pub fn faults(self) -> Vec<String> {
        self.bad.into_inner()
    }
}
