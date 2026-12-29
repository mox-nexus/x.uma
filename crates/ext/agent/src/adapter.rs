//! What the host adapters share: reading a payload into the domain's context,
//! and the rows of an answer table (D-075 item 6).
//!
//! The adapter names freeze. Their bytes do not: each follows its agent
//! host's documented contract as read on the date its module states.

use serde_json::{json, Value};
use xuma_config::domain::{Answer, ContextError, DomainMatch, HostAdapter};

/// One agent host: where its payload names the event, and its answer table.
pub(crate) struct Host {
    pub(crate) name: &'static str,
    pub(crate) event_field: &'static str,
    /// The event that is the portable `tool_call`.
    pub(crate) tool_gate: &'static str,
    pub(crate) render: fn(Option<&str>, &Row<'_>) -> Answer,
}

impl HostAdapter for Host {
    fn name(&self) -> &'static str {
        self.name
    }

    fn context(&self, payload: &[u8]) -> Result<Value, ContextError> {
        let payload: Value = serde_json::from_slice(payload).map_err(|e| {
            ContextError::new(
                format!("the payload is not JSON: {e}"),
                [("detail", e.to_string().into())],
            )
        })?;
        let (host, field) = (self.name, self.event_field);
        let Some(event) = payload.get(field).and_then(Value::as_str) else {
            return Err(ContextError::new(
                format!("the payload is not a {host} payload: it has no string \"{field}\""),
                [("host", host.into()), ("field", field.into())],
            ));
        };
        let portable = (event == self.tool_gate).then_some(crate::TOOL_CALL);
        Ok(json!({"host": host, "event": portable, "payload": {host: payload}}))
    }

    fn answer(&self, payload: &[u8], found: Result<DomainMatch<'_>, &str>) -> Answer {
        let payload: Option<Value> = serde_json::from_slice(payload).ok();
        let event = payload
            .as_ref()
            .and_then(|p| p.get(self.event_field)?.as_str());
        (self.render)(event, &Row::of(found))
    }
}

/// What an answer table is keyed on, beside the event.
pub(crate) enum Row<'a> {
    Allow(&'a str),
    Deny(&'a str),
    Ask(&'a str),
    NoMatch,
    CannotEvaluate(&'a str),
}

impl<'a> Row<'a> {
    /// Anything that is not a known answer is a deny.
    fn of(found: Result<DomainMatch<'a>, &'a str>) -> Self {
        match found {
            Err(reason) => Self::CannotEvaluate(reason),
            Ok(DomainMatch::NoMatch) => Self::NoMatch,
            Ok(DomainMatch::Action { action, .. }) => {
                let field = |name| action.config.get(name).and_then(Value::as_str);
                let reason = field("reason").unwrap_or_default();
                match field("verdict") {
                    Some("VERDICT_ALLOW") => Self::Allow(reason),
                    Some("VERDICT_ASK") => Self::Ask(reason),
                    _ => Self::Deny(reason),
                }
            }
            Ok(_) => Self::Deny(
                "the rules could not decide: a value they need is missing, or an expression failed",
            ),
        }
    }
}

pub(crate) fn silent() -> Answer {
    Answer {
        stdout: None,
        stderr: None,
        exit_code: 0,
    }
}

pub(crate) fn json(stdout: Value) -> Answer {
    Answer {
        stdout: Some(stdout),
        ..silent()
    }
}

/// `answer`, with a reason for the person on stderr.
pub(crate) fn telling(reason: &str, answer: Answer) -> Answer {
    Answer {
        stderr: Some(reason.to_owned()),
        ..answer
    }
}

pub(crate) fn exit(exit_code: u8, reason: &str) -> Answer {
    Answer {
        stderr: Some(reason.to_owned()),
        exit_code,
        ..silent()
    }
}
