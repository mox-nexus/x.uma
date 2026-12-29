//! The built `xuma` command: what it prints and how it exits.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::{json, Value};

struct Ran {
    code: i32,
    stdout: String,
    stderr: String,
}

impl Ran {
    fn json(&self) -> Value {
        serde_json::from_str(&self.stdout)
            .unwrap_or_else(|e| panic!("stdout is one JSON value: {e}: {:?}", self.stdout))
    }
}

fn xuma(args: &[&str], stdin: &str) -> Ran {
    let mut child = Command::new(env!("CARGO_BIN_EXE_xuma"))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // The command may exit without reading stdin, which closes the pipe.
    let _ = child.stdin.take().unwrap().write_all(stdin.as_bytes());
    let output = child.wait_with_output().unwrap();
    Ran {
        code: output.status.code().expect("exits, and is not killed"),
        stdout: String::from_utf8(output.stdout).unwrap(),
        stderr: String::from_utf8(output.stderr).unwrap(),
    }
}

/// A config in a file of its own, since tests run at once.
fn config(text: &str) -> String {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let name = format!("{}-{n}.yaml", std::process::id());
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    std::fs::write(&path, text).unwrap();
    path.to_str().unwrap().to_owned()
}

fn surface() -> Value {
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../spec/tests/08_client/surface.json");
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// The cases both bindings run, through the command.
#[test]
fn it_loads_matches_and_refuses_as_the_bindings_do() {
    let surface = surface();
    for load in surface["loads"].as_array().unwrap() {
        let config = config(&load["config"].to_string());
        let args = [
            "match",
            &config,
            "--domain",
            load["domain"].as_str().unwrap(),
        ];
        for case in load["cases"].as_array().unwrap() {
            let got = xuma(&args, &case["context"].to_string());
            assert_eq!(got.json(), case["result"], "{}", load["name"]);
            let is_action = case["result"]["kind"] == "action";
            assert_eq!(got.code, i32::from(!is_action), "{}", load["name"]);
        }
        for context in load["bad_contexts"].as_array().unwrap() {
            let got = xuma(&args, &context.to_string());
            assert_eq!((got.code, got.stdout.as_str()), (2, ""), "{context}");
            assert!(got.stderr.contains("CONTEXT_INVALID"), "{context}");
        }
    }
    for refused in surface["refused"].as_array().unwrap() {
        let config = config(&refused["config"].to_string());
        let domain = refused["domain"].as_str().unwrap();
        let got = xuma(&["match", &config, "--domain", domain], "{}");
        assert_eq!((got.code, got.stdout.as_str()), (2, ""));
        let reason = refused["reason"].as_str().unwrap();
        assert!(got.stderr.contains(reason), "{reason}: {}", got.stderr);
    }
}

const KV: &str = r#"
matcherList:
  matchers:
    - predicate:
        singlePredicate:
          input:
            name: role
            typedConfig: { "@type": type.googleapis.com/xuma.core.v1.MapInput, key: role }
          valueMatch: { exact: admin }
      onMatch:
        action:
          name: let-in
          typedConfig: { "@type": type.googleapis.com/xuma.core.v1.NamedAction, name: allow }
"#;

#[test]
fn a_trace_goes_to_stderr_and_changes_nothing_else() {
    let config = config(KV);
    let plain = xuma(&["match", &config], r#"{"role": "admin"}"#);
    let traced = xuma(&["match", &config, "--trace"], r#"{"role": "admin"}"#);
    assert_eq!((plain.code, &plain.stdout), (0, &traced.stdout));
    assert_eq!(traced.code, 0);
    assert!(plain.stderr.is_empty());
    assert!(
        traced.stderr.contains("rule 0: matched"),
        "{}",
        traced.stderr
    );
    assert!(traced.stderr.contains("admin"), "it says what was read");
}

#[test]
fn what_cannot_be_evaluated_exits_two_and_prints_no_result() {
    let good = config(KV);
    let mixed = config(&KV.replace(
        "core.v1.NamedAction, name: allow",
        "agent.v1.Decision, verdict: VERDICT_ALLOW",
    ));
    let shared = config(r#"{"matcherList": {"matchers": []}}"#);
    let twice = config(&format!("{KV}{KV}"));
    for (args, stdin, says) in [
        (vec!["match", &good], "not json", "CONTEXT_INVALID"),
        (vec!["match", &good], "[]", "CONTEXT_INVALID"),
        (vec!["match", &mixed], "{}", "one domain"),
        (
            vec!["match", &good, "--domain", "http"],
            "{}",
            "UNKNOWN_TYPE_URL",
        ),
        (
            vec!["match", &good, "--domain", "grpc"],
            "{}",
            "UNKNOWN_DOMAIN",
        ),
        (vec!["match", &shared], "{}", "--domain"),
        (vec!["match", "/no/such/file"], "{}", "could not read"),
        (
            vec!["match", env!("CARGO_TARGET_TMPDIR")],
            "{}",
            "not a file",
        ),
        (vec!["check", &twice], "", "duplicate key"),
        (vec!["match", &good, "--stdin"], "{}", "--stdin"),
        (vec!["match"], "{}", "required"),
        (vec!["check", &mixed], "", "one domain"),
        (vec!["run"], "", "unknown command"),
        (vec!["schema"], "", "one domain"),
        (vec!["schema", "kv"], "", "no short form"),
        (vec![], "", "Usage"),
    ] {
        let got = xuma(&args, stdin);
        assert_eq!(got.code, 2, "{args:?}");
        assert!(got.stdout.is_empty(), "{args:?}: {}", got.stdout);
        assert!(got.stderr.contains(says), "{args:?}: {}", got.stderr);
    }
}

#[test]
fn check_says_what_a_config_reads() {
    let got = xuma(&["check", &config(KV)], "");
    assert_eq!(got.code, 0, "{}", got.stderr);
    for says in [
        "domain:    kv",
        "xuma.core.v1.MapInput",
        "actions:   1",
        "fallback:  none",
    ] {
        assert!(got.stdout.contains(says), "{says}: {}", got.stdout);
    }
}

/// Metadata is the author's own text, whatever its keys look like.
#[test]
fn a_type_named_in_metadata_does_not_choose_the_domain() {
    let config = config(&KV.replace(
        "name: allow }",
        "name: allow, metadata: { \"@type\": x/xuma.http.v1.PathInput } }",
    ));
    let got = xuma(&["check", &config], "");
    assert!(got.stdout.contains("domain:    kv"), "{}", got.stderr);
}

/// Antigravity takes "no match" as permission, and rules for another agent
/// host never match.
#[test]
fn a_hook_refuses_rules_for_another_agent_host() {
    let rules = config(
        "domain: agent\nhost: claude_code\nevent: tool_call\n\
         rules: [ { name: r, when: { payload: { tool_name: Bash } }, deny: no shell } ]",
    );
    let own = xuma(&["hook", "claude_code", &rules], &claude_code("ls"));
    assert_eq!(
        own.json()["hookSpecificOutput"]["permissionDecisionReason"],
        "no shell"
    );
    let other = xuma(&["hook", "antigravity", &rules], &antigravity("ls"));
    assert_eq!(other.code, 0);
    assert_eq!(other.json()["decision"], "deny");
}

#[test]
fn schema_prints_the_short_form_of_a_domain() {
    let got = xuma(&["schema", "http"], "");
    assert_eq!(got.code, 0, "{}", got.stderr);
    assert_eq!(got.json()["properties"]["domain"]["const"], "http");
}

/// A default inside one rule does not answer a context that matches no rule.
#[test]
fn check_reports_only_a_fallback_that_answers_everything() {
    let action = json!({"action": {"name": "a", "typedConfig": {
        "@type": "type.googleapis.com/xuma.core.v1.NamedAction", "name": "a"}}});
    let list = |on_match: &Value| {
        json!({"matcherList": {"matchers": [{
            "predicate": {"singlePredicate": {
                "input": {"name": "k", "typedConfig": {
                    "@type": "type.googleapis.com/xuma.core.v1.MapInput", "key": "k"}},
                "valueMatch": {"exact": "v"}}},
            "onMatch": on_match}]}})
    };
    let mut nested = list(&action);
    nested["onNoMatch"] = action.clone();
    let outer = list(&json!({"matcher": nested}));
    let got = xuma(&["check", &config(&outer.to_string())], "");
    assert!(got.stdout.contains("fallback:  none"), "{}", got.stdout);

    let form = "domain: http\nrules: [ { name: r, when: { path: /a }, action: x } ]\n\
                otherwise: { action: y }";
    let got = xuma(&["check", &config(form)], "");
    assert!(got.stdout.contains("fallback:  yes"), "{}", got.stdout);
}

#[test]
fn info_lists_every_domain_or_the_one_named() {
    let all = xuma(&["info"], "").stdout;
    for says in ["kv\n", "http\n", "agent\n", "claude_code", "antigravity"] {
        assert!(all.contains(says), "{says}: {all}");
    }
    let http = xuma(&["info", "http"], "").stdout;
    assert!(http.contains("xuma.http.v1.PathInput") && !http.contains("FieldInput"));
    assert_eq!(xuma(&["info", "grpc"], "").code, 2);
}

/// A force push is denied on both agent hosts, each read by its own fields.
fn gate() -> String {
    let deny = |path: Value| {
        json!({
            "predicate": {"singlePredicate": {
                "input": {"name": "command", "typedConfig": {
                    "@type": "type.googleapis.com/xuma.agent.v1.FieldInput", "path": path}},
                "valueMatch": {"contains": "push --force"}}},
            "onMatch": {"action": {"name": "no-force", "typedConfig": {
                "@type": "type.googleapis.com/xuma.agent.v1.Decision",
                "verdict": "VERDICT_DENY", "reason": "no force"}}}
        })
    };
    config(
        &json!({"matcherList": {"matchers": [
            deny(json!(["payload", "claude_code", "tool_input", "command"])),
            deny(json!(["payload", "antigravity", "toolCall", "args", "CommandLine"])),
        ]}})
        .to_string(),
    )
}

fn claude_code(command: &str) -> String {
    json!({"hook_event_name": "PreToolUse", "tool_name": "Bash",
           "tool_input": {"command": command}})
    .to_string()
}

fn antigravity(command: &str) -> String {
    json!({"hookEventName": "PreToolUse",
           "toolCall": {"name": "run_command", "args": {"CommandLine": command}}})
    .to_string()
}

#[test]
fn a_hook_answers_in_the_agent_hosts_own_words() {
    let gate = gate();
    let force = "git push --force";

    let denied = xuma(&["hook", "claude_code", &gate], &claude_code(force));
    assert_eq!(denied.code, 0);
    assert_eq!(
        denied.json(),
        json!({"hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            "permissionDecision": "deny",
            "permissionDecisionReason": "no force"}})
    );
    let silent = xuma(&["hook", "claude_code", &gate], &claude_code("ls"));
    assert_eq!((silent.code, silent.stdout.as_str()), (0, ""));

    let denied = xuma(&["hook", "antigravity", &gate], &antigravity(force));
    assert_eq!(denied.code, 0);
    assert_eq!(
        denied.json(),
        json!({"decision": "deny", "reason": "no force"})
    );
    let silent = xuma(&["hook", "antigravity", &gate], &antigravity("ls"));
    assert_eq!((silent.code, silent.json()), (0, json!({})));
}

/// Claude Code lets a call through on any failing exit but 2; Antigravity on
/// any failing exit at all.
#[test]
fn a_hook_that_cannot_evaluate_refuses_on_both() {
    let gate = gate();
    let broken = config("matcherList: { matchers: [ { nonsense: 1 } ] }");
    let kv = config(KV);
    let twice = config(&format!("{KV}{KV}"));
    for (args, payload_is_readable) in [
        (vec![broken.as_str()], true),
        (vec![kv.as_str()], true),
        (vec![twice.as_str()], true),
        (vec!["/no/such/file"], true),
        (vec![], true),
        (vec![gate.as_str(), "extra"], true),
        (vec![gate.as_str(), "--nonsense"], true),
        (vec![gate.as_str()], false),
    ] {
        let payload = |good: String| {
            if payload_is_readable {
                good
            } else {
                "not json".into()
            }
        };

        let cc = xuma(
            &[&["hook", "claude_code"], &args[..]].concat(),
            &payload(claude_code("ls")),
        );
        assert_eq!((cc.code, cc.stdout.as_str()), (2, ""), "{args:?}");
        assert!(!cc.stderr.is_empty(), "{args:?} says why");

        let agy = xuma(
            &[&["hook", "antigravity"], &args[..]].concat(),
            &payload(antigravity("ls")),
        );
        assert_eq!(agy.code, 0, "{args:?}");
        assert_eq!(agy.json()["decision"], "deny", "{args:?}");
    }
}

#[test]
fn an_agent_host_is_named_and_never_guessed() {
    for args in [&["hook"][..], &["hook", "claude"], &["hook", &gate()]] {
        let got = xuma(args, &claude_code("ls"));
        assert_eq!((got.code, got.stdout.as_str()), (2, ""), "{args:?}");
        assert!(got.stderr.contains("claude_code or antigravity"));
    }
}

/// Every config the skill shows loads, so an agent that copies one is not
/// misled.
#[test]
fn the_configs_in_the_skill_load() {
    let skill = xuma(&["skill"], "").stdout;
    let configs: Vec<_> = skill
        .split("```yaml\n")
        .skip(1)
        .map(|block| block.split("```").next().unwrap())
        .collect();
    assert_eq!(configs.len(), 3);
    for text in configs {
        let got = xuma(&["check", &config(text)], "");
        assert_eq!(got.code, 0, "{}\n{text}", got.stderr);
    }
}
