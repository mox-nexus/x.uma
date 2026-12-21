//! The key-value matcher exposed to TypeScript via wasm-bindgen.
//!
//! Compiles a protojson document over `xuma.core.v1.MapInput` and evaluates
//! key-value contexts: the domain the conformance suite runs in.

use std::sync::OnceLock;

use rumi_config::kv::KvContext;
use rumi_core::prelude::*;
use wasm_bindgen::prelude::*;

use rumi_config::index::ActionIndex;

use crate::matcher::Actions;

/// An opaque compiled key-value matcher.
///
/// Created via `KvMatcher.fromConfig()`, immutable after construction.
/// Evaluates key-value contexts against compiled matcher trees.
#[wasm_bindgen]
pub struct KvMatcher {
    inner: Matcher<KvContext, ActionIndex>,
    actions: Actions,
}

#[wasm_bindgen]
impl KvMatcher {
    /// Load a matcher from a canonical protojson config string.
    ///
    /// protojson is the format all x.uma implementations use — protobuf's own
    /// JSON mapping of `xds.type.matcher.v3.Matcher`. See DECISIONS.md D-026.
    ///
    /// # Supported input type URLs
    ///
    /// - `xuma.core.v1.MapInput` — string lookup by key (`{"key": "..."}`)
    #[wasm_bindgen(js_name = "fromConfig")]
    pub fn from_config(json_config: &str) -> Result<KvMatcher, JsValue> {
        let config = crate::protojson::load(json_config).map_err(|e| JsValue::from_str(&e))?;

        let loaded = crate::protojson::load_indexed(registry(), config)
            .map_err(|e| JsValue::from_str(&e.to_string()))?;
        let (inner, actions) = Actions::split(loaded);

        Ok(Self { inner, actions })
    }

    /// Evaluate a key-value context against compiled matcher rules.
    ///
    /// Accepts a plain `Record<string, string>` object:
    /// ```js
    /// matcher.evaluate({ role: "admin", org: "acme" })
    /// ```
    ///
    /// Returns the action string if the context matched, or `undefined`.
    #[wasm_bindgen(unchecked_return_type = "string | undefined")]
    pub fn evaluate(&self, context: JsValue) -> Result<JsValue, JsValue> {
        let ctx = build_context_from_js(&context)?;
        Ok(self.actions.action(self.inner.evaluate(&ctx).into_action()))
    }

    /// The decision as an object: `{ matched, action, index, fallback, undecided }`.
    pub fn decide(&self, context: JsValue) -> Result<JsValue, JsValue> {
        let ctx = build_context_from_js(&context)?;
        Ok(self.actions.decide(self.inner.evaluate(&ctx)))
    }

    /// Every action this matcher can return, in index order.
    #[must_use]
    pub fn actions(&self) -> Vec<String> {
        self.actions.names()
    }

    /// The metadata carried by the action at `index`.
    #[wasm_bindgen(js_name = "actionMetadata")]
    pub fn action_metadata(&self, index: u32) -> Result<JsValue, JsValue> {
        self.actions.metadata(index)
    }

    /// Trace evaluation for debugging.
    pub fn trace(&self, context: JsValue) -> Result<JsValue, JsValue> {
        let ctx = build_context_from_js(&context)?;
        let trace = self.inner.evaluate_with_trace(&ctx);
        self.actions.trace(&trace)
    }

    #[cfg(feature = "fixtures")]
    /// Load and run conformance fixtures from a YAML string.
    ///
    /// Returns an array of `{ fixture, caseName, passed, detail }` objects.
    ///
    /// Runs `spec/tests/07_protojson/` — canonical protojson, through the same
    /// reader the engine uses, so a passing suite is a claim about this
    /// binding's door and not about a second parser.
    #[wasm_bindgen(js_name = "runFixtures")]
    pub fn run_fixtures(yaml_content: &str) -> Result<JsValue, JsValue> {
        let results: Vec<FixtureResultSerde> = crate::fixtures::run_protojson(
            yaml_content,
            rumi_test::implementations::Implementation::Typescript,
        )
        .map_err(|e| JsValue::from_str(&e))?
        .into_iter()
        .map(|(fixture, case_name, passed, detail)| FixtureResultSerde {
            fixture,
            case_name,
            passed,
            detail,
        })
        .collect();
        serde_wasm_bindgen::to_value(&results).map_err(|e| JsValue::from_str(&e.to_string()))
    }
}

/// The registry every `KvMatcher` loads through. Built on first use; every
/// call after that returns the same instance.
pub(crate) fn registry() -> &'static rumi_core::Registry<KvContext> {
    static REGISTRY: OnceLock<rumi_core::Registry<KvContext>> = OnceLock::new();
    REGISTRY.get_or_init(|| rumi_config::kv::register(rumi_core::RegistryBuilder::new()).build())
}

/// Build a `KvContext` from a JS plain object (Record<string, string>).
fn build_context_from_js(val: &JsValue) -> Result<KvContext, JsValue> {
    let entries = js_sys::Object::entries(&js_sys::Object::from(val.clone()));
    let mut ctx = KvContext::new();
    for entry in entries.iter() {
        let pair = js_sys::Array::from(&entry);
        let key = pair
            .get(0)
            .as_string()
            .ok_or_else(|| JsValue::from_str("context key must be a string"))?;
        let value = pair
            .get(1)
            .as_string()
            .ok_or_else(|| JsValue::from_str("context value must be a string"))?;
        ctx = ctx.with(key, value);
    }
    Ok(ctx)
}

/// Fixture result for serde-wasm-bindgen serialization.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg(feature = "fixtures")]
struct FixtureResultSerde {
    fixture: String,
    case_name: String,
    passed: bool,
    detail: String,
}
