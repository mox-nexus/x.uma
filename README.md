# x.uma

[![Docs](https://img.shields.io/badge/docs-x.uma-4da6ff)](https://mox-nexus.github.io/x.uma/)
[![CI](https://github.com/mox-nexus/x.uma/actions/workflows/ci.yml/badge.svg)](https://github.com/mox-nexus/x.uma/actions/workflows/ci.yml)
[![Docs build](https://github.com/mox-nexus/x.uma/actions/workflows/docs.yml/badge.svg)](https://github.com/mox-nexus/x.uma/actions/workflows/docs.yml)
[![License](https://img.shields.io/badge/license-MIT%2FApache--2.0-blue)](LICENSE-MIT)

> **Alpha (0.1.0-alpha.1)** — API is stabilizing. Expect breaking changes before 1.0.

Match structured data against rule trees. Write the rules once; evaluate them in Rust, Python, or TypeScript and get the same answer every time.

## Install

> **Not yet on registries.** No release has been cut, so `xuma-core` and
> `xuma` do not resolve on crates.io or PyPI yet, nor `@mox-labs/xuma` on npm.
> Build from source until the first release lands.

```bash
git clone https://github.com/mox-nexus/x.uma
cd x.uma
just build          # the engine
just test           # the suites
just docs-dev       # docs + playground on localhost:6200
```

Once released, the runtimes install as:

**Rust** — the engine:
```bash
cargo add xuma-core@0.1.0-alpha.1
cargo add xuma-http@0.1.0-alpha.1
cargo install xuma --version 0.1.0-alpha.1   # the command
```

**Python** — the engine, bound through PyO3:
```bash
uv add xuma==0.1.0a1
```

**TypeScript** — the engine, compiled to WebAssembly:
```bash
bun add @mox-labs/xuma@0.1.0-alpha.1
```

## HTTP route matching — same rules, three languages

**routes.yaml** (one config, all runtimes — canonical protojson):
```yaml
matcherList:
  matchers:
    - predicate:
        andMatcher:
          predicate:
            - singlePredicate:
                input:
                  name: path
                  typedConfig:
                    "@type": type.googleapis.com/xuma.http.v1.PathInput
                valueMatch:
                  prefix: /api
            - singlePredicate:
                input:
                  name: method
                  typedConfig:
                    "@type": type.googleapis.com/xuma.http.v1.MethodInput
                valueMatch:
                  exact: GET
      onMatch:
          action:
            name: api_read
            typedConfig:
              "@type": type.googleapis.com/xuma.core.v1.NamedAction
              name: api_read
onNoMatch:
  action:
    name: not_found
    typedConfig:
      "@type": type.googleapis.com/xuma.core.v1.NamedAction
      name: not_found
```

**Rust:**
```rust,ignore
use xuma_core::prelude::*;
use xuma_http::{register, HttpMessageBuilder};
use xuma_config::{any_resolver::AnyResolverBuilder, convert::convert_matcher, protojson::parse_matcher};

let resolver = AnyResolverBuilder::new()
    .register::<xuma_config::xuma::http::v1::PathInput>("xuma.http.v1.PathInput")
    .register::<xuma_config::xuma::http::v1::MethodInput>("xuma.http.v1.MethodInput")
    .register::<xuma_config::xuma::core::v1::NamedAction>("xuma.core.v1.NamedAction")
    .build();

let registry = register(RegistryBuilder::new()).build();
let doc: serde_json::Value = serde_yaml::from_str(&yaml).unwrap();
let proto = parse_matcher(&resolver, doc).unwrap();
let config = convert_matcher(&proto, &resolver).unwrap();
let matcher = registry.load_typed_matcher(config, &actions).unwrap();

let req = HttpMessageBuilder::new().method("GET").path("/api/users").build();
assert_eq!(matcher.evaluate(&req).into_action(), Some("api_read".to_string()));
```

**Python:**
```python
import json

import yaml
from xuma import Matcher

with open("routes.yaml") as f:
    matcher = Matcher.from_config("http", json.dumps(yaml.safe_load(f)))

found = matcher.match({"headers": {":method": "GET", ":path": "/api/users"}})
assert found.kind == "action"
assert found.action.name == "api_read"

found = matcher.match({"headers": {":method": "DELETE", ":path": "/other"}})
assert found.action.name == "not_found"
assert found.fallback
```

**TypeScript:**
```typescript
import { strict as assert } from "node:assert";
import init, { Matcher } from "@mox-labs/xuma";
import yaml from "js-yaml";

await init();
const config = yaml.load(await Bun.file("routes.yaml").text());
const matcher = Matcher.fromConfig("http", JSON.stringify(config));

const read = matcher.match({ headers: { ":method": "GET", ":path": "/api/users" } });
assert.equal(read.kind, "action");
assert.equal(read.action?.name, "api_read");

const other = matcher.match({ headers: { ":method": "DELETE", ":path": "/other" } });
assert.equal(other.action?.name, "not_found");
assert.equal(other.fallback, true);
```

## How it works

```
Context → DataInput → MatchingData → InputMatcher → bool
           domain-      erased         domain-
           specific                    agnostic
```

`DataInput` extracts a value from your context (an HTTP request, a hook event). `InputMatcher` tests that value. The two halves are separate: an `ExactMatcher` doesn't know whether it's checking an HTTP path or a tool name — it matches data. This is why the same config file works in every runtime: there is one engine, and the bindings hand it the same document.

## Domains

| Domain | Context | Use case |
|--------|---------|----------|
| **HTTP** | Method, path, headers, query | Route matching, gateway policy |
| **Agent** | Any field of a hook payload | What Claude Code and Antigravity may do |
| **Key-value** | Strings, numbers, booleans | Anything else you have as a flat object |

**Agent hooks**: a rule file decides whether a tool call runs, and `xuma` answers in the words of the agent that asked. This one is in the [short form](docs/content/reference/config.md#the-short-form), which `http` configs can use too:
```yaml
domain: agent
host: claude_code
event: tool_call
rules:
  - name: no-force-push
    when:
      payload: { tool_name: Bash, tool_input.command: { contains: git push --force } }
    deny: force pushes rewrite shared history
```
```bash
$ echo '{"hook_event_name":"PreToolUse","tool_name":"Bash","tool_input":{"command":"git push --force"}}' | xuma hook claude_code hooks.yaml
{"hookSpecificOutput":{"hookEventName":"PreToolUse","permissionDecision":"deny","permissionDecisionReason":"force pushes rewrite shared history"}}
```
[Gate an agent's tool call](docs/content/how-to/claude-hook.md) has a stricter rule and shows how to install it.

## Guarantees

| Guarantee | How |
|-----------|-----|
| **No ReDoS** | One regex engine everywhere: Rust's `regex` crate, linear time, no backtracking |
| **Bounded depth** | Max 32 nesting levels, validated at config load — not at evaluation time |
| **Missing is not a match** | A predicate over a missing value is `false`. Under `not` that turns true, as in Envoy; mark the input `required` and a missing value leaves the evaluation undecided instead. |
| **Thread-safe** | `Send + Sync` in Rust; a compiled matcher is immutable in every binding |

The engine and both bindings run the same conformance fixtures in `spec/tests/`.
A binding that disagrees with the engine fails its own build.

## Docs

- **[Playground](https://mox-nexus.github.io/x.uma/playground/)** — build a matcher and watch it evaluate
- **[Getting Started](https://mox-nexus.github.io/x.uma/docs/rust/)** — Rust, Python, TypeScript quick starts
- **[How-to guides](https://mox-nexus.github.io/x.uma/docs/route-by-header/)** — routing, custom inputs, debugging a match
- **[Architecture](https://mox-nexus.github.io/x.uma/docs/architecture/)** — why type erasure sits at the data level
- **[Config Format](https://mox-nexus.github.io/x.uma/docs/config/)** — full schema and type URL reference

## License

MIT OR Apache-2.0
