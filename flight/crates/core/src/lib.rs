//! One orbit, light, passes and a day in service, for one satellite or a fleet. Knows no project:
//! named numbers in, named numbers out.
#![forbid(unsafe_code)]

pub mod cover;
pub mod day;
pub mod decay;
pub mod ground;
pub mod input;
pub mod laws;
pub mod look;
pub mod numerical;
pub mod orbit;
pub mod overview;
pub mod passes;
pub mod search;
pub mod service;
pub mod sky;
pub mod trace;

use input::{Answer, Fields};
use serde_json::Value;
use std::panic::{catch_unwind, AssertUnwindSafe};

/// Why there is no result.
#[derive(Debug, PartialEq, Eq)]
pub enum Stop {
    /// An input is wrong: one sentence that names it.
    Input(String),
    /// A defect of this package.
    Defect(String),
}

/// What a function gives: its numbers by name and, of a survey that was asked for them, the passes over each place.
/// A large fleet passes millions of times, and as named numbers each pass weighed twenty times what it says.
pub type Found = (Value, Vec<cover::Passes>);

/// Runs one function by name.
pub fn call(name: &str, inputs: &Value) -> Result<Found, Stop> {
    guarded(name, || {
        let f = Fields::new(inputs, "")?;
        let numbers = match name {
            "orbit" => overview::orbit(&f),
            "track" => overview::track(&f),
            "compare_models" => overview::compare(&f),
            "cover" => return cover::cover(&f),
            "day" => day::day(&f),
            "decay" => decay::decay(&f),
            "look" => look::look(&f),
            "rocket" => laws::rocket(&f),
            _ => Err(format!("{name} is not a function of flight.")),
        };
        Ok((numbers?, Vec::new()))
    })
}

/// Turns a panic into a sentence: a caller in another language would not catch it as an error.
fn guarded<T>(name: &str, work: impl FnOnce() -> Answer<T>) -> Result<T, Stop> {
    match catch_unwind(AssertUnwindSafe(work)) {
        Ok(answer) => answer.map_err(Stop::Input),
        Err(stop) => {
            let why = stop.downcast_ref::<String>().map(String::as_str).or_else(|| stop.downcast_ref::<&str>().copied());
            Err(Stop::Defect(format!("{name} stopped on a defect of flight: {}.", why.unwrap_or("no reason given"))))
        }
    }
}

#[cfg(test)]
#[path = "../../../tests/lib.rs"]
mod tests;
