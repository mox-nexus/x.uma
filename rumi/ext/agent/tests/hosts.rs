//! Every row of each host adapter's answer table, and the rule set that
//! serves both agent hosts.
//!
//! The two payload files are the `PreToolUse` input examples of each agent
//! host's hook documentation, as published.

use rumi_config::domain::{Answer, HostAdapter};
use serde_json::{json, Value};

const CLAUDE_CODE: &[u8] = include_bytes!("payloads/claude_code_pre_tool_use.json");
const ANTIGRAVITY: &[u8] = include_bytes!("payloads/antigravity_pre_tool_use.json");

const REASON: &str = "no";

/// What an adapter says when a `required` value was absent.
const UNDECIDED: &str =
    "the rules could not decide: a value they need is missing, or an expression failed";

fn host_adapter(name: &str) -> &'static dyn HostAdapter {
    let agent = rumi_agent::domain();
    let host = agent.hosts().iter().find(|h| h.name() == name);
    *host.unwrap()
}

/// The answer to `payload` under `rules`, as a hook command gives it.
fn hook(host: &str, rules: &str, payload: &[u8]) -> Answer {
    let rules = rumi_agent::domain().load(rules).unwrap();
    let adapter = host_adapter(host);
    let context = adapter.context(payload).unwrap();
    adapter.answer(payload, Ok(rules.evaluate(context).unwrap()))
}

/// Rules that end every event in this verdict.
fn always(verdict: &str, reason: &str) -> String {
    json!({
        "matcherList": {"matchers": []},
        "onNoMatch": {"action": {"name": "always", "typedConfig": {
            "@type": "type.googleapis.com/xuma.agent.v1.Decision",
            "verdict": verdict,
            "reason": reason,
        }}},
    })
    .to_string()
}

/// Rules that read a `required` value no payload here has.
fn undecided(host: &str) -> String {
    json!({"matcherList": {"matchers": [{
        "predicate": {"singlePredicate": {
            "input": {"name": "x", "typedConfig": {
                "@type": "type.googleapis.com/xuma.agent.v1.FieldInput",
                "path": ["payload", host, "no such field"],
                "required": true,
            }},
            "valueMatch": {"exact": "x"},
        }},
        "onMatch": {"action": {"name": "x", "typedConfig": {
            "@type": "type.googleapis.com/xuma.agent.v1.Decision",
            "verdict": "VERDICT_ALLOW",
        }}},
    }]}})
    .to_string()
}

/// The answers for one event: allow, deny, ask, no match, undecided, and
/// could not evaluate.
fn answers(host: &str, event_field: &str, event: &str) -> Vec<Answer> {
    let payload = json!({ event_field: event }).to_string();
    let payload = payload.as_bytes();
    let rules = [
        always("VERDICT_ALLOW", REASON),
        always("VERDICT_DENY", REASON),
        always("VERDICT_ASK", REASON),
        r#"{"matcherList": {"matchers": []}}"#.to_owned(),
        undecided(host),
    ];
    let mut answers: Vec<_> = rules.iter().map(|r| hook(host, r, payload)).collect();
    answers.push(host_adapter(host).answer(payload, Err(REASON)));
    answers
}

/// `answer` with the undecided reason where the table says `REASON`.
fn saying_undecided(answer: Answer) -> Answer {
    let stdout = answer.stdout.map(|v| {
        let quoted = |s: &str| format!("\"{s}\"");
        serde_json::from_str(&v.to_string().replace(&quoted(REASON), &quoted(UNDECIDED))).unwrap()
    });
    let stderr = answer.stderr.map(|_| UNDECIDED.to_owned());
    Answer {
        stdout,
        stderr,
        ..answer
    }
}

fn out(stdout: Value) -> Answer {
    Answer {
        stdout: Some(stdout),
        stderr: None,
        exit_code: 0,
    }
}

fn silent() -> Answer {
    Answer {
        stdout: None,
        stderr: None,
        exit_code: 0,
    }
}

fn stderr(exit_code: u8) -> Answer {
    Answer {
        stdout: None,
        stderr: Some(REASON.into()),
        exit_code,
    }
}

fn check(host: &str, event_field: &str, event: &str, expected: [Answer; 6]) {
    let labels = ["allow", "deny", "ask", "no_match", "undecided", "failure"];
    for ((got, want), label) in answers(host, event_field, event)
        .into_iter()
        .zip(expected)
        .zip(labels)
    {
        let want = if label == "undecided" {
            saying_undecided(want)
        } else {
            want
        };
        assert_eq!(got, want, "{host} {event} {label}");
    }
}

#[test]
fn claude_code_answers_each_row_of_its_table() {
    let cc = |event, expected| check("claude_code", "hook_event_name", event, expected);
    let permission = |decision: &str| {
        out(json!({"hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            "permissionDecision": decision,
            "permissionDecisionReason": REASON,
        }}))
    };
    let request = |decision: Value| {
        out(json!({"hookSpecificOutput": {
            "hookEventName": "PermissionRequest",
            "decision": decision,
        }}))
    };
    let block = || out(json!({"decision": "block", "reason": REASON}));
    let deny_request = || request(json!({"behavior": "deny", "message": REASON}));

    cc(
        "PreToolUse",
        [
            permission("allow"),
            permission("deny"),
            permission("ask"),
            silent(),
            permission("deny"),
            stderr(2),
        ],
    );
    cc(
        "PermissionRequest",
        [
            request(json!({"behavior": "allow"})),
            deny_request(),
            silent(),
            silent(),
            deny_request(),
            deny_request(),
        ],
    );
    for event in [
        "UserPromptSubmit",
        "UserPromptExpansion",
        "PostToolUse",
        "PostToolUseFailure",
        "PostToolBatch",
        "ConfigChange",
        "PreCompact",
        "TaskCreated",
    ] {
        cc(
            event,
            [silent(), block(), block(), silent(), block(), block()],
        );
    }
    for event in ["Stop", "SubagentStop", "TaskCompleted", "TeammateIdle"] {
        cc(
            event,
            [silent(), block(), block(), silent(), block(), stderr(1)],
        );
    }
    for event in ["SessionStart", "AnEventThisBuildHasNeverHeardOf"] {
        cc(
            event,
            [
                silent(),
                stderr(2),
                stderr(2),
                silent(),
                stderr(2),
                stderr(2),
            ],
        );
    }
}

#[test]
fn antigravity_answers_each_row_of_its_table() {
    let agy = |event, expected| check("antigravity", "hookEventName", event, expected);
    let deny = || out(json!({"decision": "deny", "reason": REASON}));
    let go_on = || out(json!({"decision": "continue", "reason": REASON}));
    let stop = || out(json!({"decision": "stop"}));
    let terminate = || {
        out(json!({
            "injectSteps": [{"errorMessage": {"userMessage": REASON}}],
            "terminationBehavior": "terminate",
        }))
    };
    let nothing = || out(json!({}));
    let no_lever = || Answer {
        stderr: Some(REASON.into()),
        ..nothing()
    };

    agy(
        "PreToolUse",
        [
            out(json!({"decision": "allow"})),
            deny(),
            out(json!({"decision": "ask", "reason": REASON})),
            nothing(),
            deny(),
            deny(),
        ],
    );
    agy(
        "Stop",
        [
            stop(),
            go_on(),
            go_on(),
            stop(),
            go_on(),
            Answer {
                stderr: Some(REASON.into()),
                ..stop()
            },
        ],
    );
    agy(
        "PreInvocation",
        [
            nothing(),
            terminate(),
            terminate(),
            nothing(),
            terminate(),
            terminate(),
        ],
    );
    for event in ["PostToolUse", "AnEventThisBuildHasNeverHeardOf"] {
        agy(
            event,
            [
                nothing(),
                no_lever(),
                no_lever(),
                nothing(),
                no_lever(),
                no_lever(),
            ],
        );
    }
}

/// Antigravity lets a call through on any non-zero exit and on stdout it
/// cannot parse, so no row may produce either.
#[test]
fn antigravity_always_exits_zero_with_one_json_object() {
    let adapter = host_adapter("antigravity");
    for event in ["PreToolUse", "Stop", "PreInvocation", "PostToolUse", "New"] {
        for answer in answers("antigravity", "hookEventName", event) {
            assert_eq!(answer.exit_code, 0, "{event}");
            assert!(answer.stdout.is_some_and(|v| v.is_object()), "{event}");
        }
    }
    for broken in [&b""[..], b"not json", b"[]", b"{\"hookEventName\": 7}"] {
        assert_eq!(
            adapter.answer(broken, Err(REASON)),
            out(json!({"decision": "deny", "reason": REASON})),
            "a payload that cannot name its event may be a tool call"
        );
    }
}

#[test]
fn claude_code_blocks_when_the_payload_cannot_name_its_event() {
    let adapter = host_adapter("claude_code");
    for broken in [&b""[..], b"not json", b"{}"] {
        assert_eq!(adapter.answer(broken, Err(REASON)), stderr(2));
    }
}

#[test]
fn an_allow_without_a_reason_sends_none_to_claude_code() {
    assert_eq!(
        hook("claude_code", &always("VERDICT_ALLOW", ""), CLAUDE_CODE),
        out(json!({"hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            "permissionDecision": "allow",
        }}))
    );
}

#[test]
fn a_payload_of_the_other_agent_host_is_refused() {
    let claude_code = host_adapter("claude_code");
    let antigravity = host_adapter("antigravity");
    assert!(claude_code.context(ANTIGRAVITY).is_err());
    assert!(antigravity.context(CLAUDE_CODE).is_err());
    assert!(claude_code.context(b"[]").is_err());
    assert!(claude_code.context(b"").is_err());
}

#[test]
fn the_domain_names_its_agent_hosts() {
    let names: Vec<_> = rumi_agent::domain()
        .hosts()
        .iter()
        .map(|h| h.name())
        .collect();
    assert_eq!(names, ["claude_code", "antigravity"]);
}

/// One rule set, a tree keyed on `host`, serving both: `npm test` asks on
/// either, each read through its own agent host's field names.
const RULES: &str = r#"{
  "matcherTree": {
    "input": {"name": "host", "typedConfig": {
      "@type": "type.googleapis.com/xuma.agent.v1.FieldInput", "path": ["host"]}},
    "exactMatchMap": {"map": {
      "claude_code": {"matcher": {"matcherList": {"matchers": [{
        "predicate": {"singlePredicate": {
          "input": {"name": "command", "typedConfig": {
            "@type": "type.googleapis.com/xuma.agent.v1.FieldInput",
            "path": ["payload", "claude_code", "tool_input", "command"], "required": true}},
          "valueMatch": {"prefix": "npm "}}},
        "onMatch": {"action": {"name": "cc-npm", "typedConfig": {
          "@type": "type.googleapis.com/xuma.agent.v1.Decision",
          "verdict": "VERDICT_ASK", "reason": "npm runs scripts"}}}}]}}},
      "antigravity": {"matcher": {"matcherList": {"matchers": [{
        "predicate": {"singlePredicate": {
          "input": {"name": "command", "typedConfig": {
            "@type": "type.googleapis.com/xuma.agent.v1.FieldInput",
            "path": ["payload", "antigravity", "toolCall", "args", "CommandLine"],
            "required": true}},
          "valueMatch": {"prefix": "npm "}}},
        "onMatch": {"action": {"name": "agy-npm", "typedConfig": {
          "@type": "type.googleapis.com/xuma.agent.v1.Decision",
          "verdict": "VERDICT_ASK", "reason": "npm runs scripts"}}}}]}}}
    }}
  }
}"#;

fn run(host: &str, payload: &[u8]) -> Answer {
    hook(host, RULES, payload)
}

#[test]
fn one_rule_set_answers_both_agent_hosts_in_their_own_words() {
    assert_eq!(
        run("claude_code", CLAUDE_CODE),
        out(json!({"hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            "permissionDecision": "ask",
            "permissionDecisionReason": "npm runs scripts",
        }}))
    );
    assert_eq!(
        run("antigravity", ANTIGRAVITY),
        out(json!({"decision": "ask", "reason": "npm runs scripts"}))
    );
}

/// The `required` command is absent on a tool call that carries none, so the
/// result is undecided and both adapters refuse.
#[test]
fn a_required_field_that_is_absent_is_refused_on_both() {
    let cc = run(
        "claude_code",
        br#"{"hook_event_name": "PreToolUse", "tool_name": "Read", "tool_input": {}}"#,
    );
    assert_eq!(
        cc.stdout.unwrap()["hookSpecificOutput"]["permissionDecision"],
        "deny"
    );
    let agy = run(
        "antigravity",
        br#"{"hookEventName": "PreToolUse", "toolCall": {"name": "view_file", "args": {}}}"#,
    );
    assert_eq!(agy.stdout.unwrap()["decision"], "deny");
}
