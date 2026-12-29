# Architecture

x.uma makes one bet: the boundary between "what data do I have?" and "how do I match it?" is the most valuable seam in a matcher engine.

## The Bet

Every matcher engine faces a choice. Couple the matching logic to the domain, and you get performance and simplicity — but you rebuild the engine for every new domain. Decouple them, and you get reuse — but you pay in abstraction tax and runtime indirection.

x.uma's answer: erase the type at the **data level**, not the matcher level. One `ExactMatcher` works for HTTP paths, Claude Code tool names, gRPC service identifiers, and types that don't exist yet.

```text
Context (your data)
    ↓
DataInput.get()          ← knows your type, returns erased data
    ↓
Option<MatchingData>     ← string | int | bool | bytes, or absent
    ↓
InputMatcher.matches()   ← doesn't know your type, doesn't need to
    ↓
bool
```

The split happens at `MatchingData`. Above it, domain-specific code that knows about `HttpMessage` or `AgentContext`. Below it, domain-agnostic matchers that work with primitives. This is the seam.

## Why This Works

The insight comes from Envoy, where it runs at Google scale. Envoy's xDS Unified Matcher API uses the same split — domain-specific inputs feed type-erased data into generic matchers. x.uma implements these semantics once, in Rust, and binds that engine to Python and TypeScript.

What the seam buys:

**Write a matcher once, use it everywhere.** `PrefixMatcher("/api")` matches HTTP paths, event source URIs, file paths — anything that produces a string through `MatchingData`. Five string matchers (`Exact`, `Prefix`, `Suffix`, `Contains`, `Regex`) cover most matching needs across all domains.

**Add a domain without touching core.** HTTP matching, agent hooks, and the key-value domain all plug in by implementing `DataInput` — a single method that extracts a value from the context. The core engine never changes.

**Share config across languages.** The same protojson document loads in the CLI, the Python binding and the TypeScript binding and produces the same decision, because one engine reads it in all three.

## The Shape

```text
┌─────────────────────────────────────────┐
│           Domain Adapters               │
│   xuma.http    xuma.agent     xuma.core │
│   (DataInput implementations)           │
└──────────────────┬──────────────────────┘
                   │  get() → MatchingData
                   ↓
┌──────────────────▼──────────────────────┐
│           Core Engine                   │
│   Matcher · Predicate · InputMatcher    │
│   (domain-agnostic, immutable)          │
└─────────────────────────────────────────┘
```

Two ports define the boundary:

| Port | Direction | Generic? | You implement |
|------|-----------|----------|---------------|
| **DataInput** | Domain → Core | Yes (knows `Ctx`) | One per field you want to match |
| **InputMatcher** | Core → bool | No (knows `MatchingData`) | Rarely — five ship with x.uma |

Domain adapters implement `DataInput`. The core ships `InputMatcher` implementations. `SinglePredicate` wires one to the other.

## ACES

The architecture follows four properties:

**Adaptable.** New domains plug in without modifying core. HTTP matching didn't require changes to the predicate engine. Agent hooks didn't require changes to HTTP matching. Each domain is independent.

**Composable.** Predicates compose with AND, OR, NOT. Matchers nest up to 32 levels deep. A matcher's action can be another matcher, creating trees of arbitrary complexity from simple building blocks.

**Extensible.** `TypedExtensionConfig` from the xDS protobuf spec is the extension seam. Every input and action is identified by a type URL (`xuma.http.v1.PathInput`, `xuma.agent.v1.FieldInput`). New types register without modifying existing ones.

**Sustainable.** Core is stable. Growth happens at the edges. Adding a domain means adding `DataInput` implementations and a compiler — not touching `Matcher`, `Predicate`, or `InputMatcher`. The architecture sustains extension without rewrites.

## What Core Owns

The core engine, `xuma-core`, provides:

- **Matcher** — first-match-wins evaluation over a list of field matchers
- **Predicate** — Boolean tree (Single, And, Or, Not) with short-circuit evaluation
- **SinglePredicate** — pairs a `DataInput` with an `InputMatcher`
- **MatchingData** — the type-erased bridge (`string | int | bool | bytes`); absence is `None`, never a value
- **TreeLookup** — picks entries of a `matcherTree` by a rule of its own; `Int64RangeLookup` is built in
- **InputMatcher** — five string matchers, `BoolMatcher` and `Int64Matcher`
- **OnMatch** — action XOR nested matcher (illegal states unrepresentable)
- **Depth, width and budget limits** — MAX_DEPTH=32, MAX_PREDICATES_PER_EVALUATION=256 on the worst path, MAX_DOCUMENT_PREDICATES=65,536 and MAX_REGEXES=64 per document
- **Registry** — immutable type registry for config-driven construction
- **Trace** — step-by-step evaluation debugging

Core does not own domain knowledge. It does not know what an HTTP request is, what an agent hook is, or what your custom context type contains. It matches erased values.

## What Domains Own

Each domain provides:

- **Context type** — `HttpMessage`, `AgentContext`, your type
- **DataInput implementations** — extractors for each matchable field
- **Compiler** — transforms domain-specific config into matcher trees
- **Registry function** — registers domain inputs with the type registry

The compiler is the user-facing API. Instead of manually constructing predicate trees, you write:

```rust,ignore
// HTTP: Gateway API config → matcher
let matcher = compile_route_matches(&routes, "allowed", Some("denied"))?;
```

Compilers are syntactic sugar over the core engine. They produce the same `Matcher<Ctx, A>` you'd build by hand.

## Matcher Engine, Not Policy Engine

x.uma is a matcher engine. It finds the first matching rule and returns an action. It does not interpret that action.

The generic `A` in `Matcher<Ctx, A>` is the boundary. `A` can be a string, an enum, a struct — anything. Core never inspects it. Whether `"allow"` means permit and `"deny"` means block is your concern, not the engine's.

Policy (allow/deny, rate limits, routing decisions) lives **above** the matcher. This is the Istio pattern — the data plane matches, the control plane decides. x.uma is the data plane.

This means x.uma doesn't compete with OPA or Cedar. It complements them. Use x.uma for fast, structured matching. Use a policy engine for policy logic that operates on the match result.

## Two Construction Paths

Matchers can be built two ways:

**Compiler path** — domain-specific DSL produces matchers directly. Ergonomic, type-safe, no serialization overhead.

```rust
# fn main() -> Result<(), Box<dyn std::error::Error>> {
use xuma_http::{compile_route_matches, HttpPathMatch, HttpRouteMatch};

let routes = vec![HttpRouteMatch {
    path: Some(HttpPathMatch::PathPrefix { value: "/api".into() }),
    method: Some("GET".into()),
    ..Default::default()
}];
let matcher = compile_route_matches(&routes, "api", Some("not_found"))?;
# let _ = matcher;
# Ok(())
# }
```

**Config path** — JSON/YAML config loaded through the registry. Portable across languages, storable, versionable.

```json
{
  "matcherList": {
    "matchers": [{
      "predicate": {
        "singlePredicate": {
          "input": { "name": "method", "typedConfig": { "@type": "type.googleapis.com/xuma.core.v1.MapInput", "key": "method" } },
          "valueMatch": { "exact": "GET" }
        }
      },
      "onMatch": {
        "action": { "name": "route-get", "typedConfig": { "@type": "type.googleapis.com/xuma.core.v1.NamedAction", "name": "route-get" } }
      }
    }]
  },
  "onNoMatch": {
    "action": { "name": "fallback", "typedConfig": { "@type": "type.googleapis.com/xuma.core.v1.NamedAction", "name": "fallback" } }
  }
}
```

Both paths produce the same `Matcher`. The compiler path is for programmatic construction. The config path is for declarative, cross-language use.

## One Engine, Two Bindings

| Package | Language | What it is |
|---------|----------|------------|
| **xuma-core** | Rust | The engine. Reference implementation. |
| **xuma** | Python | The engine, bound through PyO3 |
| **xuma** | TypeScript | The engine, compiled to WebAssembly |

All three read the same config document and pass the same conformance suite,
`spec/tests/07_protojson/`. The bindings do not reimplement anything: a
binding's job is to hand the document to the engine and hand the decision
back, and the suite exists to prove that nothing changes on the way through.
`spec/tests/05_http/`, the Gateway API compiler suite, runs in Rust, which is
where the compiler lives.

## Next

- [The Matching Pipeline](../concepts/pipeline.md) — how data flows through evaluation
- [Type Erasure and Ports](../concepts/type-erasure.md) — the technical details of the seam
