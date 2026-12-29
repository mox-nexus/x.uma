//! The client surface (D-070) over `spec/tests/08_client/surface.json`.
//!
//! The file is plain JSON so that each binding reads the same cases with its
//! own language's parser and asserts them against its own `Matcher`.

use serde_json::{json, Value};
use xuma_config::domain::{find, Domain, DomainMatcher};

fn domains() -> [Domain; 3] {
    [
        xuma_config::kv::domain(),
        xuma_http::domain(),
        xuma_agent::domain(),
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

/// What a schema cannot say about a form, by fixture. Everything else the
/// compiler refuses, an editor with the schema marks.
const ONLY_LOADING_REFUSES: [&str; 13] = [
    "form_with_a_repeated_name",
    "form_with_a_backspace_for_a_word_boundary",
    "form_with_a_block_scalars_newline",
    "form_repeating_the_agent_host",
    "form_reading_an_object",
    "form_reading_one_item_of_a_list",
    "form_http_with_a_lower_case_method",
    "form_http_with_a_query_in_the_path",
    "form_http_with_a_relative_path",
    "form_http_with_the_host_header",
    "form_http_with_an_upper_case_header",
    "form_http_with_a_bad_header_name",
    "form_in_a_domain_with_none",
];

#[test]
fn the_schema_agrees_with_the_compiler() {
    let domains = domains();
    let surface = surface();
    let valid = |entry: &Value| {
        let domain = find(&domains, entry["domain"].as_str().unwrap()).unwrap();
        let schema = domain.form_schema()?;
        let (mut schemas, mut compiler) = (boon::Schemas::new(), boon::Compiler::new());
        compiler.add_resource("form.json", schema).unwrap();
        let schema = compiler.compile("form.json", &mut schemas).unwrap();
        Some(schemas.validate(&entry["config"], schema).is_ok())
    };
    let mut loaded = 0;
    for entry in each(&surface, "loads") {
        if entry["config"].get("domain").is_some() {
            assert_eq!(valid(entry), Some(true), "{}", entry["name"]);
            loaded += 1;
        }
    }
    assert!(loaded >= 2);
    for entry in each(&surface, "refused") {
        let name = entry["name"].as_str().unwrap();
        if name.starts_with("form_") {
            let marked = valid(entry) == Some(false);
            assert_ne!(marked, ONLY_LOADING_REFUSES.contains(&name), "{name}");
        }
    }
}
