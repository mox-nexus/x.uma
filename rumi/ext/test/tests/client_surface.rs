//! The client surface (D-070) over `spec/tests/08_client/surface.json`.
//!
//! The file is plain JSON so that each binding reads the same cases with its
//! own language's parser and asserts them against its own `Matcher`.

use rumi_config::domain::{find, Domain, DomainMatcher};
use serde_json::{json, Value};

fn domains() -> [Domain; 3] {
    [
        rumi_config::kv::domain(),
        rumi_http::domain(),
        rumi_agent::domain(),
    ]
}

fn surface() -> Value {
    let text = include_str!("../../../../spec/tests/08_client/surface.json");
    serde_json::from_str(text).unwrap()
}

fn each<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    let found = value[key].as_array().unwrap();
    assert!(!found.is_empty() || key == "bad_contexts", "no {key}");
    found
}

fn load(domains: &[Domain], entry: &Value) -> DomainMatcher {
    find(domains, entry["domain"].as_str().unwrap())
        .unwrap()
        .load(&entry["config"].to_string())
        .unwrap_or_else(|e| panic!("{}: {e}", entry["name"]))
}

fn holds(actual: &std::collections::BTreeMap<&'static str, Value>, expected: &Value, name: &Value) {
    for (key, value) in expected.as_object().unwrap() {
        assert_eq!(actual.get(key.as_str()), Some(value), "{name}: {key}");
    }
}

#[test]
fn every_domain_has_cases() {
    let surface = surface();
    for domain in domains() {
        assert!(
            each(&surface, "loads")
                .iter()
                .any(|l| l["domain"] == domain.name()),
            "{} has no case",
            domain.name()
        );
    }
}

#[test]
fn a_match_and_its_trace_give_the_stated_result() {
    let domains = domains();
    for entry in each(&surface(), "loads") {
        let matcher = load(&domains, entry);
        for case in each(entry, "cases") {
            let context = &case["context"];
            let found = matcher.evaluate(context.clone()).unwrap();
            assert_eq!(found.to_json(), case["result"], "{context}");

            let trace = matcher.trace(context.clone()).unwrap();
            assert_eq!(trace.result, found, "{context}");
            let steps: Vec<_> = trace.steps.iter().map(|s| (s.rule, s.result)).collect();
            assert_eq!(json!(steps), case["steps"], "{context}");
        }
    }
}

#[test]
fn a_value_that_is_not_the_context_is_refused() {
    let domains = domains();
    for entry in each(&surface(), "loads") {
        let matcher = load(&domains, entry);
        for bad in each(entry, "bad_contexts") {
            let error = matcher.evaluate(bad["context"].clone()).unwrap_err();
            assert_eq!(error.reason(), "CONTEXT_INVALID");
            holds(error.metadata(), &bad["metadata"], &bad["context"]);
        }
    }
}

#[test]
fn a_config_that_does_not_load_says_why() {
    let domains = domains();
    for entry in each(&surface(), "refused") {
        let name = &entry["name"];
        let error = find(&domains, entry["domain"].as_str().unwrap())
            .and_then(|d| d.load(&entry["config"].to_string()))
            .err()
            .unwrap_or_else(|| panic!("{name} loaded"));
        assert_eq!(error.reason().as_str(), entry["reason"], "{name}: {error}");
        holds(error.metadata(), &entry["metadata"], name);
    }
}
