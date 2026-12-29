# Security

## Reporting

Report vulnerabilities through [GitHub Security
Advisories](https://github.com/mox-nexus/x.uma/security/advisories/new). Please
do not open a public issue for anything exploitable.

Fixes go into the newest version. While x.uma is a prerelease, no older version
is patched.

## Checking what you installed

Every release is built and uploaded by `release.yml` in this repository, from
`main`. A new version reaches `main` only as a pull request that passed every
check, and the upload uses no stored registry token. The first version is the exception: the crates and the npm package at
`0.1.0-alpha.1` were uploaded by hand, because neither registry accepts this
setup for a package that does not exist yet, so they carry no proof of origin.

- **`xuma` binaries**: `gh attestation verify <file> -R mox-nexus/x.uma`
- **PyPI**: each file's page shows the workflow that built it
- **npm**, from the second version: `npm audit signatures`

## What x.uma is, for threat-modelling purposes

x.uma is an embedded matcher engine. It **never opens a socket** — no xDS
client, no subscription, no transport of its own. Config reaches it either from
a file a human wrote or from a host's own xDS client, and the host owns the
transport entirely.

That means the attack surface is narrow and specific:

- **Config is untrusted input.** It may arrive from a control plane, so it must
  be treated as adversarial even though it looks like local configuration.
- **Matched data is untrusted input.** Headers, paths, tool arguments.
- **The engine can gate agent actions.** `xuma hook` decides whether an
  agent's tool call proceeds, so a matcher that fails open is an agent
  safety problem, not only a correctness one.

## The resource-limit model

This is the part consumers must reason about, because it determines what a
hostile config can cost you.

**Limits belong to the type that holds the resource, not to the config loader.**
Every constructor that compiles a pattern enforces its own limit, so the
registry, both domain compilers, the FFI bindings and direct construction all
inherit the same guarantees. A limit enforced only in a loader is advisory to
every other caller — that was a real defect, and it let a domain compiler accept
an 8 MB pattern against an 8 KB limit.

| Limit | Value | Bounds | Enforced by |
|---|---|---|---|
| `MAX_DEPTH` | 32 | nested matcher depth | `Matcher::validate()` |
| `MAX_PREDICATES_PER_EVALUATION` | 256 | predicates one evaluation can reach: all of a list's rules, one tree entry or one chain of prefixes | `Matcher::validate()` |
| `MAX_TREE_ENTRIES` | 65,536 | entries in one tree | `Matcher::validate()` |
| `MAX_PATTERN_LENGTH` | 8192 | a literal match pattern | `StringMatchSpec` constructor |
| `MAX_REGEX_PATTERN_LENGTH` | 4096 | a regex pattern's source | `StringMatchSpec` constructor |
| `MAX_DOCUMENT_PREDICATES` | 65,536 | predicates in one document, across nesting and tree entries | the registry as it loads |
| `MAX_REGEXES` | 64 | compiled regexes in one document | the registry as it loads |
| `REGEX_SIZE_LIMIT`, `REGEX_DFA_SIZE_LIMIT` | 1 MiB each | one regex's program and its per-thread DFA cache | `RegexBuilder`, so regex memory is count × 2 MiB |
| CEL expression | 8,192 bytes, 32 levels | one expression's source and its nesting | `CelMatcher` constructor |
| CEL `MAX_ITERATIONS` | 1,000 | loop iterations in one evaluation of one expression, nested loops included | the CEL interpreter |
| `MAX_DOCUMENT_BYTES` | 1 MiB | a config document, before parsing | every reader: the `xuma` command and both bindings |
| config nesting | 128 | JSON/YAML object depth before a matcher exists | both parsers, and the protojson walk |

The two width limits are not enforced in the config loader alone: every
compiler in both domains calls `validate()` before returning a matcher. A
matcher assembled by hand from `Matcher::list` carries the limits only once the
caller runs `validate()`.

**Empty identifiers are rejected at construction.** A header name, query
parameter name, tool argument name or map key says *where* to read a value.
Empty, it reads nothing, so the predicate is false and a rule keyed on it stops
firing — a deny rule that never denies. proto3 cannot express "required", so the
schema cannot carry this; the constructor does.

**Regex is linear-time.** The engine uses Rust's `regex` crate, and both
bindings run that engine. It cannot backtrack, so evaluation cost is bounded by
input length.

**Compile cost is bounded separately**, because pattern *length* does not bound
it. Compiled program size grows as the product of nested repetition counts, so
the twenty characters of `((a{100}){100}){100}` describe a very large program.
`REGEX_SIZE_LIMIT` refuses it at compile time.

**A CEL expression cannot multiply a value.** Nothing inside a loop may build
one: `map`, `+` and any list or map that is not all literals are refused there
when the config loads, and a loop runs over a part of the payload, not over
something computed. A value is then at most the expression's length times the
payload's size in memory, which can be thirty times its size as JSON.

**Time is bounded, but not small.** An evaluation costs at most its iterations
times the expression's length times the payload's size, and for `matches` times
the compiled size of the regex too. Most regexes are far below that. One with a
large counted repetition is not: `[ab]*a[ab]{2000}c` took 0.1 s on 10 kB of
text, so a list of 300 such texts would take about half a minute, and both agent
hosts read a hook that times out as permission. Keep counted repetitions small,
and cap the payload where you can.

### Known gaps

Stated plainly, because a limit table that omits what it does not cover reads as
a stronger guarantee than it is.

- **Evaluation is recursive**, with `MAX_DEPTH` holding the line rather than an
  explicit stack. What actually prevents config-borne stack exhaustion today is
  the parsers' own recursion limit, not `MAX_DEPTH`. Measured: `serde_json`
  rejects a document at 128 levels of nesting and `serde_yaml` at 129, so
  neither front end can hand a deeper document to anything downstream.
- **A hand-assembled matcher is unvalidated** until the caller runs
  `validate()`, as described above.

## Controls that are load-bearing

Named so they are not removed by someone who does not know what they hold up.

1. `serde`'s recursion limit — the real defence against config-borne
   stack exhaustion. Changing deserializer, or calling
   `disable_recursion_limit()`, removes it silently.
2. `serde_yaml` rejects YAML alias bombs. Whatever replaces it must be re-tested
   for this; the crate is archived upstream and a migration is planned. It
   takes seconds to refuse YAML nested tens of thousands deep, within the size
   limit. Only the `xuma` command reads YAML, from a file its user names.
3. `REGEX_SIZE_LIMIT` and `REGEX_DFA_SIZE_LIMIT`, set on `RegexBuilder` — the
   only caps on a single compiled regex.
4. `AnyResolver` is a closed-world allowlist with decoders monomorphised at
   registration. There is no reflective type lookup, so the classic
   polymorphic-deserialization attack is absent by construction.
6. The loader refuses a field the schema does not define. Without that, a
   typo'd field in a deny rule would load and never fire.
7. Zero `unsafe` in the entire tree.
8. No `panic = "abort"` in any profile, so PyO3's `catch_unwind` works and Rust
   panics surface as `PanicException` rather than unwinding into CPython. `xuma
   hook` catches a panic too, and answers it as the agent host's refusal.

## Scope

The docs site has no URL-seeded state, so its playground is self-inflicted-only.
**If a share-link or rule-export feature ships, this needs re-auditing** — the
graph renderer parses config without going through the loader and inherits no
limits.

## What is checked automatically

On every pull request, on `main`, and daily:

- **Dependencies.** `cargo deny` fails on a Rust crate that is vulnerable,
  unsound, unmaintained or yanked, or that comes from anywhere but crates.io.
  Each exception is in `crates/deny.toml` with its reason.
- **Workflows.** `zizmor` fails on an action not pinned to a commit, on a token
  with more access than its job needs, and on script injection.

A clean result is not the same as safe: it says nothing about a flaw nobody has
reported, or a crate few people have looked at.
