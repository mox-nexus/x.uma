//! The domain's context: `{host, event, payload}`.

use serde_json::Value;
use std::fmt;

/// The gate before a tool runs: `PreToolUse` on Claude Code and on Antigravity.
pub const TOOL_CALL: &str = "tool_call";

/// The portable event names this build knows. The set grows in minor releases.
pub const PORTABLE_EVENTS: &[&str] = &[TOOL_CALL];

/// One event of an agent host.
#[derive(Debug, Clone, PartialEq)]
pub struct AgentContext {
    host: String,
    event: Option<String>,
    payload: Value,
}

impl AgentContext {
    /// A context for `host`, whose payload as sent is `payload`.
    ///
    /// # Errors
    ///
    /// [`ContextError`] if `host` is empty, `event` is not one of
    /// [`PORTABLE_EVENTS`], or `payload` is not a JSON object.
    pub fn new(
        host: impl Into<String>,
        event: Option<&str>,
        payload: Value,
    ) -> Result<Self, ContextError> {
        let host = host.into();
        if host.is_empty() {
            return Err(ContextError::Host);
        }
        if let Some(event) = event {
            if !PORTABLE_EVENTS.contains(&event) {
                return Err(ContextError::Event {
                    event: event.to_owned(),
                });
            }
        }
        if !payload.is_object() {
            return Err(ContextError::Payload);
        }
        Ok(Self {
            host,
            event: event.map(str::to_owned),
            payload,
        })
    }

    /// Read a context written as `{"host", "event", "payload": {<host>: {...}}}`.
    ///
    /// # Errors
    ///
    /// [`ContextError`] on any other shape, a key this build does not know
    /// included.
    pub fn from_value(context: Value) -> Result<Self, ContextError> {
        let Value::Object(mut fields) = context else {
            return Err(ContextError::NotAnObject);
        };
        let Some(Value::String(host)) = fields.remove("host") else {
            return Err(ContextError::Host);
        };
        let event = match fields.remove("event") {
            None | Some(Value::Null) => None,
            Some(Value::String(event)) => Some(event),
            Some(other) => {
                return Err(ContextError::Event {
                    event: other.to_string(),
                })
            }
        };
        let payload = match fields.remove("payload") {
            Some(Value::Object(mut by_host)) if by_host.len() == 1 => {
                by_host.remove(&host).ok_or(ContextError::Payload)?
            }
            _ => return Err(ContextError::Payload),
        };
        if let Some(key) = fields.keys().next() {
            return Err(ContextError::UnknownKey { key: key.clone() });
        }
        Self::new(host, event.as_deref(), payload)
    }

    /// The agent host that produced the payload.
    #[must_use]
    pub fn host(&self) -> &str {
        &self.host
    }

    /// The portable event, if the agent host's event has one.
    #[must_use]
    pub fn event(&self) -> Option<&str> {
        self.event.as_deref()
    }

    /// The agent host's payload as sent.
    #[must_use]
    pub fn payload(&self) -> &Value {
        &self.payload
    }
}

/// Why a value is not an [`AgentContext`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ContextError {
    /// The context is not a JSON object.
    NotAnObject,
    /// `host` is missing, empty or not a string.
    Host,
    /// `event` is not a portable event name this build knows.
    Event {
        /// The value given.
        event: String,
    },
    /// `payload` is not an object holding one key, equal to `host`, whose
    /// value is an object.
    Payload,
    /// The context holds a key other than `host`, `event` and `payload`.
    UnknownKey {
        /// The key.
        key: String,
    },
}

impl fmt::Display for ContextError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotAnObject => write!(f, "the context is not a JSON object"),
            Self::Host => write!(f, "\"host\" must be a non-empty string"),
            Self::Event { event } => write!(
                f,
                "\"event\" is {event}, which is not a portable event; this build knows {PORTABLE_EVENTS:?}"
            ),
            Self::Payload => write!(
                f,
                "\"payload\" must be an object with one key, equal to \"host\", holding the agent host's payload object"
            ),
            Self::UnknownKey { key } => write!(
                f,
                "unknown key \"{key}\"; a context holds \"host\", \"event\" and \"payload\""
            ),
        }
    }
}

impl std::error::Error for ContextError {}

impl From<ContextError> for rumi_config::domain::ContextError {
    fn from(error: ContextError) -> Self {
        let message = error.to_string();
        match error {
            ContextError::Event { event } => Self::new(message, [("event", event.into())]),
            ContextError::UnknownKey { key } => Self::new(message, [("key", key.into())]),
            ContextError::NotAnObject | ContextError::Host | ContextError::Payload => {
                Self::new(message, [])
            }
        }
    }
}
