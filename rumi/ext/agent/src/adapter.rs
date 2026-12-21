//! The host adapter seam: payload in, answer out, and what to emit when rumi
//! cannot evaluate (D-075 item 6).
//!
//! The adapter names freeze. Their bytes do not: each follows its agent
//! host's documented contract as read on the date its module states.

use crate::{AgentContext, ContextError, Decision};
use rumi_core::ActionMatchResult;
use serde_json::Value;
use std::fmt;

/// What a host adapter renders: a result, with the words for an undecided one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// A rule matched.
    Decision(Decision),
    /// No rule matched: the rule set has no opinion.
    NoMatch,
    /// The rules could not decide. Every adapter refuses, where the event can
    /// be refused, and shows `reason`.
    Undecided {
        /// Names the input that was absent.
        reason: String,
    },
}

impl Outcome {
    /// `undecided` is used only when `result` is undecided.
    #[must_use]
    pub fn new(result: ActionMatchResult<Decision>, undecided: impl FnOnce() -> String) -> Self {
        match result {
            ActionMatchResult::Action(decision) => Self::Decision(decision),
            ActionMatchResult::NoMatch => Self::NoMatch,
            ActionMatchResult::Undecided => Self::Undecided {
                reason: undecided(),
            },
        }
    }
}

/// What a hook command writes and how it exits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    /// The one JSON object for stdout, or nothing. Both agent hosts parse
    /// stdout strictly, so nothing else may be written there.
    pub stdout: Option<Value>,
    /// Text for stderr.
    pub stderr: Option<String>,
    /// The process exit code.
    pub exit_code: u8,
}

impl Answer {
    pub(crate) fn silent() -> Self {
        Self {
            stdout: None,
            stderr: None,
            exit_code: 0,
        }
    }

    pub(crate) fn json(stdout: Value) -> Self {
        Self {
            stdout: Some(stdout),
            stderr: None,
            exit_code: 0,
        }
    }

    pub(crate) fn with_stderr(mut self, stderr: &str) -> Self {
        self.stderr = Some(stderr.to_owned());
        self
    }

    pub(crate) fn exit(mut self, exit_code: u8) -> Self {
        self.exit_code = exit_code;
        self
    }
}

/// One agent host's side of a hook.
pub trait HostAdapter: Send + Sync + fmt::Debug {
    /// The agent host's name: the value of `host` and the key under `payload`.
    fn name(&self) -> &'static str;

    /// The context for a payload as the agent host sent it.
    ///
    /// # Errors
    ///
    /// [`PayloadError`] if the bytes are not this agent host's payload.
    fn context(&self, payload: &[u8]) -> Result<AgentContext, PayloadError>;

    /// The agent host's answer for `outcome` on the event `ctx` holds.
    fn answer(&self, ctx: &AgentContext, outcome: &Outcome) -> Answer;

    /// The answer when rumi could not evaluate: the config did not load, the
    /// payload was not readable, or rumi itself failed. `payload` is whatever
    /// was read, and may be empty.
    fn failure(&self, payload: &[u8], reason: &str) -> Answer;
}

/// The names of the host adapters this build holds.
pub const HOSTS: &[&str] = &["claude_code", "antigravity"];

/// The host adapter registered under `name`. The agent host is never inferred.
#[must_use]
pub fn host_adapter(name: &str) -> Option<&'static dyn HostAdapter> {
    match name {
        "claude_code" => Some(&crate::claude_code::ClaudeCode),
        "antigravity" => Some(&crate::antigravity::Antigravity),
        _ => None,
    }
}

/// Why bytes are not an agent host's payload.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum PayloadError {
    /// Not JSON.
    NotJson {
        /// The parser's message.
        detail: String,
    },
    /// JSON, but not this agent host's payload: it lacks the field that
    /// names the event.
    NotThisHost {
        /// The adapter that read it.
        host: &'static str,
        /// The field it must hold.
        field: &'static str,
    },
    /// The payload does not make a context.
    Context(ContextError),
}

impl fmt::Display for PayloadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotJson { detail } => write!(f, "the payload is not JSON: {detail}"),
            Self::NotThisHost { host, field } => write!(
                f,
                "the payload is not a {host} payload: it has no string \"{field}\""
            ),
            Self::Context(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for PayloadError {}

/// What an adapter's table is keyed on, beside the event.
pub(crate) enum Row<'a> {
    Allow(&'a str),
    Deny(&'a str),
    Ask(&'a str),
    NoMatch,
    CannotEvaluate(&'a str),
}

impl<'a> Row<'a> {
    pub(crate) fn of(outcome: &'a Outcome) -> Self {
        use crate::Verdict;
        match outcome {
            Outcome::Decision(d) => match d.verdict() {
                Verdict::Allow => Self::Allow(d.reason()),
                Verdict::Deny => Self::Deny(d.reason()),
                Verdict::Ask => Self::Ask(d.reason()),
            },
            Outcome::NoMatch => Self::NoMatch,
            Outcome::Undecided { reason } => Self::Deny(reason),
        }
    }
}

/// Read `payload` as a JSON object holding a string under `event_field`, and
/// build the context: `tool_call` when that string is `tool_gate`.
pub(crate) fn read(
    host: &'static str,
    event_field: &'static str,
    tool_gate: &str,
    payload: &[u8],
) -> Result<AgentContext, PayloadError> {
    let payload: Value = serde_json::from_slice(payload).map_err(|e| PayloadError::NotJson {
        detail: e.to_string(),
    })?;
    let event =
        payload
            .get(event_field)
            .and_then(Value::as_str)
            .ok_or(PayloadError::NotThisHost {
                host,
                field: event_field,
            })?;
    let portable = (event == tool_gate).then_some(crate::TOOL_CALL);
    AgentContext::new(host, portable, payload).map_err(PayloadError::Context)
}

/// The agent host's own event name in whatever of the payload was readable.
pub(crate) fn event_in(payload: &[u8], event_field: &str) -> Option<String> {
    let payload: Value = serde_json::from_slice(payload).ok()?;
    Some(payload.get(event_field)?.as_str()?.to_owned())
}
