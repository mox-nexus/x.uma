# x.uma — Cross-Platform Matcher Engine

## What is x.uma?

A matcher engine implementing the xDS Unified Matcher API: one Rust engine,
`rumi`, with bindings for Python and TypeScript, and domains that plug in at
`TypedExtensionConfig`.

### One engine, two bindings

| Package | Language | What it is |
|---------|----------|------------|
| **rumi** | Rust | The engine. Reference implementation. |
| **xuma-crust** | Python | The engine, bound through PyO3 (`rumi/crusts/python/`) |
| **xuma-crust** | TypeScript | The engine, compiled to WebAssembly (`rumi/crusts/wasm/`) |

Until 2026-09-08 the tree also held a pure-Python and a pure-TypeScript
engine, each a complete reimplementation. They were retired under D-051: never decided into existence, they triplicated every spec
change, and with nothing published their removal cost no user anything. The
reasoning is in `DECISIONS.md`; the history is in `git log` before that date.

**Write engine and domain code in `rumi` only.** A binding hands a config
document to the engine and a decision back; it interprets neither.

**Conformance.** The engine and both bindings run `spec/tests/07_protojson/`,
the canonical config suite, through the same reader. `spec/tests/05_http/`
(Gateway API route matches through the domain compiler) runs in rumi, where the
compiler lives. Every fixture carries a required `implementations:` ledger, and
every runner enforces it in **both** directions: a fixture that omits you must
also fail for you, so a stale exception cannot hide a finished migration.

## Design Philosophy: ACES

**A**daptable · **C**omposable · **E**xtensible · **S**oftware

x.uma follows ACES principles using hexagonal architecture (ports & adapters) to achieve **sustainable excellence** — no rewrites needed.

### Architecture

One CORE with ports and adapters around it. The bindings are adapters onto
this core, not copies of it.

```
                    ┌─────────────────────────────────┐
                    │         Domain Adapters         │
                    │ xuma.http xuma.claude xuma.grpc │
                    └───────────────┬─────────────────┘
                                    │
                    ┌───────────────▼─────────────────┐
                    │            PORTS                │
                    │   InputPort       ActionPort    │
                    │  (extract data)  (emit result)  │
                    └───────────────┬─────────────────┘
                                    │
                    ┌───────────────▼─────────────────┐
                    │            CORE                 │
                    │         rumi engine            │
                    │   Matcher · Predicate · Tree    │
                    │      (pure, domain-agnostic)    │
                    └─────────────────────────────────┘
```

### ACES Properties

| Property | Implementation |
|----------|----------------|
| **Adaptable** | New domains plug in without touching core |
| **Composable** | Matchers nest, predicates AND/OR/NOT, trees recurse |
| **Extensible** | `TypedExtensionConfig` is the extension seam |
| **Sustainable** | Core is stable; growth happens at edges |

### The Seam

`TypedExtensionConfig` from xDS is the architectural seam:

```protobuf
message TypedExtensionConfig {
  string name = 1;                       // adapter identifier
  google.protobuf.Any typed_config = 2;  // adapter config
}
```

Every `input` and `action` is a port. Adapters are concrete registered types.

### Extension Namespace: `xuma`

All x.uma extensions use the `xuma` proto package namespace:

```
xuma.core.v1      # Base types, registry
xuma.http.v1      # HTTP matching
xuma.agent.v1     # Agent events (Claude Code, Antigravity)
xuma.claude.v1    # Claude Code hooks, replaced by xuma.agent.v1 (D-075)
xuma.grpc.v1      # gRPC matching
```

Type URLs:
- `type.googleapis.com/xuma.core.v1.MapInput`
- `type.googleapis.com/xuma.http.v1.HeaderInput`
- `type.googleapis.com/xuma.claude.v1.HookContext`

## Project Structure

```
x.uma/
├── proto/
│   ├── xds/                    # upstream (buf dep)
│   └── xuma/                   # x.uma extensions (namespace: xuma.*)
├── spec/
│   └── tests/                  # conformance test fixtures (YAML)
├── rumi/                       # Rust workspace (core + extensions + crusts + proto)
│   ├── crusts/python/          # xuma-crust for PyPI (PyO3)
│   ├── crusts/wasm/            # xuma-crust for npm (wasm-bindgen)
│   └── config/src/gen/         # buf-generated Rust types (prost + prost-serde)
├── buf.gen.yaml                # codegen config (Rust only)
├── docs/
│   ├── content/                # plain Markdown, framework-free
│   └── experience/             # SvelteKit docs site, runs on the wasm crust
└── justfile                    # task orchestration
```

## Roadmap

| Phase | Focus | Status |
|-------|-------|--------|
| 0 | Scaffolding | ✅ Done |
| 1 | Core Traits | ✅ Done |
| 2 | Conformance Fixtures | ✅ Done |
| 2.5 | Extensible MatchingData (`Custom` variant) | ✅ Done |
| 3 | StringMatcher, MatcherTree, RadixTree | ✅ Done |
| 4 | HTTP Domain (ext_proc model) | ✅ Done |
| 5, 6 | Pure Python and pure TypeScript engines | Retired 2026-09-08 (D-051) |
| 7 | xuma-crust: PyO3 Python bindings | ✅ Done |
| 7.5 | Claude domain: trace + HookMatch compiler (a **feature of `rumi-core`**, not a crate) | ✅ Done |
| 8 | xuma-crust: wasm-bindgen TypeScript bindings | ✅ Done |
| 9 | Benchmarks: engine and both bindings | ⚠️ Runs, not guarded |
| 10 | TypedExtensionConfig Registry (`DataInputFactory`, `RegistryBuilder`) | ✅ Done |
| 11 | Test audit (removed 18 ineffective tests → 216 total) | ✅ Done |
| 12 | Proto Alignment: buf codegen, `rumi-config`, `AnyResolver`, xDS Matcher loading | ✅ Done |
| 13 | Config/Registry across all implementations | ✅ Done |
| 14 | Config-path benchmarks: engine and both bindings | ⚠️ Runs, not guarded |
| 15 | Crate restructure + publish prep (0.0.2) | ⚠️ Unverified |
| — | Semantic matching (cosine similarity via `CustomMatchData`) | Planned |

**Status legend.** ✅ Done means **CI executes something that would fail if it
regressed**. ⚠️ Unverified means the work exists but nothing checks it, so the
claim rests on someone's memory. ⚠️ *Runs, not guarded* is the middle case CI
now covers for benchmarks: they are executed on every PR, so one that panics or
measures a vanished API fails — but there is no baseline, so a benchmark that
got 10x slower still passes. It is not ✅ because the legend says *regressed*,
and performance is exactly what a benchmark is supposed to guard.

The general rule, learned the expensive way: **any phase whose subject is
outside CI's reach is unverified by construction.** Phase 12 sat at ✅ for
months while `rumi-config` had never once compiled — nothing ran it, so nothing
could say otherwise. It is ✅ now because CI runs `-p rumi-config` and a codegen
drift check.

What each ⚠️ needs to become ✅:

| Phase | Blocked on |
|---|---|
| ~~7, 8~~ | ~~CI building both crusts~~ — done 2026-08-17; both are built and their 160 tests run on every PR |
| 9, 14 | a committed baseline to compare against. They run in CI (`just bench-smoke` for the engine, `just crust-check` for the bindings), so a broken benchmark fails — but nothing yet fails on a *slower* one, which is the guarantee the ✅ implies |
| 15 | `cargo publish --dry-run` passing without path patching — `PLAN.md` Phase E |

## Current Work

**Public-readiness + mox-branded docsite**

Decisions of record live in [`DECISIONS.md`](DECISIONS.md). Read it before
revisiting anything below.

**The 0.1.0 surface is decided and not yet built** (D-070 to D-073, 2026-11-29):
one `Matcher.from_config(domain, config).match(context)`, a Claude domain that
reads the payload by path or CEL, six crates. Everything below this line that
describes classes, crates or the Claude domain describes the tree as it is, which
those decisions replace.

**Publish status — nothing is published yet.** Names are *chosen, not reserved*.
There are **five** crates: `rumi-core` (library `rumi_core`), `rumi-config`,
`rumi-http`, `rumi-agent`, `rumi-cli`. `rumi-kv` folded into `rumi-config` and
`rumi-proto` became `rumi-config` under D-073. `rumi-agent` (D-075) holds the
`agent` domain and its two host adapters; the CLI and the bindings still run
core's `claude` feature until they move to it. `rumi-cel` and the `xuma`
command crate (D-076) are still to land. `scripts/check-publishable.mjs` derives the list from
`cargo metadata` and fails if the workflow disagrees.

Outside Cargo: `xuma-crust` on PyPI and npm. Checked 2026-08-31 — both are
**unclaimed (404)**, as is `xuma` on both registries. `xuma` has had no
publisher since D-051; it returns as the host-language package over the binding.
The crates.io names could *not* be checked: the registry answered 403, which is
a rejected request, not an absent crate.

Both release workflows are `workflow_dispatch` and have never been run.
`release-crust.yml` published only the PyPI wheel until 2026-09-01, while two
documents told readers to `bun add xuma-crust`; it now has an npm job on OIDC
trusted publishing, which **must be configured on npm before the first run**
(`PLAN.md` E8). README and getting-started pages carry pre-release notes until a
release lands (D-015).

**Docsite** runs on SvelteKit, the cix pattern
(`docs/content/` + `docs/experience/`), register `cix · operator`, brand tokens
from `~/mox/brand/` (D-001 to D-005).

**Playground** is the `/playground` route of the docs app, not a separate
package. Its diagram renders with roughjs, and node sizing has a single source
in `measure.ts` (D-006 to D-009, D-024).

## Tooling

| Concern | Tool |
|---------|------|
| Proto codegen | buf.build |
| Rust | Cargo workspace |
| Python | uv + maturin |
| WASM (optional) | wasm-pack (build target of rumi) |
| Task orchestration | just |
| Conformance tests | YAML fixtures, native runners |

## Reference Implementations

| Implementation | Language | Role |
|----------------|----------|------|
| Envoy | C++ | Original, production-proven |
| rumi | Rust | Our reference |

Envoy source: `~/oss/reference/envoy/source/common/matcher/`

## rumi Type System (Envoy-Inspired)

**Key insight from spike**: Type erasure at the **data level**, not the predicate level.

```rust
// MatchingData — the erased data type (Envoy's MatchingDataType)
pub enum MatchingData { String(String), Int(i64), Bool(bool), Bytes(Vec<u8>), Custom(..) }

// DataInput — domain-specific, generic over context, returns erased type
pub trait DataInput<Ctx>: Send + Sync + Debug {
    fn get(&self, ctx: &Ctx) -> Option<MatchingData>;
}

// InputMatcher — domain-agnostic, NON-GENERIC, shareable across contexts!
pub trait InputMatcher: Send + Sync + Debug {
    fn matches(&self, value: &MatchingData) -> MatchResult;
}

// SinglePredicate — where domain-specific meets domain-agnostic
pub struct SinglePredicate<Ctx> {
    input: Box<dyn DataInput<Ctx>>,
    matcher: Box<dyn InputMatcher>,
}
```

**Why this works:**
- `InputMatcher` is non-generic → same `ExactMatcher` works for HTTP, Claude, test contexts
- No GATs or complex lifetimes needed
- Battle-tested at Google scale (Envoy uses this approach)

## xDS Proto Semantics (Critical)

From official Envoy xDS proto research:

| Concept | xDS Semantics | rumi Implementation |
|---------|---------------|---------------------|
| **OnMatch exclusivity** | `oneof { Matcher matcher = 1; Action action = 2; }` | `enum OnMatch<Ctx, A> { Action(A), Matcher(Box<Matcher>) }` |
| **Nested matcher failure** | If nested matcher returns no-match, parent OnMatch fails | Continue to next field_matcher (no fallback) |
| **on_no_match** | At Matcher level only, not per-OnMatch | `Matcher.on_no_match: Option<OnMatch>` |
| **First-match-wins** | first match wins; `keep_matching` is **deferred, not implemented** | `Matcher::evaluate()` returns the first match. `keep_matching: true` is refused at load with `InvalidConfig`, because accepting and ignoring it would let a config read one way and behave another — see PLAN.md F2 / SF2 |
| **MatcherList vs MatcherTree** | `oneof matcher_type` — a list XOR a tree | `enum MatcherKind<Ctx, A> { List(Vec<FieldMatcher>), Tree(MatcherTree) }`. `on_no_match` lives on `Matcher` only, as in the proto — `MatcherTree` has no fallback field (D-044) |
| **Prefix fall-through** | Envoy 1.35 default: a nested miss under the longest prefix retries the next shorter | `MatcherTree::evaluate` tries every matching prefix longest-first; the trace records each attempt (D-055) |

**Key insight**: OnMatch is EXCLUSIVE — action XOR nested matcher, never both. Making illegal states unrepresentable at the type level.

## Arch-Guild Constraints (Mandatory)

From 13-agent architecture review:

| Constraint | Source | Rationale |
|------------|--------|-----------|
| **ReDoS Protection** | Vector, Taleb | Use Rust `regex` crate only (linear time). No `fancy-regex`. |
| **Depth Limits** | Vector, Taleb | Max 32 levels for nested matchers. Validate at config load. |
| **Type Registry Immutability** | Vector, Lamport | Lock after initialization. No runtime registration. |
| **Send + Sync** | Lamport, Lotfi | All core types must be thread-safe (FFI requirement). |
| **Iterative Evaluation** | Taleb, Dijkstra | No recursive `evaluate()` — use explicit stack (deferred to v0.2). |
| **DataInput None → false** | Dijkstra | `DataInput::get()` returns `Option`; `None` → predicate evaluates to `false`, enforced by the signature (D-061); for a `required` input, `None` → `MatchResult::Undecided`, which stops the evaluation without its fallback (D-069). |
| **No unsafe impl** | Wolf | Let compiler derive Send/Sync — don't add restrictive bounds. |
| **Validate extension points at construction** | Phase 11 review | Extension hooks (e.g., `data_type()`, `supported_types()`) that exist but are never enforced create silent failure modes. Validate compatibility at construction/load time, not evaluation time. |

## Arch-Guild Decision: Matcher Engine, Not Policy Engine

From 8-agent deliberation (2026-02-08). **Verdict: DO NOT expand scope.**

The generic `A` in `Matcher<Ctx, A>` is the fence — core does not know about allow/deny.
Policy lives ABOVE the matcher (Istio pattern), not inside it.

| Rule | Rationale |
|------|-----------|
| **No "Policy" type in core** | The `A` parameter is the composition seam. Core doesn't interpret actions. |
| **Use "matcher engine" in docs** | Not "policy engine". Align vocabulary with what the code actually does. |
| **`NamedMatcher` over `Policy`** | If naming metadata is ever needed, use truthful names (Karman). |
| **Domain compilers own the vocabulary** | `rumi-http` has `HttpRouteMatch`; the `claude` feature of `rumi-core` has `HookMatch`. |
| **Cross-domain = pipeline** | Different `Ctx` types are incomparable. Combine actions, not contexts. |

**Strategic path:** Build domain compilers now. Extract policy abstraction only when a second integration reveals cross-domain pain. The deliberation report is not in the repo; this table is the record of it.

## Domain Compiler Pattern

Each domain adapter provides a **compiler** that transforms user-friendly config into matcher trees:

| Domain | Config Type | Compiler | Output |
|--------|------------|----------|--------|
| HTTP | `HttpRouteMatch` | `compile_route_matches()` | `Matcher<HttpMessage, A>` |
| Claude | `HookMatch` | `compile_hook_matches()` | `Matcher<HookContext, A>` |

The compiler is the "door handle" — it makes the matcher engine usable without manual tree construction.

### Claude Domain Compiler (`rumi-core`, feature = "claude")

Its types, parallel to rumi-http's gateway:
- `HookMatch` — match conditions for Claude Code hook events
- `HookMatchExt` — extension trait for compile convenience
- `compile_hook_matches()` — transforms `HookMatch` configs into `Matcher<HookContext, A>`
- `evaluate_with_trace()` — returns the decision AND the path through the matcher tree

## rumi Crate Structure

Workspace with core + extension crates:

```
rumi/
├── Cargo.toml          # Workspace manifest
├── core/               # Core engine (package: rumi-core, library: rumi_core) ▲
│   ├── Cargo.toml
│   └── src/
│       ├── lib.rs
│       ├── matcher.rs, predicate.rs, ...
│       └── claude/     # Claude Code hooks (feature = "claude")
├── config/             # Config types, loading, the kv domain (package: rumi-config) ▲
│   ├── Cargo.toml
│   └── src/
│       ├── lib.rs              # Module tree for generated types
│       ├── any_resolver.rs     # google.protobuf.Any → TypedExtensionConfig bridge
│       ├── convert.rs          # Proto Matcher → MatcherIr conversion
│       ├── domain.rs           # A domain as one value: load, match, trace (D-070)
│       ├── kv.rs               # The key-value domain (xuma.core.v1.MapInput)
│       └── gen/                # buf-generated prost + prost-serde code
├── ext/
│   ├── http/           # rumi-http (HTTP matching) ▲
│   ├── agent/          # rumi-agent (agent events; claude_code and antigravity adapters) ▲
│   └── test/           # rumi-test (conformance harness)
├── cli/                # rumi-cli — binary `rumi` ▲
├── docs-tests/         # compiles the Rust blocks in docs/content
└── crusts/             # Language bindings (🦀 crustacean → crusty)
    ├── python/         # PyO3 → xuma-crust wheel on PyPI (maturin)
    └── wasm/           # wasm-bindgen → xuma-crust on npm (wasm-pack)
```

**▲ marks the five crates published to crates.io**, in dependency order:
`rumi-core` → `rumi-config` → `rumi-http` → `rumi-agent` → `rumi-cli`. That is the
order `release.yml` uses and `scripts/check-publishable.mjs` enforces.

The rest are `publish = false` *as Cargo crates*, which is not the same as
unpublished: both crusts ship to PyPI and npm through `release-crust.yml` and
`wasm-pack`. 

**Extension pattern:** Claude is a feature, HTTP is a separate crate:

```toml
[dependencies]
rumi-core = { version = "0.0.2", features = ["claude"] }
rumi-http = "0.0.2"
```

```rust
use rumi_core::prelude::*;
use rumi_core::claude::{HookContext, HookMatchExt};
use rumi_http::{HeaderInput, HttpMessage};
```

## Craft Judgment

Principles distilled from 13 elite Rust codebases. Each prevents a form of self-deception about quality. The evidence base is not in the repo; the `rust-mastery` skill carries what survived of it.

| Principle | What You're Fooling Yourself About | Test |
|-----------|-----------------------------------|------|
| **Measure Before Optimizing** | "This will be faster" — but you haven't profiled | Is there benchmark evidence? |
| **Config Format Is Frozen** | "We can iterate" — but every user's config and three runtimes consume it | Does this change what `from_config` accepts? |
| **Foundation Crates Migrate Last** | "It's just a version bump" — but it cascades everywhere | Does this change a dep in `rumi/core/Cargo.toml`? |
| **Protocol Obligations Over Convenience** | "This shortcut is safe" — but it violates an invariant | Does this skip validate, reorder eval, or bypass None→false? |
| **Hold Position Until Evidence** | "Let's add this now" — but no second integration demands it | Is there concrete evidence, or is this speculative? |
| **Reversions Encode Wisdom** | "I'll push through" — but the architecture is pushing back | Did you try, discover it doesn't fit, and document why? |
| **Boring Code Wins** | "This is clever" — but clever breaks under maintenance | Would `Arc<Mutex<Vec>>` work here instead? |

### Anti-Patterns (From Research)

| Don't | Why | Source |
|-------|-----|--------|
| Add utility crate deps to the core | Every core dependency is supply-chain risk and build time that each consumer pays; hand-write what is small | ripgrep, hyper |
| Expand the protojson schema after shipping | Schema, type URLs and FFI shape freeze at publish (D-053); `MatcherIr` is internal and does not | rust-analyzer |
| Optimize without benchmarking | Bottleneck is rarely where you think | ripgrep, all 13 |
| Add `&mut self` to core traits | Breaks `Arc<T>` wrapper algebra, breaks FFI | hyper, tower |
| Test at the abstraction level | Mock the boundary (registry, FFI), not the abstraction | aya |
| Eagerly optimize the framework layer | Don't be clever with Registry — build once, use forever | rust-analyzer |

---

## Working Conventions

### A self-correction is a claim, and needs its own verification

**When you correct yourself, the correction does not ship on your word. Hand it
to the `mrwolf` agent as a skeptic and have it verified by execution before it
reaches the user or the repo.**

**Why.** On 2026-08-23 the corrections in this repo turned out to be as
unreliable as the claims they replaced, and they failed the *same way twice*:

- Told the maintainer `Matcher::new` had "100+ call sites" and used that number
  to decline a rename. The pattern also matched `FieldMatcher::new`,
  `ExactMatcher::new`, `StringMatcher::new` — 159 raw hits against 51 real ones.
- Corrected it, then hours later ran a second sweep with the same defect (no
  word boundary), read the over-matched output, and nearly repeated the error.
- Claimed "nothing compiles a code sample in `docs/content` in any language",
  built an argument on it, and told the maintainer the repo had been declared
  ready on a false basis. The grep had *errored* — a bad `--include` glob — and
  the empty output was read as a finding. `rumi-docs-tests` had been compiling
  the Rust blocks since PR #26.

The pattern is specific and worth naming: **a correction feels like diligence,
so it gets less scrutiny than the claim it replaces.** It arrives with the
emotional weight of having caught something, and that weight substitutes for
evidence. Two of the three above were *false negatives from a broken command* —
the tool reported nothing and "nothing" was taken as an answer rather than as a
result needing a control.

**How.** State the correction, then have `mrwolf` verify it as a skeptic: it
must execute something, not read adjacent code, and it must be free to return
"your correction is also wrong." Only then does it go in `PLAN.md`,
`DECISIONS.md`, or a message to the maintainer.

This applies hardest to **claims that something does not exist**. A grep that
finds nothing and a grep that failed to run are indistinguishable in the
output, and this repo's whole release cycle has been about removing claims that
outran their evidence.

### Scratch Directory

`scratch/` is for session notes, research synthesis, and working documents.

### Conformance Tests

The fixture suite is the source of truth for correctness — which is exactly
why it has to be right. `http_empty_routes_matches_all` required every
implementation to treat an empty route list as a catch-all, so a fail-open was
a *contract the suite enforced* and each implementation was conformant by
failing open (D-050). When a fixture and a security property disagree, the
fixture is the thing that is wrong.

Coverage is deliberate rather than accidental: `07_protojson/` runs in the
engine and both bindings; `05_http/` runs in rumi, which has the Gateway API
compiler. Every fixture carries a required `implementations:` ledger and every
runner enforces it in both directions. Until 2026-08-31 `05_http/` had neither
a ledger nor a rumi runner, which is how the fixture above got to require a
fail-open of everyone while the reference implementation was not reading the
file that said so.

### Session Start

On new session, read `PLAN.md` top to bottom and confirm understanding with the user before proceeding. It carries the current milestone state, the open findings, and the skills to load first.

`reference/` holds the evidence `PLAN.md` and `DECISIONS.md` cite — the security review and recovered design prior art. Both are tracked; `scratch/` is not.

### Development Workflow

1. **Write fixture first** (conformance-driven development)
2. **Implement to pass fixture**
3. **Benchmark** (catch regressions early)
4. Use `just build`, `just test`, `just lint` for common tasks

### Code Quality Principles

1. **Always fix, never skip** — when lints/checks fail, fix immediately. Don't ask whether to skip.
2. **clippy --fix then fmt** — always run both in sequence before committing:
   ```bash
   cargo clippy --fix --allow-dirty --manifest-path rumi/Cargo.toml -- -W clippy::pedantic
   cargo fmt --manifest-path rumi/Cargo.toml --all
   ```
3. **CI is the gate** — there is no pre-commit hook. Before opening a pull request, run
   `set -o pipefail; just ci`, which runs everything CI runs.

### Project skills

Load `maintainer` at the start of any task. Load `design-mastery` before changing anything
that freezes at publish, `rust-mastery` before writing Rust or touching a binding, and
`protocol-mastery` before touching proto, buf or config loading. The `constraint-auditor`
agent (`/audit`) reviews a branch against the engine's obligations before merge.
