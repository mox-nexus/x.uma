//! The values an expression reads.

use cel::objects::{Key, Map};
use cel::Value;
use rumi_core::{CustomMatchData, MatchingData};
use std::{any::Any, collections::HashMap, sync::Arc};

/// The `data_type` of an input that produces [`CelVariables`].
pub const DATA_TYPE: &str = "cel";

/// The variables of one evaluation.
#[derive(Debug, Clone)]
pub struct CelVariables {
    pub(crate) variables: Vec<(String, Value)>,
    pub(crate) undecided_on_error: bool,
}

impl CelVariables {
    /// Variables by name. An integer is a CEL `int`, or a `uint` past
    /// `i64::MAX`.
    pub fn new<'a>(variables: impl IntoIterator<Item = (&'a str, &'a serde_json::Value)>) -> Self {
        Self {
            variables: variables
                .into_iter()
                .map(|(name, value)| (name.to_owned(), to_cel(value)))
                .collect(),
            undecided_on_error: false,
        }
    }

    /// Leave the match undecided when the expression gives no true or false.
    ///
    /// The xDS spec reads that as no match, and so does this crate unless a
    /// domain says otherwise. Where a rule refuses something, no match lets it
    /// through.
    #[must_use]
    pub fn undecided_on_error(mut self) -> Self {
        self.undecided_on_error = true;
        self
    }
}

impl CustomMatchData for CelVariables {
    fn custom_type_name(&self) -> &'static str {
        DATA_TYPE
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

impl From<CelVariables> for MatchingData {
    fn from(variables: CelVariables) -> Self {
        Self::Custom(Arc::new(variables))
    }
}

/// By hand because `cel::to_value` makes every non-negative integer a `uint`,
/// and CEL has no `uint + int`.
fn to_cel(value: &serde_json::Value) -> Value {
    use serde_json::Value as Json;
    match value {
        Json::Null => Value::Null,
        Json::Bool(b) => Value::Bool(*b),
        Json::Number(n) => match (n.as_i64(), n.as_u64()) {
            (Some(i), _) => Value::Int(i),
            (_, Some(u)) => Value::UInt(u),
            _ => Value::Float(n.as_f64().unwrap_or(f64::NAN)),
        },
        Json::String(s) => Value::String(Arc::new(s.clone())),
        Json::Array(items) => Value::List(Arc::new(items.iter().map(to_cel).collect())),
        Json::Object(fields) => Value::Map(Map {
            map: Arc::new(
                fields
                    .iter()
                    .map(|(key, value)| (Key::from(key.as_str()), to_cel(value)))
                    .collect::<HashMap<_, _>>(),
            ),
        }),
    }
}
