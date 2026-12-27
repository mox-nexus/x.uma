//! Python values as JSON values and back.

use pyo3::prelude::*;
use pyo3::types::{PyBool, PyDict, PyFloat, PyInt, PyList, PyString, PyTuple};
use rumi_config::domain::{ContextError, MAX_CONTEXT_DEPTH};
use serde_json::{Map, Number, Value};

/// The depth limit also ends a container that holds itself.
pub fn from_py(value: &Bound<'_, PyAny>) -> Result<Value, ContextError> {
    read(value, MAX_CONTEXT_DEPTH)
}

fn read(value: &Bound<'_, PyAny>, depth: usize) -> Result<Value, ContextError> {
    let Some(inner) = depth.checked_sub(1) else {
        return Err(ContextError::new(
            format!("a context nests at most {MAX_CONTEXT_DEPTH} deep"),
            [("max", MAX_CONTEXT_DEPTH.into())],
        ));
    };
    if let Ok(text) = value.cast::<PyString>() {
        string(text).map(Value::String)
    } else if let Ok(entries) = value.cast::<PyDict>() {
        let mut object = Map::with_capacity(entries.len());
        for (key, value) in entries {
            let key = key.cast::<PyString>().map_err(|_| refuse("a key", &key))?;
            object.insert(string(key)?, read(&value, inner)?);
        }
        Ok(Value::Object(object))
    } else if let Ok(items) = value.cast::<PyList>() {
        items.iter().map(|item| read(&item, inner)).collect()
    } else if let Ok(items) = value.cast::<PyTuple>() {
        items.iter().map(|item| read(&item, inner)).collect()
    } else if let Ok(flag) = value.cast::<PyBool>() {
        Ok(Value::Bool(flag.is_true()))
    } else if value.is_none() {
        Ok(Value::Null)
    } else {
        number(value)
            .map(Value::Number)
            .ok_or_else(|| refuse("a value", value))
    }
}

/// An integer beyond 64 bits becomes a float, as it does when JSON text is
/// parsed. Infinity and NaN have no JSON form.
fn number(value: &Bound<'_, PyAny>) -> Option<Number> {
    if value.is_instance_of::<PyInt>() {
        if let Ok(n) = value.extract::<i64>() {
            return Some(n.into());
        }
        if let Ok(n) = value.extract::<u64>() {
            return Some(n.into());
        }
    } else if !value.is_instance_of::<PyFloat>() {
        return None;
    }
    Number::from_f64(value.extract().ok()?)
}

/// A `str` holding a lone surrogate has no UTF-8 form.
fn string(text: &Bound<'_, PyString>) -> Result<String, ContextError> {
    text.to_str()
        .map(str::to_owned)
        .map_err(|_| ContextError::new("a context string must be valid Unicode", []))
}

fn refuse(what: &str, value: &Bound<'_, PyAny>) -> ContextError {
    let kind = value
        .get_type()
        .name()
        .map_or_else(|_| "unknown".to_owned(), |n| n.to_string());
    ContextError::new(
        format!("{what} of type {kind} has no JSON form"),
        [("type", kind.into())],
    )
}

pub fn to_py<'py>(py: Python<'py>, value: &Value) -> PyResult<Bound<'py, PyAny>> {
    Ok(match value {
        Value::Null => py.None().into_bound(py),
        Value::Bool(flag) => PyBool::new(py, *flag).to_owned().into_any(),
        Value::Number(n) => match (n.as_i64(), n.as_u64()) {
            (Some(n), _) => n.into_pyobject(py)?.into_any(),
            (None, Some(n)) => n.into_pyobject(py)?.into_any(),
            (None, None) => n.as_f64().into_pyobject(py)?.into_any(),
        },
        Value::String(text) => PyString::new(py, text).into_any(),
        Value::Array(items) => {
            let list = PyList::empty(py);
            for item in items {
                list.append(to_py(py, item)?)?;
            }
            list.into_any()
        }
        Value::Object(entries) => {
            let dict = PyDict::new(py);
            for (key, value) in entries {
                dict.set_item(key, to_py(py, value)?)?;
            }
            dict.into_any()
        }
    })
}
