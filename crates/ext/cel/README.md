# xuma-cel

[CEL](https://cel.dev) expressions for [x.uma](https://crates.io/crates/xuma-core):
the xDS `CelMatcher`, bounded when the config loads.

You need this crate to give a domain of your own CEL.
[xuma-agent](https://crates.io/crates/xuma-agent) already has it.

```rust
use xuma_cel::{CelMatcher, CelVariables};
use xuma_core::{InputMatcher, MatchResult};

let matcher = CelMatcher::new("tool == 'Bash' && command.matches('^git push')").unwrap();
let variables = CelVariables::new([("tool", &"Bash".into()), ("command", &"git push -f".into())]);

assert_eq!(matcher.matches(&variables.into()), MatchResult::Matched);
```

An expression matches when it is `true`. Anything else, an error included, is no
match, as the xDS spec says. A domain whose rules refuse things calls
`undecided_on_error`, so that an expression that could not answer does not let
them through.

## Limits

- An expression is at most 8,192 bytes and 32 levels deep, and may loop 1,000
  times in all.
- The pattern of `matches` is a string literal. It counts against the engine's
  regex limits.
- Nothing inside a loop builds a value: no `map`, no `+`, and no list or map
  that is not all literals.
- A loop runs over a variable or a part of one, or a list of those. Write
  `xs.exists(x, a && b)`, not `xs.filter(x, a).exists(x, b)`.
- There is no `timestamp` or `duration`, and no optional syntax (`a.?b`).
