//! Claude Code hooks domain for rumi.
//!
//! Provides context types, `DataInput` extractors, and a **domain compiler**
//! for matching Claude Code hook events.
//!
//! Enable with `features = ["claude"]` in your `Cargo.toml`.
//!
//! # Compiler (recommended)
//!
//! ```ignore
//! use rumi_core::claude::prelude::*;
//!
//! // Declarative: block dangerous Bash commands
//! let rule = HookMatch {
//!     event: Some(HookEvent::PreToolUse),
//!     tool_name: Some(StringMatch::Exact("Bash".into())),
//!     arguments: Some(vec![ArgumentMatch {
//!         name: "command".into(),
//!         value: StringMatch::Contains("rm -rf".into()),
//!     }]),
//!     ..Default::default()
//! };
//! let matcher = rule.compile("block")?;
//!
//! let ctx = HookContext::pre_tool_use("Bash")
//!     .with_arg("command", "rm -rf /important");
//! assert_eq!(matcher.evaluate(&ctx).into_action(), Some("block"));
//! ```
//!
//! # Trace (debugging)
//!
//! ```ignore
//! let trace = rule.trace(&ctx);
//! for step in &trace.steps {
//!     println!("{}: expected={}, actual={}, matched={}",
//!         step.field, step.expected, step.actual, step.matched);
//! }
//! ```

mod compiler;
mod config;
mod context;
mod inputs;

pub use compiler::*;
pub use config::*;
pub use context::*;
pub use inputs::*;

// Registry config types (hand-written)
#[cfg(feature = "registry")]
pub use inputs::ToolArgInputConfig;

/// Register all Claude Code types for [`HookContext`] with the given builder.
///
/// Registers core matchers (`BoolMatcher`, `StringMatcher`) and Claude-domain inputs:
/// - `xuma.claude.v1.EventTypeInput` → [`EventTypeInput`]
/// - `xuma.claude.v1.ToolNameInput` → [`ToolNameInput`]
/// - `xuma.claude.v1.ToolArgInput` → [`ToolArgInput`]
/// - `xuma.claude.v1.SessionIdInput` → [`SessionIdInput`]
/// - `xuma.claude.v1.CwdInput` → [`CwdInput`]
/// - `xuma.claude.v1.GitBranchInput` → [`GitBranchInput`]
#[cfg(feature = "registry")]
#[must_use]
pub fn register(
    builder: crate::RegistryBuilder<HookContext>,
) -> crate::RegistryBuilder<HookContext> {
    crate::register_core_matchers(builder)
        .input::<EventTypeInput>("xuma.claude.v1.EventTypeInput")
        .input::<ToolNameInput>("xuma.claude.v1.ToolNameInput")
        .input::<ToolArgInput>("xuma.claude.v1.ToolArgInput")
        .input::<SessionIdInput>("xuma.claude.v1.SessionIdInput")
        .input::<CwdInput>("xuma.claude.v1.CwdInput")
        .input::<GitBranchInput>("xuma.claude.v1.GitBranchInput")
}

/// Prelude for convenient imports.
pub mod prelude {
    pub use super::{
        compile_hook_matches, ArgumentMatch, CwdInput, EventTypeInput, GitBranchInput, HookContext,
        HookEvent, HookMatch, HookMatchExt, HookMatchTrace, SessionIdInput, StringMatch,
        ToolArgInput, ToolNameInput, TraceStep,
    };
    pub use crate::prelude::*;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prelude::*;

    #[test]
    fn test_hook_context_builder() {
        let ctx = HookContext::pre_tool_use("Bash").with_arg("command", "ls -la");

        assert_eq!(ctx.event(), HookEvent::PreToolUse);
        assert_eq!(ctx.tool_name(), "Bash");
        assert_eq!(ctx.argument("command"), Some("ls -la"));
    }

    #[test]
    fn test_tool_name_input() {
        let ctx = HookContext::pre_tool_use("Write");
        assert_eq!(
            ToolNameInput.get(&ctx),
            Some(MatchingData::String("Write".into()))
        );
    }

    #[test]
    fn test_event_input() {
        let ctx = HookContext::post_tool_use("Read");
        assert_eq!(
            EventTypeInput.get(&ctx),
            Some(MatchingData::String("PostToolUse".into()))
        );
    }

    #[test]
    fn test_argument_input() {
        let ctx = HookContext::pre_tool_use("Bash").with_arg("command", "echo hello");

        let input = ToolArgInput::new("command").unwrap();
        assert_eq!(
            input.get(&ctx),
            Some(MatchingData::String("echo hello".into()))
        );
    }

    #[test]
    fn test_dangerous_command_matcher() {
        let ctx = HookContext::pre_tool_use("Bash").with_arg("command", "rm -rf /important");

        // Match dangerous Bash commands
        let matcher: Matcher<HookContext, &str> = Matcher::list(
            vec![FieldMatcher::new(
                Predicate::And(vec![
                    Predicate::Single(SinglePredicate::new(
                        Box::new(ToolNameInput),
                        Box::new(ExactMatcher::new("Bash")),
                    )),
                    Predicate::Single(SinglePredicate::new(
                        Box::new(ToolArgInput::new("command").unwrap()),
                        Box::new(ContainsMatcher::new("rm -rf")),
                    )),
                ]),
                OnMatch::Action("block"),
            )],
            Some(OnMatch::Action("allow")),
        );

        assert_eq!(matcher.evaluate(&ctx).into_action(), Some("block"));
    }
}
