# Python Quick Start

Build an HTTP route matcher with `xuma`: the Rust engine, bound through PyO3.

## Install

> **Not yet on registries.** No release has been cut, so these packages do not
> resolve yet. Until the first release, clone the repo and run `just build`.
> See the [README](https://github.com/mox-nexus/x.uma#install).

```bash
uv add xuma==0.1.0a1
```

Requires Python 3.12+.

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

`from_config` takes the domain and the same document the CLI read:

```python
import json

import yaml
from xuma import Matcher

# from_config takes canonical protojson as a string, so the YAML becomes JSON.
with open("routes.yaml") as f:
    matcher = Matcher.from_config("http", json.dumps(yaml.safe_load(f)))

# An http context is its headers; the request line is the ":" ones, as in HTTP/2.
found = matcher.match({"headers": {":method": "GET", ":path": "/api/users"}})
assert found.kind == "action"
assert found.action.name == "api_read"

found = matcher.match({"headers": {":method": "DELETE", ":path": "/other"}})
assert found.action.name == "not_found"
assert found.fallback
```

`match` returns an `ActionMatchResult`. Branch on its `kind`:

| `kind` | Meaning |
|---|---|
| `"action"` | A rule matched, or `onNoMatch` applied (`fallback` is then `True`). `action` has its `name`, `type_url` and `config`. |
| `"no_match"` | No rule matched and there is no `onNoMatch`. |
| `"undecided"` | A value marked `required` was absent, so nothing was decided. |

A later version may add a kind, so treat one you do not know as not an action.

## Errors

A config that does not load raises `LoadError`, and a value that is not the
domain's context raises `ContextError`. Both are `ValueError`s with a `reason` to
branch on and a `metadata` dict; the message is for people and may change.

```python
from xuma import LoadError, Matcher

try:
    Matcher.from_config("http", "{}")
except LoadError as error:
    assert error.reason == "DOCUMENT_INVALID"
```

To see why a request matched, call `matcher.trace(context)` with the same value.

## Safety

- **ReDoS protection** -- regex runs in Rust's `regex` crate: linear time, no backtracking.
- **Immutable** -- a compiled matcher cannot be changed after `from_config`.
- **Bounded** -- nesting depth, rule count and pattern length are limited at load, not at evaluation.
- **Missing is not a match** -- a missing header or query parameter makes its predicate `False`. Under `not` that becomes a match, so mark an input `required` when its absence must not decide anything: the result then says `undecided`.

## Next Steps

- [The Matching Pipeline](../concepts/pipeline.md) -- how data flows through the matcher
- [CLI Reference](../reference/cli.md) -- all commands and domains
- [Config Format](../reference/config.md) -- full config schema and type URL tables
- [API Reference](../reference/api.md) -- generated docs for all languages
