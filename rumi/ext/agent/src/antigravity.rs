//! The `antigravity` host adapter.
//!
//! Follows Antigravity's lifecycle-hook contract (`docs/hooks.md` of its
//! built-in `agy-customizations` skill) as read on 2026-12-21.
//!
//! The exit code is always 0 and stdout always holds one JSON object: a user
//! or workspace hook that exits non-zero, or prints what does not parse,
//! fails open there. Only a well-formed deny on stdout blocks a tool call.

use crate::adapter::{event_in, read, Answer, HostAdapter, Outcome, PayloadError, Row};
use crate::AgentContext;
use serde_json::{json, Value};

const EVENT_FIELD: &str = "hookEventName";
const TOOL_GATE: &str = "PreToolUse";

/// Antigravity.
#[derive(Debug)]
pub struct Antigravity;

impl HostAdapter for Antigravity {
    fn name(&self) -> &'static str {
        "antigravity"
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
        // A payload too broken to name its event may still be a tool call,
        // and a deny is the only answer that refuses one.
        Some(TOOL_GATE) | None => match *row {
            Row::Allow(_) => Answer::json(json!({"decision": "allow"})),
            Row::Deny(reason) | Row::CannotEvaluate(reason) => {
                Answer::json(json!({"decision": "deny", "reason": reason}))
            }
            Row::Ask(reason) => Answer::json(json!({"decision": "ask", "reason": reason})),
            // Antigravity has no spelling for "no opinion": an absent
            // decision defaults to allow. Whether that skips its own approval
            // of the call is open (D-075).
            Row::NoMatch => Answer::json(json!({})),
        },
        Some("Stop") => match *row {
            Row::Allow(_) | Row::NoMatch => Answer::json(json!({"decision": "stop"})),
            // No one can be asked here, so ask refuses.
            Row::Deny(reason) | Row::Ask(reason) => {
                Answer::json(json!({"decision": "continue", "reason": reason}))
            }
            // Not turned into a forced continuation: the agent cannot repair
            // a hook that will not run.
            Row::CannotEvaluate(reason) => {
                Answer::json(json!({"decision": "stop"})).with_stderr(reason)
            }
        },
        Some("PreInvocation") => match *row {
            Row::Allow(_) | Row::NoMatch => Answer::json(json!({})),
            Row::Deny(reason) | Row::Ask(reason) | Row::CannotEvaluate(reason) => {
                Answer::json(json!({
                    "injectSteps": [{"errorMessage": {"userMessage": reason}}],
                    "terminationBehavior": "terminate",
                }))
            }
        },
        // Nothing here can be refused, and an unknown key would make the
        // whole output invalid.
        Some(_) => match *row {
            Row::Allow(_) | Row::NoMatch => Answer::json(json!({})),
            Row::Deny(reason) | Row::Ask(reason) | Row::CannotEvaluate(reason) => {
                Answer::json(json!({})).with_stderr(reason)
            }
        },
    }
}
