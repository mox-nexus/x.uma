//! What an expression answers, and what is refused when it loads.

use rumi_cel::{CelMatcher, CelVariables, MAX_ITERATIONS};
use rumi_core::{InputMatcher, InputMatcherFactory, MatchResult, MatcherError, MAX_REGEXES};
use serde_json::{json, Value};

fn variables() -> Value {
    json!({
        "tool": "Bash",
        "args": ["--force", "/"],
        "input": {"command": "git push --force", "timeout": 120},
        "nothing": null,
        "many": vec![0; usize::try_from(MAX_ITERATIONS).unwrap() + 1],
    })
}

fn cel() -> CelVariables {
    let all = variables();
    CelVariables::new(
        all.as_object()
            .unwrap()
            .iter()
            .map(|(k, v)| (k.as_str(), v)),
    )
}

fn answer(expression: &str) -> MatchResult {
    let matcher = CelMatcher::new(expression).unwrap_or_else(|e| panic!("{expression}: {e}"));
    matcher.matches(&cel().undecided_on_error().into())
}

fn refusal(expression: &str) -> String {
    match CelMatcher::new(expression) {
        Ok(_) => panic!("loaded: {expression}"),
        Err(e) => e.to_string(),
    }
}

#[test]
fn true_matches_and_false_does_not() {
    for expression in [
        "tool == 'Bash' && input.command.startsWith('git ')",
        "input.timeout + 1 == 121",
        "size(args) == 2 && '--force' in args",
        "args.exists(a, a == '--force')",
        "args.exists(a, args.exists(b, a != b))",
        "[tool, input.command].exists(x, x.contains('git'))",
        "size(args.filter(a, a != '/')) == 1",
        "args.exists_one(a, a.startsWith('--'))",
        "args.exists(a, a in ['--force', '-f'])",
        "args.exists(a, ['--force', '-f'].exists(f, a == f))",
        "has(input.list) ? input.list.exists(x, x == 1) : true",
        "input.command.matches('^git .*')",
        "matches(tool, 'Ba')",
        "has(input.command) && !has(input.path)",
        "nothing == null && nothing != 'x'",
        "(tool == 'Bash' ? input.timeout : 0) > 100",
    ] {
        assert_eq!(answer(expression), MatchResult::Matched, "{expression}");
        let negated = format!("!({expression})");
        assert_eq!(answer(&negated), MatchResult::NoMatch, "{negated}");
    }
}

#[test]
fn an_expression_with_no_answer_is_no_match_unless_the_domain_asks() {
    for expression in [
        "input.path == '/etc'",
        "absent",
        "tool",
        "1",
        "input.timeout / 0 == 1",
        "many.all(x, x == 0)",
    ] {
        assert_eq!(answer(expression), MatchResult::Undecided, "{expression}");
        let matcher = CelMatcher::new(expression).unwrap();
        assert_eq!(matcher.matches(&cel().into()), MatchResult::NoMatch);
    }
}

#[test]
fn a_false_condition_hides_an_error_beside_it() {
    assert_eq!(
        answer("tool == 'Read' && input.path == '/'"),
        MatchResult::NoMatch
    );
    assert_eq!(
        answer("input.path == '/' && tool == 'Read'"),
        MatchResult::NoMatch
    );
}

#[test]
fn what_does_not_compile_is_refused() {
    assert!(refusal("").contains("empty"));
    assert!(refusal("tool ==").contains("CEL expression"));
    assert!(refusal("tool.lowerAscii() == 'x'").contains("lowerAscii"));
    assert!(refusal("timestamp('2026-01-01T00:00:00Z') == tool").contains("timestamp"));
    let long = format!("'{}' == tool", "x".repeat(8_192));
    assert!(matches!(
        CelMatcher::new(&long),
        Err(MatcherError::PatternTooLong { .. })
    ));
}

#[test]
fn a_regex_is_a_literal_within_the_engines_limits() {
    assert!(refusal("tool.matches(input.command)").contains("literal"));
    assert!(refusal("args.exists(a, tool.matches(a))").contains("literal"));
    assert!(matches!(
        CelMatcher::new("tool.matches('(')"),
        Err(MatcherError::InvalidPattern { .. })
    ));
    let many: Vec<_> = (0..=MAX_REGEXES)
        .map(|i| format!("tool.matches('{i}')"))
        .collect();
    assert!(matches!(
        CelMatcher::new(&many.join("||")),
        Err(MatcherError::TooManyRegexes { .. })
    ));
    let two = CelMatcher::new("tool.matches('a') || tool.matches('b')").unwrap();
    assert_eq!(two.regexes(), 2);
}

/// An unoptimised parser takes some 200 KiB a level, more than a test thread
/// has for the levels allowed.
#[test]
fn nesting_is_bounded() {
    let deep = || {
        let nested = |n: usize| format!("{}true{}", "(".repeat(n), ")".repeat(n));
        assert_eq!(answer(&nested(20)), MatchResult::Matched);
        assert!(refusal(&nested(40)).contains("ecursion"));
        assert!(refusal(&nested(4_000)).contains("ecursion"));
    };
    let thread = std::thread::Builder::new().stack_size(64 << 20);
    thread.spawn(deep).unwrap().join().unwrap();
}

/// Each of these built gigabytes from a few hundred bytes, or would have.
#[test]
fn an_expression_that_multiplies_a_value_is_refused() {
    let nest = |level: &str| (0..3).fold("tool".to_owned(), |x, _| level.replace('_', &x));
    for expression in [
        format!("size({}) > 0", nest("[_].map(x, x + x)[0]")),
        format!("{} == []", nest("[_].map(x, [x, x])")),
        "[tool].exists(a, [a + a].exists(b, [b + b].exists(c, c == '')))".to_owned(),
        "[tool].exists(a, [[a, a]].exists(b, b == []))".to_owned(),
        "[tool].exists(a, [a, a].exists(b, [b, b].exists(c, c == '')))".to_owned(),
        "[tool + tool].exists(a, a == '')".to_owned(),
        "args.exists(a, size(a + a) > 9)".to_owned(),
        "args.exists(a, {'k': a} == {})".to_owned(),
        "size(args.map(a, input.command)) > 0".to_owned(),
        "args.filter(a, a != '/').exists(a, a == '--force')".to_owned(),
    ] {
        assert!(refusal(&expression).contains("loop"), "{expression}");
    }
    for optional in [
        "[tool][?0].optFlatMap(v, [v + v][?0]).hasValue()",
        "[tool][?0].optMap(v, v + v).hasValue()",
        "input.?command.hasValue()",
        "tool.optMap(v, v) == tool",
        "tool.optFlatMap(v, v) == tool",
    ] {
        refusal(optional);
    }
}

#[test]
fn only_the_text_of_an_expression_is_read() {
    let load = |config: Value| {
        CelMatcher::from_config(serde_json::from_value(config).unwrap()).map(|_| ())
    };
    assert!(load(json!({"exprMatch": {"celExprString": "true"}, "description": "x"})).is_ok());
    for config in [
        json!({}),
        json!({"exprMatch": {}}),
        json!({"exprMatch": {"celExprParsed": {}}}),
        json!({"exprMatch": {"celExprString": "true", "celExprChecked": {}}}),
    ] {
        assert!(load(config.clone()).is_err(), "{config}");
    }
}
