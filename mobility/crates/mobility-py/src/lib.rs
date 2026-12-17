//! Python binding: one function from scenario JSON text to result JSON text. Validation,
//! physics and the result document live in `mobility-core`; Python owns the dict door.

#![forbid(unsafe_code)]

use pyo3::prelude::*;

/// Run a scenario given as JSON text; returns the result document as JSON text.
#[pyfunction]
fn simulate_json(py: Python<'_>, text: &str) -> String {
    let owned = text.to_string();
    py.detach(move || mobility_core::simulate_json(&owned))
}

/// Version of the compiled engine.
#[pyfunction]
fn engine_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// The compiled engine module.
#[pymodule]
fn _engine(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(simulate_json, m)?)?;
    m.add_function(wrap_pyfunction!(engine_version, m)?)?;
    Ok(())
}
