//! `xuma.agent.v1.CelInput`: the whole context, as CEL variables.

use crate::AgentContext;
use serde_json::{json, Value};
use xuma_cel::CelVariables;
use xuma_core::{DataInput, DataInputFactory, MatcherError, MatchingData, UnitConfig};

/// Hands `host`, `event` and `payload` to a `CelMatcher`.
#[derive(Debug, Clone, Copy)]
pub struct CelInput;

impl DataInput<AgentContext> for CelInput {
    fn get(&self, context: &AgentContext) -> Option<MatchingData> {
        let variables = CelVariables::new([
            ("host", &Value::from(context.host())),
            ("event", &Value::from(context.event())),
            ("payload", &json!({ context.host(): context.payload() })),
        ]);
        Some(variables.undecided_on_error().into())
    }

    fn data_type(&self) -> &'static str {
        xuma_cel::DATA_TYPE
    }
}

impl DataInputFactory<AgentContext> for CelInput {
    type Config = UnitConfig;

    fn from_config(_: UnitConfig) -> Result<Box<dyn DataInput<AgentContext>>, MatcherError> {
        Ok(Box::new(Self))
    }
}
