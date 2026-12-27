//! The `xuma` Python package: a [`Domain`] list behind one `Matcher` class.
//!
//! The stubs, which are what a user reads, are in `xuma.pyi`.

#[cfg(feature = "bench")]
mod floor;
mod json;

use std::collections::BTreeMap;
use std::fmt::Display;
use std::sync::LazyLock;

use pyo3::create_exception;
use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::types::PyType;
use rumi_config::domain::{self, Domain, DomainMatch, DomainMatcher, MatchedAction};
use serde_json::Value;

static DOMAINS: LazyLock<[Domain; 3]> = LazyLock::new(|| {
    [
        rumi_config::kv::domain(),
        rumi_http::domain(),
        rumi_agent::domain(),
    ]
});

create_exception!(xuma, LoadError, PyValueError, "The config is wrong.");
create_exception!(
    xuma,
    ContextError,
    PyValueError,
    "The value passed to a match is not the domain's context."
);

/// Raise `error` as `class`, with its reason and metadata as attributes.
fn raise(
    class: &Bound<'_, PyType>,
    error: &impl Display,
    reason: &str,
    metadata: &BTreeMap<&'static str, Value>,
) -> PyErr {
    let build = || {
        let raised = class.call1((error.to_string(),))?;
        raised.setattr("reason", reason)?;
        let values = pyo3::types::PyDict::new(class.py());
        for (key, value) in metadata {
            values.set_item(key, json::to_py(class.py(), value)?)?;
        }
        raised.setattr("metadata", values)?;
        Ok(PyErr::from_value(raised))
    };
    build().unwrap_or_else(|failed| failed)
}

fn context_error(py: Python<'_>, error: &domain::ContextError) -> PyErr {
    let class = py.get_type::<ContextError>();
    raise(&class, error, error.reason(), error.metadata())
}

/// The action a match ended in, as the config wrote it.
#[pyclass(frozen, module = "xuma")]
struct Action(MatchedAction);

#[pymethods]
impl Action {
    #[getter]
    fn index(&self) -> u32 {
        self.0.index
    }

    #[getter]
    fn name(&self) -> &str {
        &self.0.name
    }

    #[getter]
    fn type_url(&self) -> &str {
        &self.0.type_url
    }

    /// A new dict each time: the matcher hands one `Action` to every caller.
    #[getter]
    fn config<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        json::to_py(py, &self.0.config)
    }

    fn __repr__(&self) -> String {
        format!(
            "Action(index={}, name={:?}, type_url={:?}, config={})",
            self.0.index, self.0.name, self.0.type_url, self.0.config
        )
    }
}

/// How a match ended.
#[pyclass(frozen, get_all, module = "xuma")]
struct ActionMatchResult {
    kind: &'static str,
    action: Option<Py<Action>>,
    fallback: bool,
}

#[pymethods]
impl ActionMatchResult {
    fn __repr__(&self) -> String {
        let action = self
            .action
            .as_ref()
            .map_or_else(|| "None".to_owned(), |a| a.get().__repr__());
        let fallback = if self.fallback { "True" } else { "False" };
        format!(
            "ActionMatchResult(kind={:?}, action={action}, fallback={fallback})",
            self.kind
        )
    }
}

/// What one rule did.
#[pyclass(frozen, get_all, module = "xuma")]
struct TraceStep {
    rule: usize,
    result: &'static str,
    detail: String,
}

#[pymethods]
impl TraceStep {
    fn __repr__(&self) -> String {
        format!(
            "TraceStep(rule={}, result={:?}, detail={:?})",
            self.rule, self.result, self.detail
        )
    }
}

/// A match and what each rule did on the way to it.
#[pyclass(frozen, get_all, module = "xuma")]
struct Trace {
    result: Py<ActionMatchResult>,
    steps: Vec<Py<TraceStep>>,
}

/// A loaded rule set. Immutable, and safe to share between threads.
#[pyclass(frozen, module = "xuma")]
struct Matcher {
    rules: DomainMatcher,
    actions: Vec<Py<Action>>,
}

impl Matcher {
    fn result(&self, py: Python<'_>, found: &DomainMatch<'_>) -> ActionMatchResult {
        ActionMatchResult {
            kind: found.kind(),
            action: found
                .action()
                .map(|a| self.actions[a.index as usize].clone_ref(py)),
            fallback: found.fallback(),
        }
    }
}

#[pymethods]
impl Matcher {
    /// Load a config: an `xds.type.matcher.v3.Matcher` as protojson text.
    #[staticmethod]
    fn from_config(py: Python<'_>, domain: &str, config: &str) -> PyResult<Self> {
        let rules = domain::find(&*DOMAINS, domain)
            .and_then(|d| d.load(config))
            .map_err(|e| {
                let class = py.get_type::<LoadError>();
                raise(&class, &e, e.reason().as_str(), e.metadata())
            })?;
        let actions = rules
            .actions()
            .iter()
            .map(|a| Py::new(py, Action(a.clone())))
            .collect::<PyResult<_>>()?;
        Ok(Self { rules, actions })
    }

    /// Match one context.
    fn r#match(&self, context: &Bound<'_, PyAny>) -> PyResult<ActionMatchResult> {
        let py = context.py();
        let found = json::from_py(context)
            .and_then(|c| self.rules.evaluate(c))
            .map_err(|e| context_error(py, &e))?;
        Ok(self.result(py, &found))
    }

    /// Match one context and say what each rule did.
    fn trace(&self, context: &Bound<'_, PyAny>) -> PyResult<Trace> {
        let py = context.py();
        let trace = json::from_py(context)
            .and_then(|c| self.rules.trace(c))
            .map_err(|e| context_error(py, &e))?;
        let result = Py::new(py, self.result(py, &trace.result))?;
        let steps = trace
            .steps
            .into_iter()
            .map(|s| {
                let step = TraceStep {
                    rule: s.rule,
                    result: s.result,
                    detail: s.detail,
                };
                Py::new(py, step)
            })
            .collect::<PyResult<_>>()?;
        Ok(Trace { result, steps })
    }
}

/// The domains this build has.
#[pyfunction]
fn domains() -> Vec<&'static str> {
    DOMAINS.iter().map(Domain::name).collect()
}

#[pymodule]
fn xuma(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<Matcher>()?;
    m.add_class::<ActionMatchResult>()?;
    m.add_class::<Action>()?;
    m.add_class::<Trace>()?;
    m.add_class::<TraceStep>()?;
    m.add("LoadError", m.py().get_type::<LoadError>())?;
    m.add("ContextError", m.py().get_type::<ContextError>())?;
    m.add_function(wrap_pyfunction!(domains, m)?)?;
    #[cfg(feature = "bench")]
    floor::register(m)?;
    Ok(())
}
