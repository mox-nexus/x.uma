//! rumi-agent: the agent matching domain (D-075).
//!
//! One context, [`AgentContext`]: one event of an agent host, as
//! `{host, event, payload}`. Rules read it with `xuma.agent.v1.FieldInput`
//! and answer with `xuma.agent.v1.Decision`. A [`HostAdapter`] turns an agent
//! host's payload into the context and a result into that agent host's
//! answer; this crate holds two, `claude_code` and `antigravity`.
//!
//! ```
//! use rumi_agent::{host_adapter, load, Outcome};
//!
//! let rules = load(r#"{"matcherList": {"matchers": [{
//!   "predicate": {"singlePredicate": {
//!     "input": {"name": "tool", "typedConfig": {
//!       "@type": "type.googleapis.com/xuma.agent.v1.FieldInput",
//!       "path": ["payload", "claude_code", "tool_name"]}},
//!     "valueMatch": {"exact": "Bash"}}},
//!   "onMatch": {"action": {"name": "no-shell", "typedConfig": {
//!     "@type": "type.googleapis.com/xuma.agent.v1.Decision",
//!     "verdict": "VERDICT_DENY", "reason": "no shell here"}}}}]}}"#).unwrap();
//!
//! let claude_code = host_adapter("claude_code").unwrap();
//! let payload = br#"{"hook_event_name": "PreToolUse", "tool_name": "Bash"}"#;
//! let context = claude_code.context(payload).unwrap();
//! let outcome = Outcome::new(rules.evaluate(&context), || unreachable!());
//! let answer = claude_code.answer(&context, &outcome);
//!
//! assert_eq!(answer.exit_code, 0);
//! assert_eq!(
//!     answer.stdout.unwrap()["hookSpecificOutput"]["permissionDecision"],
//!     "deny"
//! );
//! ```

mod adapter;
mod antigravity;
mod claude_code;
mod context;
mod decision;
mod input;

pub use adapter::{host_adapter, Answer, HostAdapter, Outcome, PayloadError, HOSTS};
pub use antigravity::Antigravity;
pub use claude_code::ClaudeCode;
pub use context::{AgentContext, ContextError, PORTABLE_EVENTS, TOOL_CALL};
pub use decision::{Decision, Verdict};
pub use input::{FieldInput, FieldType, MAX_PATH_SEGMENTS};

use rumi_config::any_resolver::AnyResolverBuilder;
use rumi_config::domain::Domain;
use rumi_config::xuma;
use rumi_core::{ActionRegistry, ActionRegistryBuilder, Matcher, MatcherError, RegistryBuilder};

const FIELD_INPUT: &str = "xuma.agent.v1.FieldInput";
const DECISION: &str = "xuma.agent.v1.Decision";

/// Register the core matchers and `xuma.agent.v1.FieldInput`.
#[must_use]
pub fn register(builder: RegistryBuilder<AgentContext>) -> RegistryBuilder<AgentContext> {
    rumi_core::register_core_matchers(builder).input::<FieldInput>(FIELD_INPUT)
}

/// The actions the domain loads: `xuma.agent.v1.Decision` and no other.
#[must_use]
pub fn actions() -> ActionRegistry<Decision> {
    ActionRegistryBuilder::new()
        .action::<decision::DecisionFactory>(DECISION)
        .build()
}

/// Register the domain's config types, so a document can name them.
#[must_use]
pub fn register_types(builder: AnyResolverBuilder) -> AnyResolverBuilder {
    builder
        .register::<xuma::agent::v1::FieldInput>(FIELD_INPUT)
        .register::<xuma::agent::v1::Decision>(DECISION)
        .register::<xuma::core::v1::BoolMatcher>("xuma.core.v1.BoolMatcher")
        .register::<xuma::core::v1::Int64Matcher>("xuma.core.v1.Int64Matcher")
}

/// The `agent` domain. Its context is `{host, event, payload}`, the shape
/// [`AgentContext::from_value`] reads.
#[must_use]
pub fn domain() -> Domain {
    Domain::new(
        "agent",
        register(RegistryBuilder::new()).build(),
        actions(),
        register_types(AnyResolverBuilder::new()).build(),
        |context| Ok(AgentContext::from_value(context)?),
    )
}

/// Load a rule set from an `xds.type.matcher.v3.Matcher` in protojson.
///
/// # Errors
///
/// [`MatcherError`] if the document is not a valid matcher, names a type
/// this domain does not load, or exceeds a load-time budget.
pub fn load(document: &str) -> Result<Matcher<AgentContext, Decision>, MatcherError> {
    let resolver = register_types(AnyResolverBuilder::new()).build();
    let proto = rumi_config::protojson::parse_matcher_str(&resolver, document)?;
    let registry = register(RegistryBuilder::new()).build();
    rumi_config::convert::load_proto_matcher(&registry, &actions(), &resolver, &proto)
}

/// The crate README's Rust blocks, compiled and run as doctests.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
pub struct ReadmeDoctests;
