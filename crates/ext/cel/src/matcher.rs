//! The matcher, and its config.

use crate::{check::check, CelVariables, DATA_TYPE};
use cel::extractors::This;
use cel::{Context, Env, ExecutionError, IdedExpr, RuntimeOptions, Value};
use serde::Deserialize;
use std::{
    collections::HashMap,
    fmt,
    sync::{Arc, LazyLock},
};
use xuma_core::{
    InputMatcher, InputMatcherFactory, MatchResult, MatcherError, MatchingData, StringMatchSpec,
    MAX_DEPTH, MAX_PATTERN_LENGTH, MAX_REGEXES,
};

/// The most loop iterations one evaluation of an expression may make, nested
/// loops included. One past it is an error, like any other in the expression.
pub const MAX_ITERATIONS: u64 = 1_000;

/// One for the process: every matcher uses the same functions.
static ENV: LazyLock<Arc<Env>> = LazyLock::new(|| {
    // Optional syntax binds a value outside any loop, where `check` would not
    // see it grow.
    let mut env = Env::stdlib().with_optional_support(false);
    env.set_options(RuntimeOptions::default().with_max_iterations(MAX_ITERATIONS));
    Arc::new(env)
});

type Patterns = HashMap<String, Box<dyn InputMatcher>>;

/// xDS `CelMatcher`: matches when its expression is `true`.
///
/// Anything else, an error included, is no match, or undecided where the
/// domain asks for that
/// ([`CelVariables::undecided_on_error`]).
pub struct CelMatcher {
    expression: String,
    program: IdedExpr,
    patterns: Arc<Patterns>,
}

/// The program is a tree the size of the expression, so this shows the source.
impl fmt::Debug for CelMatcher {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "CelMatcher({:?})", self.expression)
    }
}

impl CelMatcher {
    /// Compile `expression`.
    ///
    /// # Errors
    ///
    /// [`MatcherError::InvalidConfig`] if it is empty, does not parse, or is
    /// refused for what it could cost (see the [crate docs](crate)).
    /// [`MatcherError::PatternTooLong`] and [`MatcherError::InvalidPattern`]
    /// are as for the engine's own matchers.
    pub fn new(expression: &str) -> Result<Self, MatcherError> {
        let refuse = |why: String| MatcherError::InvalidConfig {
            source: format!("CEL expression: {why}"),
        };
        if expression.trim().is_empty() {
            return Err(refuse("'celExprString' is empty".into()));
        }
        if expression.len() > MAX_PATTERN_LENGTH {
            return Err(MatcherError::PatternTooLong {
                len: expression.len(),
                max: MAX_PATTERN_LENGTH,
            });
        }
        // The parser's own limit is 96 levels, and an optimised build can need
        // more than 512 KiB of stack for those.
        let depth = u16::try_from(MAX_DEPTH).unwrap_or(u16::MAX);
        let program = ENV
            .parser()
            .max_recursion_depth(depth)
            .parse(expression)
            .map_err(|e| refuse(e.to_string()))?;
        let patterns = check(&program, &ENV).map_err(refuse)?;
        if patterns.len() > MAX_REGEXES {
            return Err(MatcherError::TooManyRegexes {
                count: patterns.len(),
                max: MAX_REGEXES,
            });
        }
        let patterns = patterns
            .into_iter()
            .map(|p| Ok((p.clone(), StringMatchSpec::Regex(p).to_input_matcher()?)))
            .collect::<Result<Patterns, MatcherError>>()?;
        Ok(Self {
            expression: expression.to_owned(),
            program,
            patterns: Arc::new(patterns),
        })
    }

    fn evaluate(&self, variables: &CelVariables) -> Option<bool> {
        let mut context = Context::with_env(Arc::clone(&ENV));
        for (name, value) in &variables.variables {
            context.add_variable_from_value(name.as_str(), value.clone());
        }
        let patterns = Arc::clone(&self.patterns);
        // Refused only if some other crate in the build turned on `cel/regex`.
        // CEL's own `matches` then answers, the same but slower.
        let _ = context.add_function(
            "matches",
            move |This(text): This<Arc<String>>, pattern: Arc<String>| {
                let regex = patterns.get(&*pattern).ok_or_else(|| {
                    ExecutionError::function_error("matches", "pattern was not compiled")
                })?;
                let text = MatchingData::String(text.to_string());
                Ok::<_, ExecutionError>(regex.matches(&text).is_match())
            },
        );
        match Value::resolve(&self.program, &context) {
            Ok(Value::Bool(matched)) => Some(matched),
            _ => None,
        }
    }
}

impl InputMatcher for CelMatcher {
    fn matches(&self, value: &MatchingData) -> MatchResult {
        let MatchingData::Custom(data) = value else {
            return MatchResult::NoMatch;
        };
        let Some(variables) = data.as_any().downcast_ref::<CelVariables>() else {
            return MatchResult::NoMatch;
        };
        match self.evaluate(variables) {
            Some(matched) => MatchResult::from(matched),
            None if variables.undecided_on_error => MatchResult::Undecided,
            None => MatchResult::NoMatch,
        }
    }

    fn supported_types(&self) -> &[&'static str] {
        &[DATA_TYPE]
    }

    fn regexes(&self) -> usize {
        self.patterns.len()
    }
}

/// `xds.type.matcher.v3.CelMatcher`.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CelMatcherConfig {
    /// The expression.
    #[serde(default)]
    pub expr_match: serde_json::Map<String, serde_json::Value>,
    /// Free text, for the reader of the config.
    #[serde(default)]
    pub description: String,
}

impl InputMatcherFactory for CelMatcher {
    type Config = CelMatcherConfig;

    fn from_config(config: Self::Config) -> Result<Box<dyn InputMatcher>, MatcherError> {
        let text = config
            .expr_match
            .get("celExprString")
            .and_then(|v| v.as_str());
        match text {
            Some(text) if config.expr_match.len() == 1 => Ok(Box::new(Self::new(text)?)),
            _ => Err(MatcherError::InvalidConfig {
                source: "CelMatcher: give 'exprMatch' as 'celExprString'; \
                         parsed and checked expressions are not read"
                    .into(),
            }),
        }
    }
}
