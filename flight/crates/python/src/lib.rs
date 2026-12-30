//! Python binding: plain Python values in, plain Python values out. Every check lives in the core.

use pyo3::exceptions::{PyRuntimeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyBytes, PyDict, PyFloat, PyInt, PyList, PyString, PyTuple};
use serde_json::{Map, Number, Value};
use vecteur_flight_core::Stop;

fn read(value: &Bound<'_, PyAny>, name: &str) -> PyResult<Value> {
    if value.is_none() {
        return Ok(Value::Null);
    }
    if let Ok(b) = value.cast::<PyBool>() {
        return Ok(Value::Bool(b.is_true()));
    }
    if let Ok(s) = value.cast::<PyString>() {
        return Ok(Value::String(s.to_str()?.to_owned()));
    }
    if let Ok(d) = value.cast::<PyDict>() {
        let mut map = Map::new();
        for (key, item) in d.iter() {
            let key: String = key.extract().map_err(|_| PyValueError::new_err(format!("{name}: names of inputs must be text.")))?;
            let item = read(&item, &key)?;
            map.insert(key, item);
        }
        return Ok(Value::Object(map));
    }
    if value.cast::<PyList>().is_ok() || value.cast::<PyTuple>().is_ok() {
        return value.try_iter()?.map(|item| read(&item?, name)).collect::<PyResult<_>>().map(Value::Array);
    }
    let number: f64 = value.extract().map_err(|_| PyValueError::new_err(format!("{name} must be a number, text, list or dict.")))?;
    Number::from_f64(number).map(Value::Number).ok_or_else(|| PyValueError::new_err(format!("{name} must be a finite number.")))
}

fn write<'py>(py: Python<'py>, value: &Value) -> PyResult<Bound<'py, PyAny>> {
    Ok(match value {
        Value::Null => py.None().into_bound(py),
        Value::Bool(b) => PyBool::new(py, *b).to_owned().into_any(),
        Value::Number(n) => match n.as_i64() {
            Some(i) => PyInt::new(py, i).into_any(),
            None => PyFloat::new(py, n.as_f64().unwrap_or(f64::NAN)).into_any(),
        },
        Value::String(s) => PyString::new(py, s).into_any(),
        Value::Array(items) => {
            let list = PyList::empty(py);
            for item in items {
                list.append(write(py, item)?)?;
            }
            list.into_any()
        }
        Value::Object(map) => {
            let dict = PyDict::new(py);
            for (key, item) in map {
                dict.set_item(key, write(py, item)?)?;
            }
            dict.into_any()
        }
    })
}

/// Runs one function of the core by name. A wrong input raises `ValueError`, a defect `RuntimeError`.
#[pyfunction]
fn call<'py>(py: Python<'py>, name: &str, inputs: &Bound<'py, PyDict>) -> PyResult<Bound<'py, PyAny>> {
    let inputs = read(inputs.as_any(), name)?;
    let (numbers, passes) = py.detach(|| vecteur_flight_core::call(name, &inputs)).map_err(|stop| match stop {
        Stop::Input(why) => PyValueError::new_err(why),
        Stop::Defect(why) => PyRuntimeError::new_err(why),
    })?;
    let found = write(py, &numbers)?;
    for (place, all) in passes.into_iter().enumerate() {
        let packed = PyBytes::new_with(py, 24 * all.len(), |room| {
            for (to, (window, satellite)) in room.chunks_exact_mut(24).zip(&all) {
                for (to, number) in to.chunks_exact_mut(8).zip([window[0], window[1], *satellite as f64]) {
                    to.copy_from_slice(&number.to_ne_bytes());
                }
            }
            Ok(())
        })?;
        found.get_item("places")?.get_item(place)?.set_item("passes", packed)?;
    }
    Ok(found)
}

#[pymodule]
fn _core(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(call, m)?)?;
    m.add("__version__", env!("CARGO_PKG_VERSION"))
}
