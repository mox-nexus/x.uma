# The xuma command

`xuma` runs a config from a shell and answers an agent host's hook with one. It
reads the same configs as the Python and TypeScript packages, through the same
engine.

## Installation

```bash
cargo install --path crates/cli
```

## Commands

| Command | What it does |
|---|---|
| `xuma match <config>` | Match the JSON context on stdin and print the result |
| `xuma hook <agent-host> <config>` | Answer the agent host's hook payload on stdin |
| `xuma check <config>` | Say whether a config loads, and what it reads |
| `xuma info [domain]` | List the types a config may name |
| `xuma skill` | Print how to write a config, for a coding agent to read |
| `xuma help` | Print the usage |

A config is a file in YAML or JSON. A `.json` file is read as JSON and any
other as YAML. See [Config Format](config.md) for the schema.

## Domains

A config belongs to one domain, and the types it names say which. Types from
two domains in one config are an error. A config that names no type of its own,
such as one with an empty rule list, needs `--domain`.

| Domain | Context |
|---|---|
| `kv` | An object of strings, numbers and booleans |
| `http` | `{"headers": {...}}`, with the request line as `:method`, `:path`, `:authority` and `:scheme` |
| `agent` | `{"host": ..., "event": ..., "payload": {"<agent host>": {...}}}` |

## match

```bash
$ echo '{"headers": {":method": "GET", ":path": "/api/users"}}' | xuma match routes.yaml
{"action":{"config":{"name":"api_read"},"index":0,"name":"api_read","type_url":"xuma.core.v1.NamedAction"},"fallback":false,"kind":"action"}
```

The result is one line of JSON, the same object that `match` returns in the
[bindings](api.md):

| Field | Meaning |
|---|---|
| `kind` | `action`, `no_match`, or `undecided` when a value the rules require is absent |
| `action` | The action's `index`, `name`, `type_url` and `config`, or null |
| `fallback` | Whether the action came from an `onNoMatch`, at any level, or `otherwise` |

| Exit code | Meaning |
|---|---|
| 0 | The result is an action |
| 1 | The rules were evaluated and the result is not an action |
| 2 | The rules could not be evaluated. Nothing is on stdout and stderr says why |

`match` does not read what an action means: a `deny` exits 0, because it is an
action. To gate an agent, use `hook`.

## hook

```bash
xuma hook claude_code /absolute/path/to/hooks.yaml
```

`hook` reads the payload that the agent host sends its hooks, and answers in
that agent host's own output and exit codes. The agent hosts are `claude_code`
and `antigravity`. The name is required, because a guess that was wrong would
answer in words the agent host does not understand. If the config names a
different `host`, every tool call is refused.

If a tool call cannot be decided, for want of a config included, the answer is
that agent host's refusal. [Gate an agent's tool call](../how-to/claude-hook.md) shows how to
install one.

## check

```bash
$ xuma check routes.yaml
valid
  domain:    http
  inputs:    xuma.http.v1.MethodInput, xuma.http.v1.PathInput
  actions:   3
  fallback:  yes
```

`check` exits 0 if the config loads and 2 if it does not. Loading finds unknown
types and fields, bad patterns, a matcher that cannot compare what its input
reads, and configs over a [resource limit](../explain/security.md).

## info

```bash
$ xuma info kv
kv
  inputs:
    xuma.core.v1.MapInput
  matchers:
    xds.type.matcher.v3.ListStringMatcher
    xuma.core.v1.BoolMatcher
    xuma.core.v1.Int64Matcher
  tree matchers:
    xds.type.matcher.v3.Int64RangeMatcher
  actions:
    xuma.core.v1.NamedAction
```

## schema

```bash
xuma schema agent > agent.schema.json
```

`schema` prints a JSON Schema for a domain's
[short form](config.md#the-short-form). Every config that loads is valid against
it. Some that are valid do not load, such as one with a bad pattern, so run
`check` as well. `kv` has no short form.

## Options

| Option | For | Meaning |
|---|---|---|
| `--domain <name>` | `match`, `check` | The domain, if the config does not say |
| `--trace` | `match`, `hook` | Print what each rule read and did, on stderr. Stdout and the exit code do not change |
| `--version` | | Print the version |

Errors go to stderr as `error: REASON: message`. The reasons are the ones the
bindings raise. The message is for people and can change, as can the text of a
trace.
