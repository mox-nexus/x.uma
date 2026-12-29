# xuma-core

Rust implementation of the xDS Unified Matcher API.

The engine of [x.uma](https://github.com/mox-nexus/x.uma). Python and TypeScript reach it through `xuma`, a PyO3 wheel and a WebAssembly package over this crate.

## Installation

```bash
cargo add xuma-core
```

In code, the crate is imported as `xuma_core`:

```rust
use xuma_core::prelude::*;
```

## Example

```rust
use xuma_core::prelude::*;

#[derive(Debug)]
struct MethodInput;

impl DataInput<&'static str> for MethodInput {
    fn get(&self, ctx: &&'static str) -> Option<MatchingData> {
        Some(MatchingData::String((*ctx).to_string()))
    }
}

let matcher = Matcher::list(
    vec![FieldMatcher::new(
        Predicate::Single(SinglePredicate::new(
            Box::new(MethodInput),
            Box::new(ExactMatcher::new("GET")),
        )),
        OnMatch::Action("matched"),
    )],
    Some(OnMatch::Action("fallback")),
);
matcher.validate().unwrap();

assert_eq!(matcher.evaluate(&"GET").into_action(), Some("matched"));
assert_eq!(matcher.evaluate(&"POST").into_action(), Some("fallback"));
```

## Loading from a config file

Configs are written in canonical protojson — protobuf's own JSON mapping of
`xds.type.matcher.v3.Matcher`. Reading one needs the generated xDS types, so it
lives in `xuma-config` rather than here:

```toml
xuma-config = "0.1.0-alpha.1"
```

```rust,ignore
use xuma_config::convert::load_proto_matcher;
use xuma_config::protojson::parse_matcher_str;

let proto = parse_matcher_str(&resolver, config_json)?;
let matcher = load_proto_matcher(&registry, &actions, &resolver, &proto)?;
```

## Features

| Feature | Description |
|---------|-------------|
| `registry` | Config-driven matcher construction via `RegistryBuilder` |
| `serde` | Serialization support |

## Architecture

x.uma uses hexagonal architecture (ports & adapters):

- **`DataInput<Ctx>`** — domain-specific extraction port (generic over context)
- **`InputMatcher`** — domain-agnostic matching port (non-generic, shareable)
- **`Matcher<Ctx, A>`** — evaluates predicate trees, returns first-match action

Type erasure at the data level (`MatchingData`) means the same `ExactMatcher` works across HTTP, agent hooks, or any custom domain.

## Extension Crates

| Crate | Description |
|-------|-------------|
| `xuma-http` | HTTP route matching (Gateway API compiler) |
| `xuma-config` | Generated config types, xDS Matcher loading, and the key-value domain (`xuma_config::kv`) |
| `xuma-test` | Conformance fixture loader; not published |

## Security

`RegexMatcher` uses the `regex` crate (linear-time, RE2 semantics, ReDoS-safe). Matcher depth is validated at construction (max 32 levels).

## License

MIT OR Apache-2.0
