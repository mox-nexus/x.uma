# xuma

The [x.uma](https://github.com/mox-nexus/x.uma) matcher
engine for Python: load rules written as an xDS `Matcher`, then match a context
against them. It is the Rust engine in a wheel, held to the same conformance
suite as every other x.uma package.

```bash
uv add xuma
```

`from_config` takes canonical protojson — the same document every x.uma
implementation reads. If your config is YAML, load it and re-serialise
(`json.dumps(yaml.safe_load(...))`).

```python
from xuma import Matcher

CONFIG = """
{
  "matcherList": {
    "matchers": [{
      "predicate": {
        "singlePredicate": {
          "input": {
            "name": "path",
            "typedConfig": {"@type": "type.googleapis.com/xuma.http.v1.PathInput"}
          },
          "valueMatch": {"prefix": "/api"}
        }
      },
      "onMatch": {
        "action": {
          "name": "api",
          "typedConfig": {
            "@type": "type.googleapis.com/xuma.core.v1.NamedAction",
            "name": "api"
          }
        }
      }
    }]
  }
}
"""

matcher = Matcher.from_config("http", CONFIG)

found = matcher.match({"headers": {":method": "GET", ":path": "/api/users"}})
assert found.kind == "action"
assert found.action.name == "api"

assert matcher.match({"headers": {":path": "/other"}}).kind == "no_match"
```

There are three domains, each with its own context:

| Domain | Context |
|---|---|
| `kv` | `{name: value}`, each value a string, number or boolean |
| `http` | `{"headers": {...}}`, with `:method`, `:path`, `:authority` and `:scheme` beside the request headers |
| `agent` | `{"host": ..., "event": ..., "payload": {host: ...}}`, a tool call from Claude Code or Antigravity |

A matcher is immutable and safe to share between threads.

Documentation: https://mox-nexus.github.io/x.uma/

License: MIT OR Apache-2.0
