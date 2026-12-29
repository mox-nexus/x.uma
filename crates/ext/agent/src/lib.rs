//! xuma-agent: the agent matching domain (D-075).
//!
//! One context, [`AgentContext`]: one event of an agent host, as
//! `{host, event, payload}`. Rules read it with `xuma.agent.v1.FieldInput`,
//! or in one CEL expression with `xuma.agent.v1.CelInput`, and answer with `xuma.agent.v1.Decision`. A
//! [`HostAdapter`](xuma_config::domain::HostAdapter) turns an agent host's
//! payload into the context and a result into that agent host's answer; the
//! [`domain`] holds two, `claude_code` and `antigravity`.
//!
//! ```
//! let agent = xuma_agent::domain();
//!
//! let rules = agent.load(r#"{"matcherList": {"matchers": [{
//!   "predicate": {"singlePredicate": {
//!     "input": {"name": "tool", "typedConfig": {
//!       "@type": "type.googleapis.com/xuma.agent.v1.FieldInput",
//!       "path": ["payload", "claude_code", "tool_name"]}},
//!     "valueMatch": {"exact": "Bash"}}},
//!   "onMatch": {"action": {"name": "no-shell", "typedConfig": {
//!     "@type": "type.googleapis.com/xuma.agent.v1.Decision",
//!     "verdict": "VERDICT_DENY", "reason": "no shell here"}}}}]}}"#).unwrap();
//!
//! let claude_code = agent.hosts().iter().find(|h| h.name() == "claude_code").unwrap();
//! let payload = br#"{"hook_event_name": "PreToolUse", "tool_name": "Bash"}"#;
//! let context = claude_code.context(payload).unwrap();
//! let answer = claude_code.answer(payload, Ok(rules.evaluate(context).unwrap()));
//!
//! assert_eq!(answer.exit_code, 0);
//! assert_eq!(
//!     answer.stdout.unwrap()["hookSpecificOutput"]["permissionDecision"],
//!     "deny"
//! );
//! ```

mod adapter;
mod antigravity;
mod cel_input;
mod claude_code;
mod context;
mod decision;
mod form;
mod input;

pub use cel_input::CelInput;
pub use context::{AgentContext, ContextError, PORTABLE_EVENTS, TOOL_CALL};
pub use decision::{Decision, Verdict};
pub use input::{FieldInput, FieldType, MAX_PATH_SEGMENTS};

use xuma_config::any_resolver::AnyResolverBuilder;
use xuma_config::domain::Domain;
use xuma_config::xuma;
use xuma_core::{ActionRegistry, ActionRegistryBuilder, Matcher, MatcherError, RegistryBuilder};

const FIELD_INPUT: &str = "xuma.agent.v1.FieldInput";
const CEL_INPUT: &str = "xuma.agent.v1.CelInput";
const CEL_MATCHER: &str = "xds.type.matcher.v3.CelMatcher";
const DECISION: &str = "xuma.agent.v1.Decision";

/// Register the core matchers, `CelMatcher`, and the inputs
/// `xuma.agent.v1.FieldInput` and `xuma.agent.v1.CelInput`.
#[must_use]
pub fn register(builder: RegistryBuilder<AgentContext>) -> RegistryBuilder<AgentContext> {
    xuma_core::register_core_matchers(builder)
        .input::<FieldInput>(FIELD_INPUT)
        .input::<CelInput>(CEL_INPUT)
        .matcher::<xuma_cel::CelMatcher>(CEL_MATCHER)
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
        .register::<xuma::agent::v1::CelInput>(CEL_INPUT)
        .register::<xuma_config::xds::r#type::matcher::v3::CelMatcher>(CEL_MATCHER)
        .register::<xuma::agent::v1::Decision>(DECISION)
        .register_core_matchers()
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
    .with_form(form::FORM)
    .with_host(&claude_code::CLAUDE_CODE)
    .with_host(&antigravity::ANTIGRAVITY)
}

/// Load a rule set from an `xds.type.matcher.v3.Matcher` in protojson.
///
/// # Errors
///
/// [`MatcherError`] if the document is not a valid matcher, names a type
/// this domain does not load, or exceeds a load-time budget.
pub fn load(document: &str) -> Result<Matcher<AgentContext, Decision>, MatcherError> {
    let resolver = register_types(AnyResolverBuilder::new()).build();
    let proto = xuma_config::protojson::parse_matcher_str(&resolver, document)?;
    let registry = register(RegistryBuilder::new()).build();
    xuma_config::convert::load_proto_matcher(&registry, &actions(), &resolver, &proto)
}

/// The crate README's Rust blocks, compiled and run as doctests.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
pub struct ReadmeDoctests;
