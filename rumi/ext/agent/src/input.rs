//! `xuma.agent.v1.FieldInput`: one value of the context, by path.

use crate::AgentContext;
use rumi_core::{DataInput, MatcherError, MatchingData};
use serde_json::Value;
use std::borrow::Cow;
use std::fmt;

/// The most segments a path may have.
pub const MAX_PATH_SEGMENTS: usize = 32;

/// The type a [`FieldInput`] reads its value as.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FieldType {
    /// A JSON string.
    #[default]
    String,
    /// A JSON number that is an `i64`.
    Int,
    /// A JSON boolean.
    Bool,
}

impl FieldType {
    fn from_name(name: &str) -> Result<Self, MatcherError> {
        match name {
            "" | "string" => Ok(Self::String),
            "int" => Ok(Self::Int),
            "bool" => Ok(Self::Bool),
            other => Err(invalid(format!(
                "type \"{other}\" is not one of \"string\", \"int\", \"bool\""
            ))),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::String => "string",
            Self::Int => "int",
            Self::Bool => "bool",
        }
    }

    /// A value of another type is absent: nothing is turned into text.
    fn read(self, value: &Value) -> Option<MatchingData> {
        match (self, value) {
            (Self::String, Value::String(s)) => Some(MatchingData::String(s.clone())),
            (Self::Int, Value::Number(n)) => n.as_i64().map(MatchingData::Int),
            (Self::Bool, Value::Bool(b)) => Some(MatchingData::Bool(*b)),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Target {
    Host,
    Event,
    /// `rest` is read inside the payload of `host`, and is never empty.
    Payload {
        host: String,
        rest: Vec<String>,
    },
}

/// Reads one value of an [`AgentContext`].
#[derive(Clone)]
pub struct FieldInput {
    target: Target,
    field_type: FieldType,
    identity: String,
}

/// The trace prints an input this way, so it shows the path and nothing else.
impl fmt::Debug for FieldInput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.identity)
    }
}

impl FieldInput {
    /// Read the value at `path` as `field_type`.
    ///
    /// # Errors
    ///
    /// [`MatcherError::InvalidConfig`] for a path the schema refuses: empty,
    /// over [`MAX_PATH_SEGMENTS`], holding `"*"`, not starting at `host`,
    /// `event` or `payload`, or one that can never read a value. A path that
    /// reads nothing makes its predicate always false, so a rule on it
    /// silently never fires.
    pub fn new<S: Into<String>>(
        path: impl IntoIterator<Item = S>,
        field_type: FieldType,
    ) -> Result<Self, MatcherError> {
        let path: Vec<String> = path.into_iter().map(Into::into).collect();
        if path.len() > MAX_PATH_SEGMENTS {
            return Err(invalid(format!(
                "path has {} segments; the most is {MAX_PATH_SEGMENTS}",
                path.len()
            )));
        }
        if path.iter().any(|segment| segment == "*") {
            return Err(invalid("path segment \"*\" is reserved".into()));
        }
        let (first, rest) = path
            .split_first()
            .ok_or_else(|| invalid("path is empty".into()))?;
        let target =
            match (first.as_str(), rest) {
                ("host", []) => Target::Host,
                ("event", []) => Target::Event,
                ("host" | "event", _) => {
                    return Err(invalid(format!("\"{first}\" takes no further segment")))
                }
                ("payload", [host, rest @ ..]) if !host.is_empty() && !rest.is_empty() => {
                    Target::Payload {
                        host: host.clone(),
                        rest: rest.to_vec(),
                    }
                }
                ("payload", _) => return Err(invalid(
                    "under \"payload\" a path names an agent host and then a field of its payload"
                        .into(),
                )),
                (other, _) => {
                    return Err(invalid(format!(
                "path starts at \"{other}\"; it must start at \"host\", \"event\" or \"payload\""
            )))
                }
            };
        if matches!(target, Target::Host | Target::Event) && field_type != FieldType::String {
            return Err(invalid(format!("\"{first}\" is a string")));
        }
        let identity = format!(
            "xuma.agent.v1.FieldInput/{}/{}",
            field_type.name(),
            Value::from(path)
        );
        Ok(Self {
            target,
            field_type,
            identity,
        })
    }
}

impl DataInput<AgentContext> for FieldInput {
    fn get(&self, ctx: &AgentContext) -> Option<MatchingData> {
        match &self.target {
            Target::Host => Some(MatchingData::String(ctx.host().to_owned())),
            Target::Event => ctx.event().map(|e| MatchingData::String(e.to_owned())),
            Target::Payload { host, rest } => {
                if host != ctx.host() {
                    return None;
                }
                let value = rest
                    .iter()
                    .try_fold(ctx.payload(), |value, segment| match value {
                        Value::Object(fields) => fields.get(segment),
                        Value::Array(items) => items.get(segment.parse::<usize>().ok()?),
                        _ => None,
                    })?;
                self.field_type.read(value)
            }
        }
    }

    fn data_type(&self) -> &'static str {
        self.field_type.name()
    }

    fn identity(&self) -> Option<Cow<'_, str>> {
        Some(Cow::Borrowed(&self.identity))
    }
}

// `required` is read by the registry, not here (D-069).
impl rumi_core::DataInputFactory<AgentContext> for FieldInput {
    type Config = rumi_config::xuma::agent::v1::FieldInput;

    fn from_config(config: Self::Config) -> Result<Box<dyn DataInput<AgentContext>>, MatcherError> {
        let field_type = FieldType::from_name(&config.r#type)?;
        Ok(Box::new(FieldInput::new(config.path, field_type)?))
    }
}

fn invalid(source: String) -> MatcherError {
    MatcherError::InvalidConfig { source }
}
