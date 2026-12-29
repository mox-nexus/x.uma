# @mox-labs/xuma

The [x.uma](https://github.com/mox-nexus/x.uma) matcher engine for TypeScript and
JavaScript: load rules written as an xDS `Matcher`, then match a context against
them. It is the Rust engine compiled to WebAssembly, held to the same conformance
suite as every other x.uma package.

```bash
bun add @mox-labs/xuma
```

## Use

Call `init()` once before anything else; it loads the WebAssembly module.

`fromConfig` takes canonical protojson as a **string**. If your config is YAML,
parse it and re-serialise.

```typescript
import { strict as assert } from "node:assert";
import init, { Matcher } from "@mox-labs/xuma";

await init();

const CONFIG = JSON.stringify({
  matcherList: {
    matchers: [{
      predicate: {
        singlePredicate: {
          input: {
            name: "path",
            typedConfig: { "@type": "type.googleapis.com/xuma.http.v1.PathInput" },
          },
          valueMatch: { prefix: "/api" },
        },
      },
      onMatch: {
        action: {
          name: "api",
          typedConfig: {
            "@type": "type.googleapis.com/xuma.core.v1.NamedAction",
            name: "api",
          },
        },
      },
    }],
  },
});

const matcher = Matcher.fromConfig("http", CONFIG);

const found = matcher.match({ headers: { ":method": "GET", ":path": "/api/users" } });
assert.equal(found.kind, "action");
assert.equal(found.action?.name, "api");

assert.equal(matcher.match({ headers: { ":path": "/other" } }).kind, "no_match");
```

There are three domains, each with its own context:

| Domain | Context |
|---|---|
| `kv` | `{name: value}`, each value a string, number or boolean |
| `http` | `{headers: {...}}`, with `:method`, `:path`, `:authority` and `:scheme` beside the request headers |
| `agent` | `{host, event, payload: {[host]: ...}}`, a tool call from Claude Code or Antigravity |

## In Node

Node's `fetch` does not read files, so pass the module's bytes to `init`:

```typescript
import { readFile } from "node:fs/promises";
import init, { domains } from "@mox-labs/xuma";

const wasm = new URL("xuma_bg.wasm", import.meta.resolve("@mox-labs/xuma"));
await init({ module_or_path: await readFile(wasm) });
console.log(domains());
```

## Security

Regex goes through Rust's `regex` crate: linear time, no backtracking, so a
pattern cannot be turned into a denial of service. Pattern length, matcher depth
and the work of one match are bounded when the config loads.

Documentation: https://mox-nexus.github.io/x.uma/

License: MIT OR Apache-2.0
