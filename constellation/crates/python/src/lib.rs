//! Python binding: one JSON text in, one JSON text out. Validation lives in the core.

use pyo3::exceptions::PyRuntimeError;
use pyo3::prelude::*;
use vecteur_constellation_core::error::Code;

/// Runs a scenario given as JSON text. Returns `(True, result_json)` for a computed or
/// refused result, or `(False, invalid_json)` for an invalid scenario, which the Python layer
/// raises as `ScenarioError`. An internal fault raises `RuntimeError`: it is a defect.
#[pyfunction]
fn run(py: Python<'_>, scenario_json: String) -> PyResult<(bool, String)> {
    match py.detach(move || vecteur_constellation_core::run_json(&scenario_json)) {
        Ok(result) => Ok((true, result)),
        Err(error) if error.code == Code::Internal => Err(PyRuntimeError::new_err(format!("internal fault (a defect): {error}"))),
        Err(error) => Ok((false, error.to_json().to_string())),
    }
}

/// Version of the numerical core (also the package version).
#[pyfunction]
fn core_version() -> &'static str {
    vecteur_constellation_core::VERSION
}

/// Names of the bundled example scenarios, default first.
#[pyfunction]
fn example_names() -> Vec<&'static str> {
    vecteur_constellation_core::EXAMPLES.iter().map(|(name, _)| *name).collect()
}

/// JSON text of a bundled example, or `None` for an unknown name.
#[pyfunction]
fn example(name: &str) -> Option<&'static str> {
    vecteur_constellation_core::example(name)
}

#[pymodule]
fn _core(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(run, m)?)?;
    m.add_function(wrap_pyfunction!(core_version, m)?)?;
    m.add_function(wrap_pyfunction!(example_names, m)?)?;
    m.add_function(wrap_pyfunction!(example, m)?)?;
    Ok(())
}
