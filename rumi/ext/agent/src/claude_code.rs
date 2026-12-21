//! The `claude_code` host adapter.
//!
//! Follows Claude Code's hooks reference, <https://code.claude.com/docs/en/hooks>,
//! as read on 2026-12-21.

use crate::adapter::{event_in, read, Answer, HostAdapter, Outcome, PayloadError, Row};
use crate::AgentContext;
use serde_json::{json, Value};

const EVENT_FIELD: &str = "hook_event_name";
const TOOL_GATE: &str = "PreToolUse";
const PERMISSION_REQUEST: &str = "PermissionRequest";

/// Events the reference lists as refused by a top-level `decision: "block"`.
const BLOCK_EVENTS: &[&str] = &[
    "UserPromptSubmit",
    "UserPromptExpansion",
    "PostToolUse",
    "PostToolUseFailure",
    "PostToolBatch",
    "Stop",
    "SubagentStop",
    "ConfigChange",
    "PreCompact",
    "TaskCreated",
    "TaskCompleted",
    "TeammateIdle",
];

/// On these, a refusal sends Claude back to work, which it cannot do about a
/// hook that will not run; the reference declines to block on hook failure
/// there, and so does this adapter.
const STOP_FAMILY: &[&str] = &["Stop", "SubagentStop", "TaskCompleted", "TeammateIdle"];

/// Claude Code.
#[derive(Debug)]
pub struct ClaudeCode;

impl HostAdapter for ClaudeCode {
    fn name(&self) -> &'static str {
        "claude_code"
    }

    fn context(&self, payload: &[u8]) -> Result<AgentContext, PayloadError> {
        read(self.name(), EVENT_FIELD, TOOL_GATE, payload)
    }

    fn answer(&self, ctx: &AgentContext, outcome: &Outcome) -> Answer {
        let event = ctx.payload().get(EVENT_FIELD).and_then(Value::as_str);
        render(event, &Row::of(outcome))
    }

    fn failure(&self, payload: &[u8], reason: &str) -> Answer {
        render(
            event_in(payload, EVENT_FIELD).as_deref(),
            &Row::CannotEvaluate(reason),
        )
    }
}

fn render(event: Option<&str>, row: &Row<'_>) -> Answer {
    match event {
        Some(TOOL_GATE) => match *row {
            Row::Allow(reason) => Answer::json(permission("allow", reason)),
            Row::Deny(reason) => Answer::json(permission("deny", reason)),
            Row::Ask(reason) => Answer::json(permission("ask", reason)),
            Row::NoMatch => Answer::silent(),
            Row::CannotEvaluate(reason) => exit_2(reason),
        },
        // Exit 2 is not read as a decision on this event.
        Some(PERMISSION_REQUEST) => match *row {
            Row::Allow(_) => Answer::json(permission_request(&json!({"behavior": "allow"}))),
            Row::Deny(reason) | Row::CannotEvaluate(reason) => Answer::json(permission_request(
                &json!({"behavior": "deny", "message": reason}),
            )),
            // The person is already being asked.
            Row::Ask(_) | Row::NoMatch => Answer::silent(),
        },
        Some(event) if BLOCK_EVENTS.contains(&event) => match *row {
            Row::Allow(_) | Row::NoMatch => Answer::silent(),
            // No one can be asked here, so ask refuses. The JSON spelling and
            // not exit 2: on the stop family an exit 2 whose stderr holds "No
            // such file" is read as a missing script, and a reason can quote
            // a path.
            Row::CannotEvaluate(reason) if STOP_FAMILY.contains(&event) => {
                Answer::silent().with_stderr(reason).exit(1)
            }
            Row::Deny(reason) | Row::Ask(reason) | Row::CannotEvaluate(reason) => {
                Answer::json(block(reason))
            }
        },
        // An event with no documented JSON refusal, one this build has never
        // heard of, or a payload too broken to name its event.
        _ => match *row {
            Row::Allow(_) | Row::NoMatch => Answer::silent(),
            Row::Deny(reason) | Row::Ask(reason) | Row::CannotEvaluate(reason) => exit_2(reason),
        },
    }
}

fn permission(decision: &str, reason: &str) -> Value {
    let mut output = json!({"hookEventName": TOOL_GATE, "permissionDecision": decision});
    if !reason.is_empty() {
        output["permissionDecisionReason"] = reason.into();
    }
    json!({ "hookSpecificOutput": output })
}

fn permission_request(decision: &Value) -> Value {
    json!({"hookSpecificOutput": {"hookEventName": PERMISSION_REQUEST, "decision": decision}})
}

fn block(reason: &str) -> Value {
    json!({"decision": "block", "reason": reason})
}

fn exit_2(reason: &str) -> Answer {
    Answer::silent().with_stderr(reason).exit(2)
}
