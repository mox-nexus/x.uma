//! The `antigravity` host adapter.
//!
//! Follows Antigravity's lifecycle-hook contract (`docs/hooks.md` of its
//! built-in `agy-customizations` skill) as read on 2026-12-21.
//!
//! The exit code is always 0 and stdout always holds one JSON object: a user
//! or workspace hook that exits non-zero, or prints what does not parse,
//! fails open there. Only a well-formed deny on stdout blocks a tool call.

use crate::adapter::{json as answer, telling, Host, Row};
use serde_json::json;
use xuma_config::domain::Answer;

pub(crate) const NAME: &str = "antigravity";

const EVENT_FIELD: &str = "hookEventName";
const TOOL_GATE: &str = "PreToolUse";

pub(crate) static ANTIGRAVITY: Host = Host {
    name: NAME,
    event_field: EVENT_FIELD,
    tool_gate: TOOL_GATE,
    render,
};

fn render(event: Option<&str>, row: &Row<'_>) -> Answer {
    match event {
        // A payload too broken to name its event may still be a tool call,
        // and a deny is the only answer that refuses one.
        Some(TOOL_GATE) | None => match *row {
            Row::Allow(_) => answer(json!({"decision": "allow"})),
            Row::Deny(reason) | Row::CannotEvaluate(reason) => {
                answer(json!({"decision": "deny", "reason": reason}))
            }
            Row::Ask(reason) => answer(json!({"decision": "ask", "reason": reason})),
            // Antigravity has no spelling for "no opinion": an absent
            // decision defaults to allow. Whether that skips its own approval
            // of the call is open (D-075).
            Row::NoMatch => answer(json!({})),
        },
        Some("Stop") => match *row {
            Row::Allow(_) | Row::NoMatch => answer(json!({"decision": "stop"})),
            // No one can be asked here, so ask refuses.
            Row::Deny(reason) | Row::Ask(reason) => {
                answer(json!({"decision": "continue", "reason": reason}))
            }
            // Not turned into a forced continuation: the agent cannot repair
            // a hook that will not run.
            Row::CannotEvaluate(reason) => telling(reason, answer(json!({"decision": "stop"}))),
        },
        Some("PreInvocation") => match *row {
            Row::Allow(_) | Row::NoMatch => answer(json!({})),
            Row::Deny(reason) | Row::Ask(reason) | Row::CannotEvaluate(reason) => answer(json!({
                "injectSteps": [{"errorMessage": {"userMessage": reason}}],
                "terminationBehavior": "terminate",
            })),
        },
        // Nothing here can be refused, and an unknown key would make the
        // whole output invalid.
        Some(_) => match *row {
            Row::Allow(_) | Row::NoMatch => answer(json!({})),
            Row::Deny(reason) | Row::Ask(reason) | Row::CannotEvaluate(reason) => {
                telling(reason, answer(json!({})))
            }
        },
    }
}
