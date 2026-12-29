# TypeScript Quick Start

Build an HTTP route matcher with `@mox-labs/xuma`: the Rust engine, compiled to WebAssembly.

## Install

> **Not yet on registries.** No release has been cut, so these packages do not
> resolve yet. Until the first release, clone the repo and run `just build`.
> See the [README](https://github.com/mox-nexus/x.uma#install).

```bash
bun add @mox-labs/xuma@0.1.0-alpha.1
```

Runs in Bun, Node 22 or later, and browsers. The examples here use Bun.

## Write a Config

Create `routes.yaml`:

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

    - predicate:
        singlePredicate:
          input:
            name: path
            typedConfig:
              "@type": type.googleapis.com/xuma.http.v1.PathInput
          valueMatch:
            exact: /health
      onMatch:
        action:
          name: health
          typedConfig:
            "@type": type.googleapis.com/xuma.core.v1.NamedAction
            name: health

onNoMatch:
  action:
    name: not_found
    typedConfig:
      "@type": type.googleapis.com/xuma.core.v1.NamedAction
      name: not_found
```

## Validate with the CLI

```bash
$ xuma check routes.yaml
valid
  domain:    http
  inputs:    xuma.http.v1.MethodInput, xuma.http.v1.PathInput
  actions:   3
  fallback:  yes
```

## Run with the CLI

The context goes in on stdin as JSON, and the result comes out as one line of it:

```bash
$ echo '{"headers": {":method": "GET", ":path": "/api/users"}}' | xuma match routes.yaml
{"action":{"config":{"name":"api_read"},"index":0,"name":"api_read","type_url":"xuma.core.v1.NamedAction"},"fallback":false,"kind":"action"}

$ echo '{"headers": {":method": "DELETE", ":path": "/other"}}' | xuma match routes.yaml
{"action":{"config":{"name":"not_found"},"index":2,"name":"not_found","type_url":"xuma.core.v1.NamedAction"},"fallback":true,"kind":"action"}
```

## Load in Your App

`fromConfig` takes the domain and the same document the CLI read. The package reads protojson,
not YAML: bring your own parser (`bun add js-yaml`).

```typescript
import { strict as assert } from "node:assert";
import init, { Matcher } from "@mox-labs/xuma";
import yaml from "js-yaml";

// The WASM module must be initialised before any class is used.
await init();

// fromConfig takes canonical protojson as a string, so the YAML becomes JSON.
const config = yaml.load(await Bun.file("routes.yaml").text());
const matcher = Matcher.fromConfig("http", JSON.stringify(config));

// An http context is its headers; the request line is the ":" ones, as in HTTP/2.
const read = matcher.match({ headers: { ":method": "GET", ":path": "/api/users" } });
assert.equal(read.kind, "action");
assert.equal(read.action?.name, "api_read");

const other = matcher.match({ headers: { ":method": "DELETE", ":path": "/other" } });
assert.equal(other.action?.name, "not_found");
assert.equal(other.fallback, true);
```

`match` returns an `ActionMatchResult`. Branch on its `kind`:

| `kind` | Meaning |
|---|---|
| `"action"` | A rule matched, or `onNoMatch` applied (`fallback` is then `true`). `action` has its `name`, `type_url` and `config`. |
| `"no_match"` | No rule matched and there is no `onNoMatch`. |
| `"undecided"` | A value marked `required` was absent, so nothing was decided. |

A later version may add a kind, so treat one you do not know as not an action.

### In Node

Node's `fetch` does not read files, so pass the module's bytes to `init`:

```typescript
import { readFile } from "node:fs/promises";
import init, { domains } from "@mox-labs/xuma";

const wasm = new URL("xuma_bg.wasm", import.meta.resolve("@mox-labs/xuma"));
await init({ module_or_path: await readFile(wasm) });
console.log(domains());
```

## Errors

A config that does not load throws an `Error` named `LoadError`, and a value that
is not the domain's context one named `ContextError`. Both have a `reason` to
branch on and a `metadata` object; the message is for people and may change.

```typescript
import { strict as assert } from "node:assert";
import init, { type LoadError, Matcher } from "@mox-labs/xuma";

await init();

try {
  Matcher.fromConfig("http", "{}");
} catch (e) {
  const error = e as LoadError;
  assert.equal(error.name, "LoadError");
  assert.equal(error.reason, "DOCUMENT_INVALID");
}
```

To see why a request matched, call `matcher.trace(context)` with the same value.

## Integration: Bun HTTP Server

<!-- doc-sample: compile -->
```typescript
import init, { Matcher } from "@mox-labs/xuma";
import yaml from "js-yaml";

await init();
const config = yaml.load(await Bun.file("routes.yaml").text());
const matcher = Matcher.fromConfig("http", JSON.stringify(config));

Bun.serve({
  port: 3000,
  fetch(req) {
    const url = new URL(req.url);
    const found = matcher.match({
      headers: {
        ...Object.fromEntries(req.headers),
        ":method": req.method,
        ":path": url.pathname + url.search,
      },
    });
    if (found.kind !== "action" || found.action.name === "not_found") {
      return new Response("Not found", { status: 404 });
    }
    return new Response(found.action.name);
  },
});
```

## Safety

- **ReDoS protection** -- regex runs in Rust's `regex` crate: linear time, no backtracking.
- **Immutable** -- a compiled matcher cannot be changed after `fromConfig`.
- **Bounded** -- nesting depth, rule count and pattern length are limited at load, not at evaluation.
- **Missing is not a match** -- a missing header or query parameter makes its predicate `false`. Under `not` that becomes a match, so mark an input `required` when its absence must not decide anything: the result then says `undecided`.

## Next Steps

- [The Matching Pipeline](../concepts/pipeline.md) -- how data flows through the matcher
- [CLI Reference](../reference/cli.md) -- all commands and domains
- [Config Format](../reference/config.md) -- full config schema and type URL tables
- [API Reference](../reference/api.md) -- generated docs for all languages
