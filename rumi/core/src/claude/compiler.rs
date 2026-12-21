//! Compiler: `HookMatch` -> rumi `Matcher<HookContext, A>`
//!
//! Translates user-friendly hook match configuration into efficient
//! runtime matchers operating on [`HookContext`].

use super::config::{ArgumentMatch, HookMatch, StringMatch};
use super::context::{HookContext, HookEvent};
use super::inputs::{
    CwdInput, EventTypeInput, GitBranchInput, SessionIdInput, ToolArgInput, ToolNameInput,
};
use crate::prelude::*;

/// A catch-all predicate that matches any `HookContext`.
fn catch_all() -> Predicate<HookContext> {
    Predicate::Single(SinglePredicate::new(
        Box::new(EventTypeInput),
        Box::new(PrefixMatcher::new("")), // matches any event string
    ))
}

/// Extension trait for compiling `HookMatch` to rumi `Matcher`.
pub trait HookMatchExt {
    /// Compile this `HookMatch` into a rumi `Matcher`.
    ///
    /// The resulting matcher operates on [`HookContext`] and returns
    /// the provided action when all conditions match.
    ///
    /// # Errors
    ///
    /// Returns [`MatcherError`] if any regex pattern is invalid.
    fn compile<A: Clone + Send + Sync + 'static>(
        &self,
        action: A,
    ) -> Result<Matcher<HookContext, A>, MatcherError>;

    /// Compile this `HookMatch` into a `Predicate` (without action).
    ///
    /// # Errors
    ///
    /// Returns [`MatcherError`] if any regex pattern is invalid.
    fn to_predicate(&self) -> Result<Predicate<HookContext>, MatcherError>;
}

impl HookMatchExt for HookMatch {
    fn compile<A: Clone + Send + Sync + 'static>(
        &self,
        action: A,
    ) -> Result<Matcher<HookContext, A>, MatcherError> {
        let matcher = Matcher::from_predicate(self.to_predicate()?, action, None);
        matcher.validate()?;
        Ok(matcher)
    }

    fn to_predicate(&self) -> Result<Predicate<HookContext>, MatcherError> {
        let mut predicates: Vec<Predicate<HookContext>> = Vec::new();

        // Event matching (exact only — event names are a known enum)
        if let Some(event) = &self.event {
            predicates.push(compile_event_match(*event));
        }

        // Tool name matching
        if let Some(tool_match) = &self.tool_name {
            predicates.push(tool_match.to_predicate(Box::new(ToolNameInput))?);
        }

        // Argument matching (all ANDed)
        if let Some(arguments) = &self.arguments {
            for arg_match in arguments {
                predicates.push(compile_argument_match(arg_match)?);
            }
        }

        // Session id matching
        if let Some(session_match) = &self.session_id {
            predicates.push(session_match.to_predicate(Box::new(SessionIdInput))?);
        }

        // CWD matching
        if let Some(cwd_match) = &self.cwd {
            predicates.push(cwd_match.to_predicate(Box::new(CwdInput))?);
        }

        // Git branch matching
        if let Some(branch_match) = &self.git_branch {
            predicates.push(branch_match.to_predicate(Box::new(GitBranchInput))?);
        }

        // An empty conjunction is vacuously true, so `from_all` would hand back
        // `catch_all()` — a rule the operator believes is scoped, silently
        // matching every context. This is the only moment the mistake is
        // visible: after substitution the predicate is `PrefixMatcher("")` and
        // is indistinguishable from a deliberate catch-all, which is why
        // `Matcher::validate` cannot catch it and never could.
        if predicates.is_empty() && !self.match_all {
            return Err(MatcherError::InvalidConfig {
                source: "HookMatch has no conditions, so it matches every hook \
                         invocation. Set `match_all: true` if that is intended, \
                         or constrain the rule."
                    .into(),
            });
        }

        Ok(Predicate::from_all(predicates, catch_all()))
    }
}

/// Compile an event match to a predicate (always exact).
fn compile_event_match(event: HookEvent) -> Predicate<HookContext> {
    Predicate::Single(SinglePredicate::new(
        Box::new(EventTypeInput),
        Box::new(ExactMatcher::new(event.as_str())),
    ))
}

/// Compile an argument match to a predicate.
fn compile_argument_match(
    arg_match: &ArgumentMatch,
) -> Result<Predicate<HookContext>, MatcherError> {
    arg_match
        .value
        .to_predicate(Box::new(ToolArgInput::new(&arg_match.name)?))
}

/// Compile multiple `HookMatch` entries into a single `Matcher`.
///
/// Multiple matches are `ORed` together: the first matching rule wins.
///
/// # Errors
///
/// Returns [`MatcherError`] if any regex pattern is invalid, if the rule list
/// is empty, or if any rule has no conditions without `match_all`. The last two
/// are catch-alls, and this is the path that gates agent tool calls.
pub fn compile_hook_matches<A: Clone + Send + Sync + 'static>(
    matches: &[HookMatch],
    action: A,
    on_no_match: Option<A>,
) -> Result<Matcher<HookContext, A>, MatcherError> {
    // An empty disjunction is vacuously true in the same way an empty
    // conjunction is — and xDS says the opposite, explicitly: "if no matcher
    // above matched ... the match will be considered unsuccessful." The config
    // path already honours that. This convenience layer contradicted it.
    //
    // Not fixed by copying the loader, because here `on_no_match` is an
    // argument rather than config: `(&[], "allow", Some("deny"))` and
    // `(&[], "deny", Some("allow"))` are opposite outcomes from the same empty
    // input. The usual route to an empty list is not writing one — it is a
    // config file that failed to load, or a filter that removed every rule.
    if matches.is_empty() {
        return Err(MatcherError::InvalidConfig {
            source: "no hook rules, which would match every hook invocation. \
                     Use `compile_catch_all` if that is intended."
                .into(),
        });
    }

    let predicates: Vec<Predicate<HookContext>> = matches
        .iter()
        .map(HookMatchExt::to_predicate)
        .collect::<Result<_, _>>()?;

    let or_pred = Predicate::from_any(predicates, catch_all());
    let matcher = Matcher::from_predicate(or_pred, action, on_no_match);

    // See the note in rumi-http's compiler: a compiled matcher must carry the
    // same guarantees as a loaded one, and this is the path that gates agent
    // tool calls.
    matcher.validate()?;
    Ok(matcher)
}

/// Build a matcher that matches every hook invocation.
///
/// The explicit form of what [`compile_hook_matches`] now refuses to do by
/// accident. Nothing here is unsafe — a catch-all is a legitimate rule — but it
/// has to be asked for, and it is greppable when someone later asks why an
/// allowlist admits everything.
///
/// # Errors
///
/// Returns [`MatcherError`] only if the resulting matcher fails validation,
/// which it cannot at this depth. The `Result` is kept for symmetry.
pub fn compile_catch_all<A: Clone + Send + Sync + 'static>(
    action: A,
) -> Result<Matcher<HookContext, A>, MatcherError> {
    let matcher = Matcher::from_predicate(catch_all(), action, None);
    matcher.validate()?;
    Ok(matcher)
}

// ═══════════════════════════════════════════════════════════════════════════════
// Trace: debug "why did this match / not match?"
// ═══════════════════════════════════════════════════════════════════════════════

/// Result of tracing a `HookMatch` against a `HookContext`.
///
/// Shows which fields matched and which didn't, with expected vs actual values.
#[derive(Debug)]
pub struct HookMatchTrace {
    /// Whether the overall match succeeded (all steps must match).
    pub matched: bool,
    /// Per-field trace steps.
    pub steps: Vec<TraceStep>,
}

/// One field's evaluation result in a trace.
#[derive(Debug)]
pub struct TraceStep {
    /// Field name (e.g., "event", "`tool_name`", "argument\[command\]").
    pub field: String,
    /// What was expected (e.g., `Exact("Bash")`).
    pub expected: String,
    /// What was found in the context.
    pub actual: String,
    /// Whether this individual step matched.
    pub matched: bool,
}

impl HookMatch {
    /// Trace this match against a context, reporting per-field results.
    ///
    /// Use this to debug "why was this hook triggered?" or "why didn't it match?"
    #[must_use]
    pub fn trace(&self, ctx: &HookContext) -> HookMatchTrace {
        let mut steps = Vec::new();

        if let Some(event) = &self.event {
            let actual = ctx.event().as_str().to_string();
            let expected_str = event.as_str().to_string();
            let matched = actual == expected_str;
            steps.push(TraceStep {
                field: "event".into(),
                expected: expected_str,
                actual,
                matched,
            });
        }

        if let Some(tool_match) = &self.tool_name {
            let actual = ctx.tool_name().to_string();
            let matched = trace_string_match(tool_match, &actual);
            steps.push(TraceStep {
                field: "tool_name".into(),
                expected: tool_match.to_string(),
                actual,
                matched,
            });
        }

        if let Some(arguments) = &self.arguments {
            for arg_match in arguments {
                let actual = ctx
                    .argument(&arg_match.name)
                    .unwrap_or("<missing>")
                    .to_string();
                let matched = ctx
                    .argument(&arg_match.name)
                    .is_some_and(|v| trace_string_match(&arg_match.value, v));
                steps.push(TraceStep {
                    field: format!("argument[{}]", arg_match.name),
                    expected: arg_match.value.to_string(),
                    actual,
                    matched,
                });
            }
        }

        if let Some(cwd_match) = &self.cwd {
            let actual = ctx.cwd().to_string();
            let matched = trace_string_match(cwd_match, &actual);
            steps.push(TraceStep {
                field: "cwd".into(),
                expected: cwd_match.to_string(),
                actual,
                matched,
            });
        }

        if let Some(branch_match) = &self.git_branch {
            let actual = ctx.git_branch().unwrap_or("<none>").to_string();
            let matched = ctx
                .git_branch()
                .is_some_and(|v| trace_string_match(branch_match, v));
            steps.push(TraceStep {
                field: "git_branch".into(),
                expected: branch_match.to_string(),
                actual,
                matched,
            });
        }

        let overall = steps.iter().all(|s| s.matched);
        HookMatchTrace {
            matched: overall,
            steps,
        }
    }
}

/// Evaluate a `StringMatch` against a concrete value (for trace only).
///
/// Compiles the `StringMatch` to an `InputMatcher` and checks against
/// `MatchingData::String`. Returns false if the regex is invalid.
fn trace_string_match(string_match: &StringMatch, value: &str) -> bool {
    string_match.to_input_matcher().is_ok_and(|m| {
        m.matches(&MatchingData::String(value.to_string()))
            .is_match()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    // ========== Predicate Structure Tests ==========

    #[test]
    fn empty_hook_match_is_rejected() {
        // Used to assert this compiled to a single catch-all predicate. That
        // was true, and was the bug: a rule with no conditions matched every
        // hook invocation.
        let err = HookMatch::default().to_predicate().unwrap_err();
        assert!(matches!(err, MatcherError::InvalidConfig { .. }), "{err:?}");
    }

    #[test]
    fn empty_hook_match_compiles_when_match_all_is_set() {
        // The guard must be a ceremony, not a wall — a catch-all is legitimate.
        let m = HookMatch {
            match_all: true,
            ..Default::default()
        };
        let predicate = m.to_predicate().unwrap();
        assert!(matches!(predicate, Predicate::Single(_)));
    }

    #[test]
    fn single_field_compiles_to_single_predicate() {
        let m = HookMatch {
            event: Some(HookEvent::PreToolUse),
            ..Default::default()
        };
        let predicate = m.to_predicate().unwrap();
        assert!(matches!(predicate, Predicate::Single(_)));
    }

    #[test]
    fn multiple_fields_compiles_to_and_predicate() {
        let m = HookMatch {
            event: Some(HookEvent::PreToolUse),
            tool_name: Some(StringMatch::Exact("Bash".into())),
            ..Default::default()
        };
        let predicate = m.to_predicate().unwrap();
        assert!(matches!(predicate, Predicate::And(_)));
    }

    // ========== E2E: Event Matching ==========

    #[test]
    fn e2e_event_match() {
        let m = HookMatch {
            event: Some(HookEvent::PreToolUse),
            ..Default::default()
        };
        let matcher = m.compile("matched").unwrap();

        let ctx = HookContext::pre_tool_use("Bash");
        assert_eq!(matcher.evaluate(&ctx).into_action(), Some("matched"));

        let ctx = HookContext::post_tool_use("Bash");
        assert_eq!(matcher.evaluate(&ctx).into_action(), None);

        let ctx = HookContext::stop();
        assert_eq!(matcher.evaluate(&ctx).into_action(), None);
    }

    #[test]
    fn e2e_event_match_session_start() {
        let m = HookMatch {
            event: Some(HookEvent::SessionStart),
            ..Default::default()
        };
        let matcher = m.compile("init").unwrap();

        assert_eq!(
            matcher
                .evaluate(&HookContext::session_start())
                .into_action(),
            Some("init")
        );
        assert_eq!(
            matcher.evaluate(&HookContext::session_end()).into_action(),
            None
        );
        assert_eq!(
            matcher
                .evaluate(&HookContext::pre_tool_use("X"))
                .into_action(),
            None
        );
    }

    // ========== E2E: Tool Name Matching ==========

    #[test]
    fn e2e_tool_exact_match() {
        let m = HookMatch {
            tool_name: Some(StringMatch::Exact("Bash".into())),
            ..Default::default()
        };
        let matcher = m.compile("found").unwrap();

        assert_eq!(
            matcher
                .evaluate(&HookContext::pre_tool_use("Bash"))
                .into_action(),
            Some("found")
        );
        assert_eq!(
            matcher
                .evaluate(&HookContext::pre_tool_use("Write"))
                .into_action(),
            None
        );
    }

    #[test]
    fn e2e_tool_prefix_match() {
        let m = HookMatch {
            tool_name: Some(StringMatch::Prefix("mcp__".into())),
            ..Default::default()
        };
        let matcher = m.compile("mcp_tool").unwrap();

        assert_eq!(
            matcher
                .evaluate(&HookContext::pre_tool_use("mcp__db__query"))
                .into_action(),
            Some("mcp_tool")
        );
        assert_eq!(
            matcher
                .evaluate(&HookContext::pre_tool_use("Bash"))
                .into_action(),
            None
        );
    }

    #[test]
    fn e2e_tool_regex_match() {
        let m = HookMatch {
            tool_name: Some(StringMatch::Regex(r"^(Write|Edit)$".into())),
            ..Default::default()
        };
        let matcher = m.compile("file_op").unwrap();

        assert_eq!(
            matcher
                .evaluate(&HookContext::pre_tool_use("Write"))
                .into_action(),
            Some("file_op")
        );
        assert_eq!(
            matcher
                .evaluate(&HookContext::pre_tool_use("Edit"))
                .into_action(),
            Some("file_op")
        );
        assert_eq!(
            matcher
                .evaluate(&HookContext::pre_tool_use("Read"))
                .into_action(),
            None
        );
    }

    // ========== E2E: Argument Matching ==========

    #[test]
    fn e2e_argument_contains_match() {
        let m = HookMatch {
            arguments: Some(vec![ArgumentMatch {
                name: "command".into(),
                value: StringMatch::Contains("rm -rf".into()),
            }]),
            ..Default::default()
        };
        let matcher = m.compile("dangerous").unwrap();

        let ctx = HookContext::pre_tool_use("Bash").with_arg("command", "sudo rm -rf /");
        assert_eq!(matcher.evaluate(&ctx).into_action(), Some("dangerous"));

        let ctx = HookContext::pre_tool_use("Bash").with_arg("command", "ls -la");
        assert_eq!(matcher.evaluate(&ctx).into_action(), None);
    }

    #[test]
    fn e2e_argument_missing_returns_no_match() {
        let m = HookMatch {
            arguments: Some(vec![ArgumentMatch {
                name: "command".into(),
                value: StringMatch::Exact("ls".into()),
            }]),
            ..Default::default()
        };
        let matcher = m.compile("found").unwrap();

        // No arguments at all — DataInput returns None → predicate false
        let ctx = HookContext::pre_tool_use("Bash");
        assert_eq!(matcher.evaluate(&ctx).into_action(), None);
    }

    // ========== E2E: CWD + Git Branch ==========

    #[test]
    fn e2e_cwd_prefix_match() {
        let m = HookMatch {
            cwd: Some(StringMatch::Prefix("/home/user/project".into())),
            ..Default::default()
        };
        let matcher = m.compile("in_project").unwrap();

        let ctx = HookContext::pre_tool_use("Bash").with_cwd("/home/user/project/src");
        assert_eq!(matcher.evaluate(&ctx).into_action(), Some("in_project"));

        let ctx = HookContext::pre_tool_use("Bash").with_cwd("/tmp");
        assert_eq!(matcher.evaluate(&ctx).into_action(), None);
    }

    #[test]
    fn e2e_git_branch_match() {
        let m = HookMatch {
            git_branch: Some(StringMatch::Exact("main".into())),
            ..Default::default()
        };
        let matcher = m.compile("on_main").unwrap();

        let ctx = HookContext::pre_tool_use("Bash").with_git_branch("main");
        assert_eq!(matcher.evaluate(&ctx).into_action(), Some("on_main"));

        let ctx = HookContext::pre_tool_use("Bash").with_git_branch("feature/x");
        assert_eq!(matcher.evaluate(&ctx).into_action(), None);

        let ctx = HookContext::pre_tool_use("Bash");
        assert_eq!(matcher.evaluate(&ctx).into_action(), None);
    }

    // ========== E2E: Combined Conditions (AND) ==========

    #[test]
    fn e2e_combined_event_and_tool() {
        let m = HookMatch {
            event: Some(HookEvent::PreToolUse),
            tool_name: Some(StringMatch::Exact("Bash".into())),
            ..Default::default()
        };
        let matcher = m.compile("pre_bash").unwrap();

        let ctx = HookContext::pre_tool_use("Bash");
        assert_eq!(matcher.evaluate(&ctx).into_action(), Some("pre_bash"));

        // Right tool, wrong event
        let ctx = HookContext::post_tool_use("Bash");
        assert_eq!(matcher.evaluate(&ctx).into_action(), None);

        // Right event, wrong tool
        let ctx = HookContext::pre_tool_use("Write");
        assert_eq!(matcher.evaluate(&ctx).into_action(), None);
    }

    #[test]
    fn e2e_combined_all_fields() {
        let m = HookMatch {
            event: Some(HookEvent::PreToolUse),
            tool_name: Some(StringMatch::Exact("Bash".into())),
            arguments: Some(vec![ArgumentMatch {
                name: "command".into(),
                value: StringMatch::Contains("rm".into()),
            }]),
            session_id: Some(StringMatch::Exact("sess-1".into())),
            cwd: Some(StringMatch::Prefix("/home".into())),
            git_branch: Some(StringMatch::Exact("main".into())),
            match_all: false,
        };
        let matcher = m.compile("full_match").unwrap();

        // All match
        let ctx = HookContext::pre_tool_use("Bash")
            .with_arg("command", "rm -rf /tmp")
            .with_session_id("sess-1")
            .with_cwd("/home/user")
            .with_git_branch("main");
        assert_eq!(matcher.evaluate(&ctx).into_action(), Some("full_match"));

        // One field doesn't match (wrong branch)
        let ctx = HookContext::pre_tool_use("Bash")
            .with_arg("command", "rm -rf /tmp")
            .with_session_id("sess-1")
            .with_cwd("/home/user")
            .with_git_branch("develop");
        assert_eq!(matcher.evaluate(&ctx).into_action(), None);
    }

    // ── Regression: SEC3 / review F-04 ──────────────────────────────────────
    //
    // Both FFI crusts accepted a session_id and counted it toward the guard
    // that exists to stop accidental catch-alls, but core's HookMatch had no
    // such field, so conversion dropped it. A rule the operator believed was
    // scoped to one session became a rule matching every tool call in every
    // session — in an allowlist gate, a total bypass.
    //
    // The security review claimed there was no SessionIdInput. There was, and
    // is: see inputs.rs and the registration in mod.rs. The field was the only
    // missing piece.

    #[test]
    fn session_id_actually_constrains() {
        let m = HookMatch {
            session_id: Some(StringMatch::Exact("sess-abc".into())),
            ..Default::default()
        };
        let matcher = m.compile("allow").unwrap();

        let right = HookContext::pre_tool_use("Bash").with_session_id("sess-abc");
        assert_eq!(matcher.evaluate(&right).into_action(), Some("allow"));

        // The bug: this used to return Some("allow") because the rule compiled
        // to an unconstrained catch-all.
        let wrong = HookContext::pre_tool_use("Bash").with_session_id("sess-other");
        assert_eq!(
            matcher.evaluate(&wrong).into_action(),
            None,
            "session_id must constrain"
        );

        let absent = HookContext::pre_tool_use("Bash");
        assert_eq!(
            matcher.evaluate(&absent).into_action(),
            None,
            "missing input -> false (INV-1)"
        );
    }

    #[test]
    fn session_id_survives_a_yaml_round_trip() {
        // deny_unknown_fields means a typo'd field name is rejected rather than
        // silently producing the catch-all. This asserts the field is spelled
        // the way the config surface expects.
        // Note the `!Exact` tag: serde_yaml renders externally-tagged enums as
        // YAML tags, not maps. That spelling goes away with the terse dialect
        // when the config format moves to protojson.
        let yaml = "session_id: !Exact sess-xyz\n";
        let m: HookMatch = serde_yaml::from_str(yaml).expect("session_id must deserialize");
        assert!(m.session_id.is_some());
        let matcher = m.compile("allow").unwrap();
        assert_eq!(
            matcher
                .evaluate(&HookContext::pre_tool_use("Bash").with_session_id("sess-xyz"))
                .into_action(),
            Some("allow")
        );
    }

    // ========== E2E: Empty Match ==========

    #[test]
    fn e2e_empty_match_is_rejected_but_match_all_still_works() {
        // This test asserted the opposite until 2026-08-31, and the review
        // cited it as evidence the catch-all was intended. It was intended;
        // what was not intended is reaching it by a typo'd field name in a
        // config file. So the behaviour survives, behind a word.
        assert!(HookMatch::default().compile("catch_all").is_err());

        let m = HookMatch {
            match_all: true,
            ..Default::default()
        };
        let matcher = m.compile("catch_all").unwrap();
        assert_eq!(
            matcher
                .evaluate(&HookContext::pre_tool_use("Bash"))
                .into_action(),
            Some("catch_all")
        );
        assert_eq!(
            matcher.evaluate(&HookContext::stop()).into_action(),
            Some("catch_all")
        );
        assert_eq!(
            matcher
                .evaluate(&HookContext::session_start())
                .into_action(),
            Some("catch_all")
        );
    }

    // ========== E2E: Multiple Rules (OR) ==========

    #[test]
    fn e2e_multiple_rules_or() {
        let rules = vec![
            HookMatch {
                tool_name: Some(StringMatch::Exact("Bash".into())),
                ..Default::default()
            },
            HookMatch {
                tool_name: Some(StringMatch::Exact("Write".into())),
                ..Default::default()
            },
        ];

        let matcher = compile_hook_matches(&rules, "blocked", None).unwrap();

        assert_eq!(
            matcher
                .evaluate(&HookContext::pre_tool_use("Bash"))
                .into_action(),
            Some("blocked")
        );
        assert_eq!(
            matcher
                .evaluate(&HookContext::pre_tool_use("Write"))
                .into_action(),
            Some("blocked")
        );
        assert_eq!(
            matcher
                .evaluate(&HookContext::pre_tool_use("Read"))
                .into_action(),
            None
        );
    }

    #[test]
    fn e2e_multiple_rules_with_fallback() {
        let rules = vec![HookMatch {
            tool_name: Some(StringMatch::Exact("Bash".into())),
            ..Default::default()
        }];

        let matcher = compile_hook_matches(&rules, "block", Some("allow")).unwrap();

        assert_eq!(
            matcher
                .evaluate(&HookContext::pre_tool_use("Bash"))
                .into_action(),
            Some("block")
        );
        assert_eq!(
            matcher
                .evaluate(&HookContext::pre_tool_use("Read"))
                .into_action(),
            Some("allow")
        );
    }

    #[test]
    fn e2e_empty_rule_list_is_rejected() {
        // `compile_hook_matches(&[], "allow", Some("deny"))` allowed every tool
        // call in every session. A rule list becomes empty by accident far more
        // often than on purpose: a config file that failed to load, a
        // control-plane push that returned nothing, a filter that matched none.
        let err = compile_hook_matches::<&str>(&[], "catch_all", None).unwrap_err();
        assert!(matches!(err, MatcherError::InvalidConfig { .. }), "{err:?}");
    }

    #[test]
    fn compile_catch_all_is_the_explicit_form() {
        // The escape hatch the error message points at. If this ever stops
        // matching everything, the guard above has become a wall and the two
        // tests must be read together.
        let matcher = compile_catch_all("catch_all").unwrap();
        assert_eq!(
            matcher
                .evaluate(&HookContext::pre_tool_use("anything"))
                .into_action(),
            Some("catch_all")
        );
        assert_eq!(
            matcher.evaluate(&HookContext::stop()).into_action(),
            Some("catch_all")
        );
    }

    // ========== Error Cases ==========

    #[test]
    fn compile_invalid_regex_returns_error() {
        let m = HookMatch {
            tool_name: Some(StringMatch::Regex("[bad".into())),
            ..Default::default()
        };
        assert!(m.compile::<&str>("x").is_err());
    }

    #[test]
    fn compile_hook_matches_invalid_regex_returns_error() {
        let rules = vec![
            HookMatch::default(),
            HookMatch {
                tool_name: Some(StringMatch::Regex("[bad".into())),
                ..Default::default()
            },
        ];
        assert!(compile_hook_matches::<&str>(&rules, "x", None).is_err());
    }

    // ========== Realistic Scenarios ==========

    #[test]
    fn scenario_block_dangerous_bash() {
        let rule = HookMatch {
            event: Some(HookEvent::PreToolUse),
            tool_name: Some(StringMatch::Exact("Bash".into())),
            arguments: Some(vec![ArgumentMatch {
                name: "command".into(),
                value: StringMatch::Contains("rm -rf".into()),
            }]),
            ..Default::default()
        };
        let matcher = rule.compile("block").unwrap();

        let ctx = HookContext::pre_tool_use("Bash").with_arg("command", "rm -rf /important");
        assert_eq!(matcher.evaluate(&ctx).into_action(), Some("block"));

        let ctx = HookContext::pre_tool_use("Bash").with_arg("command", "ls -la");
        assert_eq!(matcher.evaluate(&ctx).into_action(), None);

        // Not Bash
        let ctx = HookContext::pre_tool_use("Write");
        assert_eq!(matcher.evaluate(&ctx).into_action(), None);
    }

    #[test]
    fn scenario_block_mcp_deletes() {
        let rule = HookMatch {
            tool_name: Some(StringMatch::Regex(r"^mcp__.*__delete".into())),
            ..Default::default()
        };
        let matcher = rule.compile("block").unwrap();

        assert_eq!(
            matcher
                .evaluate(&HookContext::pre_tool_use("mcp__db__delete_row"))
                .into_action(),
            Some("block")
        );
        assert_eq!(
            matcher
                .evaluate(&HookContext::pre_tool_use("mcp__db__query"))
                .into_action(),
            None
        );
    }

    #[test]
    fn scenario_branch_protection() {
        let rule = HookMatch {
            event: Some(HookEvent::PreToolUse),
            tool_name: Some(StringMatch::Exact("Bash".into())),
            git_branch: Some(StringMatch::Exact("main".into())),
            arguments: Some(vec![ArgumentMatch {
                name: "command".into(),
                value: StringMatch::Contains("push".into()),
            }]),
            ..Default::default()
        };
        let matcher = rule.compile("block_push_to_main").unwrap();

        let ctx = HookContext::pre_tool_use("Bash")
            .with_arg("command", "git push origin main")
            .with_git_branch("main");
        assert_eq!(
            matcher.evaluate(&ctx).into_action(),
            Some("block_push_to_main")
        );

        // On a feature branch — allowed
        let ctx = HookContext::pre_tool_use("Bash")
            .with_arg("command", "git push origin feat/x")
            .with_git_branch("feat/x");
        assert_eq!(matcher.evaluate(&ctx).into_action(), None);
    }

    // ========== Trace Tests ==========

    #[test]
    fn trace_all_match() {
        let rule = HookMatch {
            event: Some(HookEvent::PreToolUse),
            tool_name: Some(StringMatch::Exact("Bash".into())),
            ..Default::default()
        };

        let ctx = HookContext::pre_tool_use("Bash");
        let trace = rule.trace(&ctx);

        assert!(trace.matched);
        assert_eq!(trace.steps.len(), 2);
        assert!(trace.steps[0].matched); // event
        assert!(trace.steps[1].matched); // tool_name
    }

    #[test]
    fn trace_partial_match_shows_failure() {
        let rule = HookMatch {
            event: Some(HookEvent::PreToolUse),
            tool_name: Some(StringMatch::Exact("Bash".into())),
            ..Default::default()
        };

        let ctx = HookContext::pre_tool_use("Write");
        let trace = rule.trace(&ctx);

        assert!(!trace.matched);
        assert_eq!(trace.steps.len(), 2);
        assert!(trace.steps[0].matched); // event matches
        assert!(!trace.steps[1].matched); // tool_name doesn't
        assert_eq!(trace.steps[1].field, "tool_name");
        assert_eq!(trace.steps[1].actual, "Write");
    }

    #[test]
    fn trace_missing_argument() {
        let rule = HookMatch {
            arguments: Some(vec![ArgumentMatch {
                name: "command".into(),
                value: StringMatch::Exact("ls".into()),
            }]),
            ..Default::default()
        };

        let ctx = HookContext::pre_tool_use("Bash");
        let trace = rule.trace(&ctx);

        assert!(!trace.matched);
        assert_eq!(trace.steps[0].field, "argument[command]");
        assert_eq!(trace.steps[0].actual, "<missing>");
        assert!(!trace.steps[0].matched);
    }

    #[test]
    fn trace_missing_git_branch() {
        let rule = HookMatch {
            git_branch: Some(StringMatch::Exact("main".into())),
            ..Default::default()
        };

        let ctx = HookContext::pre_tool_use("Bash");
        let trace = rule.trace(&ctx);

        assert!(!trace.matched);
        assert_eq!(trace.steps[0].field, "git_branch");
        assert_eq!(trace.steps[0].actual, "<none>");
        assert!(!trace.steps[0].matched);
    }

    #[test]
    fn trace_empty_rule_has_no_steps() {
        let rule = HookMatch::default();
        let ctx = HookContext::pre_tool_use("Bash");
        let trace = rule.trace(&ctx);

        assert!(trace.matched);
        assert!(trace.steps.is_empty());
    }

    #[test]
    fn trace_shows_expected_values() {
        let rule = HookMatch {
            tool_name: Some(StringMatch::Contains("mcp".into())),
            ..Default::default()
        };

        let ctx = HookContext::pre_tool_use("mcp__db__query");
        let trace = rule.trace(&ctx);

        assert!(trace.matched);
        assert_eq!(trace.steps[0].expected, r#"Contains("mcp")"#);
        assert_eq!(trace.steps[0].actual, "mcp__db__query");
    }
}
