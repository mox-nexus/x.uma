//! The context, the path input and what the domain refuses at load.

use rumi_agent::{load, AgentContext, ContextError, FieldInput, FieldType, MAX_PATH_SEGMENTS};
use rumi_core::{DataInput, MatchingData};
use serde_json::json;

fn ctx() -> AgentContext {
    AgentContext::from_value(json!({
        "host": "claude_code",
        "event": "tool_call",
        "payload": {"claude_code": {
            "tool_name": "Bash",
            "tool_input": {"command": "ls", "timeout": 120_000, "run_in_background": false},
            "edits": [{"path": "a.rs"}, {"path": "b.rs"}],
            "nothing": null,
            "ratio": 0.5
        }}
    }))
    .unwrap()
}

fn read(path: &[&str], field_type: FieldType) -> Option<MatchingData> {
    FieldInput::new(path.iter().copied(), field_type)
        .unwrap()
        .get(&ctx())
}

fn string(s: &str) -> MatchingData {
    MatchingData::String(s.into())
}

#[test]
fn a_path_reads_the_portable_keys_and_the_agent_hosts_payload() {
    use FieldType::{Bool, Int, String};
    let p = |rest: &[&'static str]| [&["payload", "claude_code"], rest].concat();

    assert_eq!(read(&["host"], String), Some(string("claude_code")));
    assert_eq!(read(&["event"], String), Some(string("tool_call")));
    assert_eq!(read(&p(&["tool_name"]), String), Some(string("Bash")));
    assert_eq!(
        read(&p(&["tool_input", "command"]), String),
        Some(string("ls"))
    );
    assert_eq!(
        read(&p(&["edits", "1", "path"]), String),
        Some(string("b.rs"))
    );
    assert_eq!(
        read(&p(&["tool_input", "timeout"]), Int),
        Some(MatchingData::Int(120_000))
    );
    assert_eq!(
        read(&p(&["tool_input", "run_in_background"]), Bool),
        Some(MatchingData::Bool(false))
    );
}

#[test]
fn what_is_not_there_or_not_of_the_type_is_absent() {
    use FieldType::{Bool, Int, String};
    let p = |rest: &[&'static str]| [&["payload", "claude_code"], rest].concat();

    for (path, field_type) in [
        (p(&["missing"]), String),
        (p(&["nothing"]), String),
        (p(&["tool_input"]), String),
        (p(&["edits"]), String),
        (p(&["edits", "2", "path"]), String),
        (p(&["edits", "first", "path"]), String),
        (p(&["tool_name", "deeper"]), String),
        // Nothing is turned into text, or into a number.
        (p(&["tool_input", "timeout"]), String),
        (p(&["tool_input", "run_in_background"]), String),
        (p(&["tool_name"]), Int),
        (p(&["ratio"]), Int),
        (p(&["tool_name"]), Bool),
        // Another agent host's field, whatever this payload holds.
        (vec!["payload", "antigravity", "tool_name"], String),
    ] {
        assert_eq!(read(&path, field_type), None, "{path:?} as {field_type:?}");
    }
}

#[test]
fn an_event_with_no_portable_name_has_no_event() {
    let ctx = AgentContext::new("claude_code", None, json!({"hook_event_name": "Stop"})).unwrap();
    let event = FieldInput::new(["event"], FieldType::String).unwrap();
    assert_eq!(event.get(&ctx), None);
}

#[test]
fn a_path_that_cannot_read_a_value_is_refused() {
    let too_long = vec!["payload"; MAX_PATH_SEGMENTS + 1];
    for path in [
        &[][..],
        &["tool_name"],
        &["Host"],
        &["host", "name"],
        &["event", "name"],
        &["payload"],
        &["payload", "claude_code"],
        &["payload", "", "tool_name"],
        &["payload", "claude_code", "*"],
        &too_long,
    ] {
        assert!(
            FieldInput::new(path.iter().copied(), FieldType::String).is_err(),
            "{path:?}"
        );
    }
    assert!(FieldInput::new(["host"], FieldType::Int).is_err());
    assert!(FieldInput::new(["event"], FieldType::Bool).is_err());
}

#[test]
fn one_path_read_as_two_types_is_two_inputs() {
    let path = ["payload", "claude_code", "x"];
    let as_string = FieldInput::new(path, FieldType::String).unwrap();
    let as_int = FieldInput::new(path, FieldType::Int).unwrap();
    assert_ne!(as_string.identity(), as_int.identity());
    // A segment may hold any character, so the identity cannot join on one.
    let joined = FieldInput::new(["payload", "h", "a/b"], FieldType::String).unwrap();
    let split = FieldInput::new(["payload", "h", "a", "b"], FieldType::String).unwrap();
    assert_ne!(joined.identity(), split.identity());
}

#[test]
fn any_other_shape_of_context_is_refused() {
    let payload = || json!({"claude_code": {}});
    for (context, expected) in [
        (json!([]), ContextError::NotAnObject),
        (json!({"payload": payload()}), ContextError::Host),
        (json!({"host": "", "payload": {"": {}}}), ContextError::Host),
        (json!({"host": 1, "payload": payload()}), ContextError::Host),
        (json!({"host": "claude_code"}), ContextError::Payload),
        (
            json!({"host": "claude_code", "payload": {"antigravity": {}}}),
            ContextError::Payload,
        ),
        (
            json!({"host": "claude_code", "payload": {"claude_code": {}, "antigravity": {}}}),
            ContextError::Payload,
        ),
        (
            json!({"host": "claude_code", "payload": {"claude_code": "text"}}),
            ContextError::Payload,
        ),
        (
            json!({"host": "claude_code", "event": "PreToolUse", "payload": payload()}),
            ContextError::Event {
                event: "PreToolUse".into(),
            },
        ),
        (
            json!({"host": "claude_code", "payload": payload(), "tool": "Bash"}),
            ContextError::UnknownKey { key: "tool".into() },
        ),
    ] {
        assert_eq!(
            AgentContext::from_value(context.clone()),
            Err(expected),
            "{context}"
        );
    }
}

#[test]
fn an_agent_host_this_build_has_never_heard_of_is_a_context() {
    let ctx = AgentContext::from_value(json!({
        "host": "some_new_agent",
        "payload": {"some_new_agent": {"tool": "shell"}}
    }))
    .unwrap();
    let tool = FieldInput::new(["payload", "some_new_agent", "tool"], FieldType::String).unwrap();
    assert_eq!(tool.get(&ctx), Some(string("shell")));
}

fn rule(input: &serde_json::Value, action: &serde_json::Value) -> String {
    json!({"matcherList": {"matchers": [{
        "predicate": {"singlePredicate": {
            "input": {"name": "i", "typedConfig": input},
            "valueMatch": {"exact": "x"}}},
        "onMatch": {"action": {"name": "a", "typedConfig": action}}
    }]}})
    .to_string()
}

fn field(path: &serde_json::Value) -> serde_json::Value {
    json!({"@type": "type.googleapis.com/xuma.agent.v1.FieldInput", "path": path})
}

fn decision(verdict: &str, reason: &str) -> serde_json::Value {
    json!({"@type": "type.googleapis.com/xuma.agent.v1.Decision",
           "verdict": verdict, "reason": reason})
}

/// The config path encodes a `Decision` to binary and back (D-033). A verdict
/// written as a name or as its number arrives as the same verdict, and one the
/// schema does not hold never arrives.
#[test]
fn a_verdict_survives_the_config_path() {
    use rumi_agent::Verdict::{Allow, Ask, Deny};
    let verdict_of = |verdict: serde_json::Value| {
        let action = json!({"@type": "type.googleapis.com/xuma.agent.v1.Decision",
                            "verdict": verdict, "reason": "r"});
        let ctx = AgentContext::new("x", None, json!({})).unwrap();
        load(&rule(&field(&json!(["host"])), &action))
            .map(|rules| rules.evaluate(&ctx).into_action().map(|d| d.verdict()))
    };
    for (name, number, verdict) in [
        ("VERDICT_ALLOW", 1, Allow),
        ("VERDICT_DENY", 2, Deny),
        ("VERDICT_ASK", 3, Ask),
    ] {
        assert_eq!(verdict_of(json!(name)).unwrap(), Some(verdict));
        assert_eq!(verdict_of(json!(number)).unwrap(), Some(verdict));
    }
    for refused in [
        json!("VERDICT_UNSPECIFIED"),
        json!(0),
        json!(4),
        json!("deny"),
    ] {
        assert!(verdict_of(refused.clone()).is_err(), "{refused} loaded");
    }
}

#[test]
fn the_domain_refuses_at_load_what_would_fail_open_at_match() {
    let host = field(&json!(["host"]));
    let deny = decision("VERDICT_DENY", "no");
    load(&rule(&host, &deny)).unwrap();
    load(&rule(&host, &decision("VERDICT_ALLOW", ""))).unwrap();

    let named = json!({"@type": "type.googleapis.com/xuma.core.v1.NamedAction", "name": "deny"});
    let typo = json!({"@type": "type.googleapis.com/xuma.agent.v1.FieldInput",
                      "path": ["host"], "requierd": true});
    let int_matched_as_text = json!({"@type": "type.googleapis.com/xuma.agent.v1.FieldInput",
                      "path": ["payload", "h", "n"], "type": "int"});
    for (what, document) in [
        (
            "a path outside the context",
            rule(&field(&json!(["tool_name"])), &deny),
        ),
        ("an empty path", rule(&field(&json!([])), &deny)),
        ("an unknown field", rule(&typo, &deny)),
        (
            "a string matcher on an int",
            rule(&int_matched_as_text, &deny),
        ),
        (
            "no verdict",
            rule(&host, &decision("VERDICT_UNSPECIFIED", "no")),
        ),
        (
            "an unknown verdict",
            rule(&host, &decision("VERDICT_DEFER", "no")),
        ),
        (
            "a deny without a reason",
            rule(&host, &decision("VERDICT_DENY", "")),
        ),
        (
            "an ask without a reason",
            rule(&host, &decision("VERDICT_ASK", "")),
        ),
        ("an action that is not a Decision", rule(&host, &named)),
    ] {
        assert!(load(&document).is_err(), "{what} loaded");
    }
}
