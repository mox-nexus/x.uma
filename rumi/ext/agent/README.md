# rumi-agent

The agent matching domain for [rumi](https://crates.io/crates/rumi-core): rules
about what an agent may do, written once and answered in the words of the
agent program that asked.

An **agent host** is the agent program whose event is being decided. This crate
holds a host adapter for two: `claude_code` and `antigravity`. Both gate a tool
call with a JSON payload in and a JSON answer out, and they agree on little
else, so the domain carries each payload as sent, under the agent host's name:

```json
{
  "host": "antigravity",
  "event": "tool_call",
  "payload": { "antigravity": { "hookEventName": "PreToolUse", "toolCall": { "name": "run_command" } } }
}
```

`event` is a portable event name, or absent. One event is portable:
`tool_call`, the gate before a tool runs. Tool names and arguments are the
agent host's own, so a rule about shell commands is written once per agent
host.

Rules are an xDS `Matcher` in protojson. `xuma.agent.v1.FieldInput` reads one
value of the context by path, and `xuma.agent.v1.Decision` is the answer:

```rust
use rumi_agent::{host_adapter, load, Outcome};

let rules = load(r#"{"matcherList": {"matchers": [{
  "predicate": {"singlePredicate": {
    "input": {"name": "tool", "typedConfig": {
      "@type": "type.googleapis.com/xuma.agent.v1.FieldInput",
      "path": ["payload", "antigravity", "toolCall", "name"]}},
    "valueMatch": {"exact": "run_command"}}},
  "onMatch": {"action": {"name": "no-shell", "typedConfig": {
    "@type": "type.googleapis.com/xuma.agent.v1.Decision",
    "verdict": "VERDICT_DENY", "reason": "no shell here"}}}}]}}"#).unwrap();

let antigravity = host_adapter("antigravity").unwrap();
let payload = br#"{"hookEventName": "PreToolUse", "toolCall": {"name": "run_command"}}"#;

let context = antigravity.context(payload).unwrap();
let outcome = Outcome::new(rules.evaluate(&context), || "a required input was absent".into());
let answer = antigravity.answer(&context, &outcome);

assert_eq!(answer.exit_code, 0);
assert_eq!(
    answer.stdout.unwrap(),
    serde_json::json!({"decision": "deny", "reason": "no shell here"})
);
```

## What the verdicts mean

| Verdict | Meaning |
|---|---|
| `VERDICT_ALLOW` | Proceed, explicitly. |
| `VERDICT_DENY` | Refuse what the event is about: the tool call on `tool_call`. |
| `VERDICT_ASK` | A person must approve. Where the event cannot ask one, the adapter refuses. |

No match is not an allow: it means the rule set has no opinion, and the agent
host's normal flow continues. An undecided result, which a `required` input
that is absent produces, is refused wherever the event can be refused.

## What no adapter can change

- **Antigravity fails open on a broken hook.** A user or workspace hook that
  crashes, times out or exits non-zero lets the tool call through. Only
  organisation-required hooks fail closed. The adapter therefore always exits 0
  and answers a failure of its own with a well-formed deny.
- **Antigravity has no "no opinion".** An answer without a decision defaults to
  allow there.
- **Claude Code ignores a refusal on many events.** On `PostToolUse` the tool
  has already run; `SessionStart` and `Notification` cannot be blocked.

The adapter names are stable. Their bytes follow each agent host's documented
contract as read on the date in the adapter's module, and change when the
agent host does.
