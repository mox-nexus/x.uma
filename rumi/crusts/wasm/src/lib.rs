//! The `xuma` npm package: a [`Domain`] list behind one `Matcher` class.

#[cfg(feature = "bench")]
mod floor;

use std::collections::BTreeMap;
use std::sync::LazyLock;

use js_sys::{Array, Object, Reflect, JSON};
use rumi_config::domain::{self, ContextError, Domain, DomainMatch, DomainMatcher};
use serde_json::{json, Value};
use wasm_bindgen::{intern, prelude::*};

static DOMAINS: LazyLock<[Domain; 3]> = LazyLock::new(|| {
    [
        rumi_config::kv::domain(),
        rumi_http::domain(),
        rumi_agent::domain(),
    ]
});

#[wasm_bindgen(typescript_custom_section)]
const TYPES: &str = include_str!("types.d.ts");

/// A loaded rule set. Immutable.
#[wasm_bindgen]
pub struct Matcher {
    rules: DomainMatcher,
    actions: Vec<JsValue>,
}

#[wasm_bindgen]
impl Matcher {
    /// Load a config: an `xds.type.matcher.v3.Matcher` as protojson text.
    ///
    /// `domain` is one of `domains()`. Throws a `LoadError`.
    #[wasm_bindgen(js_name = fromConfig)]
    pub fn from_config(domain: &str, config: &str) -> Result<Matcher, JsValue> {
        let rules = domain::find(&*DOMAINS, domain)
            .and_then(|d| d.load(config))
            .map_err(|e| {
                error(
                    "LoadError",
                    &e.to_string(),
                    e.reason().as_str(),
                    e.metadata(),
                )
            })?;
        let actions = rules
            .actions()
            .iter()
            .map(|a| {
                freeze(to_js(&json!({
                    "index": a.index,
                    "name": a.name,
                    "type_url": a.type_url,
                    "config": a.config,
                })))
            })
            .collect();
        Ok(Self { rules, actions })
    }

    /// Match one context, whose shape is the domain's:
    ///
    /// - `kv`: `{name: value}`, each value a string, number or boolean.
    /// - `http`: `{headers: {name: value}}`, each value a string or an array
    ///   of strings, with `:method`, `:path`, `:authority` and `:scheme`
    ///   beside the request headers.
    /// - `agent`: `{host, event, payload: {[host]: payload}}`.
    ///
    /// Throws a `ContextError`.
    #[wasm_bindgen(js_name = match, unchecked_return_type = "ActionMatchResult")]
    pub fn match_context(
        &self,
        #[wasm_bindgen(unchecked_param_type = "object")] context: &JsValue,
    ) -> Result<JsValue, JsValue> {
        let found = read(context)
            .and_then(|c| self.rules.evaluate(c))
            .map_err(|e| context_error(&e))?;
        Ok(self.result(&found))
    }

    /// Match one context and say what each rule did. Throws a `ContextError`.
    #[wasm_bindgen(unchecked_return_type = "Trace")]
    pub fn trace(
        &self,
        #[wasm_bindgen(unchecked_param_type = "object")] context: &JsValue,
    ) -> Result<JsValue, JsValue> {
        let trace = read(context)
            .and_then(|c| self.rules.trace(c))
            .map_err(|e| context_error(&e))?;
        let steps: Array = trace
            .steps
            .iter()
            .map(|s| to_js(&json!({"rule": s.rule, "result": s.result, "detail": s.detail})))
            .collect();
        Ok(object([
            ("result", self.result(&trace.result)),
            ("steps", steps.into()),
        ]))
    }

    fn result(&self, found: &DomainMatch<'_>) -> JsValue {
        object([
            ("kind", intern(found.kind()).into()),
            (
                "action",
                found
                    .action()
                    .map_or(JsValue::NULL, |a| self.actions[a.index as usize].clone()),
            ),
            ("fallback", found.fallback().into()),
        ])
    }
}

/// The domains this build has.
#[wasm_bindgen]
#[must_use]
pub fn domains() -> Vec<String> {
    DOMAINS.iter().map(|d| d.name().to_owned()).collect()
}

/// The context as the JSON it would be sent as, so an `undefined` field is
/// absent and a `Date` is its text.
fn read(context: &JsValue) -> Result<Value, ContextError> {
    let refuse = || ContextError::new("the context has no JSON form", []);
    let text = JSON::stringify(context)
        .ok()
        .and_then(|text| text.as_string())
        .ok_or_else(refuse)?;
    serde_json::from_str(&text).map_err(|e| {
        ContextError::new(
            format!("the context has no JSON form: {e}"),
            [("detail", e.to_string().into())],
        )
    })
}

fn context_error(e: &ContextError) -> JsValue {
    error("ContextError", &e.to_string(), e.reason(), e.metadata())
}

fn error(
    name: &str,
    message: &str,
    reason: &str,
    metadata: &BTreeMap<&'static str, Value>,
) -> JsValue {
    let error = js_sys::Error::new(message);
    error.set_name(name);
    set(&error, "reason", &reason.into());
    set(&error, "metadata", &to_js(&json!(metadata)));
    error.into()
}

fn object<const N: usize>(fields: [(&str, JsValue); N]) -> JsValue {
    let object = Object::new();
    for (key, value) in fields {
        set(&object, intern(key), &value);
    }
    object.into()
}

/// Setting a field on an object made here cannot fail.
fn set(target: &JsValue, key: &str, value: &JsValue) {
    let _ = Reflect::set(target, &JsValue::from_str(key), value);
}

/// JSON text always parses.
fn to_js(value: &Value) -> JsValue {
    JSON::parse(&value.to_string()).unwrap_or(JsValue::NULL)
}

/// Freeze a value and all it holds: one action object goes to every caller.
fn freeze(value: JsValue) -> JsValue {
    if let Some(object) = value.dyn_ref::<Object>() {
        for inner in Object::values(object).iter() {
            freeze(inner);
        }
        Object::freeze(object);
    }
    value
}
