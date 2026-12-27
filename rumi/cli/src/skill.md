---
name: xuma
description: >
  This skill should be used when the user asks to "write a matcher config",
  "match a request", "route by header", "gate a tool call", "write a Claude
  Code hook", "write an Antigravity hook", "why did this rule match", "debug a
  matcher" or "validate this config", or mentions xDS matchers or x.uma.
---

# xuma

A matcher engine. A config holds rules, a context is the one thing to decide
about, and the result is the action of the first rule that matches. The same
config gives the same result in Rust, Python and TypeScript.

## How a match works

1. Rules are tried in order. The first that matches wins.
2. A rule reads one value from the context with an **input** and compares it.
3. A value that is absent does not match. That is not an error, so a rule that
   does nothing usually read a name the context does not have.
4. If no rule matches, `onNoMatch` gives the action. Without it there is none.
5. An input marked `required` whose value is absent makes the whole result
   `undecided`: no rule and no `onNoMatch`. Use it under `notMatcher`, where an
   absent value would otherwise turn into a match.

## Domains

A domain is one shape of context and the types that read it. A config belongs
to one domain, and its types say which. `xuma info` lists them all.

| Domain | Context | Inputs |
|---|---|---|
| `kv` | `{"role": "admin", "age": 41}` | `xuma.core.v1.MapInput{key, type, required}` |
| `http` | `{"headers": {":method": "GET", ":path": "/api?x=1", "accept": "text/html"}}` | `xuma.http.v1.MethodInput`, `PathInput` (without the query), `HeaderInput{name}`, `QueryParamInput{name}`, `AuthorityInput`, `SchemeInput` |
| `agent` | `{"host": "claude_code", "event": "tool_call", "payload": {"claude_code": {...}}}` | `xuma.agent.v1.FieldInput{path, type, required}`, `xuma.agent.v1.CelInput` |

`type` is `string` (the default), `int` or `bool`.

## Config: the short form

Use this for `http` and `agent` unless a rule needs something it lacks.

```yaml
domain: http
rules:                       # the first that matches answers
  - name: api_read           # required, and no two alike
    when:                    # all of these
      method: GET
      path: { prefix: /api }
      header: { x-team: [core, web] }        # any of these
    action: api_read
otherwise: { action: not_found }             # optional
```

- `http` words: `method`, `path`, `authority`, `scheme`, `header: {name: ...}`,
  `query: {name: ...}`.
- Comparisons: a bare text is `exact`; or `{ prefix | suffix | contains | regex:
  text }`, with `ignoreCase: true` or `required: true` beside it. Quote numbers.
- `any: [...]`, `all: [...]` and `not: {...}` hold more `when` blocks. A field
  under `not` must say `required: true` or `required: false`.
- An unknown key is an error that says where it is. `xuma schema http` prints the
  whole form as a JSON Schema.

## Config: the xDS form

An xDS `Matcher` in YAML or JSON, for nested matchers, trees and integers. A field the schema does not define is an
error, so a typo cannot become a rule that never fires.

```yaml
matcherList:
  matchers:
    - predicate:
        andMatcher:
          predicate:
            - singlePredicate:
                input:
                  name: method
                  typedConfig:
                    "@type": type.googleapis.com/xuma.http.v1.MethodInput
                valueMatch: { exact: GET }
            - singlePredicate:
                input:
                  name: path
                  typedConfig:
                    "@type": type.googleapis.com/xuma.http.v1.PathInput
                valueMatch: { prefix: /api }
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

- Predicates: `singlePredicate`, `andMatcher`, `orMatcher`, `notMatcher`.
- `valueMatch`: `exact`, `prefix`, `suffix`, `contains` or
  `safeRegex: { regex }`, with `ignoreCase: true` beside it.
- An integer or a boolean is compared by a `customMatch` in place of
  `valueMatch`, whose `typedConfig` is `xuma.core.v1.Int64Matcher` (one of
  `exact`, `greaterThan`, `lessThan`, `range: { start, end }`, end excluded) or
  `xuma.core.v1.BoolMatcher` (`expected: true`).
- Any of several strings: a `customMatch` of
  `xds.type.matcher.v3.ListStringMatcher`, whose `patterns` are written like
  `valueMatch`.
- `onMatch` holds an `action` or a nested `matcher`, never both.
- Many rules on one value: `matcherTree` with an `input` and an
  `exactMatchMap` or `prefixMatchMap`. For an integer, a `customMatch` of
  `xds.type.matcher.v3.Int64RangeMatcher`, whose `rangeMatchers` each have
  `ranges` and an `onMatch`.

## Gating an agent's tool calls

```yaml
domain: agent
host: claude_code
event: tool_call
rules:
  - name: no-force-push
    when:
      payload:
        tool_name: Bash
        tool_input.command: { regex: '\bgit\b[^;&|]*\bpush\b[^;&|]*\s(--force|-f|\+)' }
    deny: force pushes rewrite shared history
otherwise: { ask: no rule covers this }
```

- `host` is `claude_code` or `antigravity`, and `event` is `tool_call`. One file
  serves one agent host.
- Under `payload` are the agent host's own field names, joined by dots:
  `tool_input.command` for Claude Code, `toolCall.args.CommandLine` for
  Antigravity. A boolean is `{ bool: true }`.
- The action is `allow`, `deny` or `ask`, with a reason. No match is not an
  allow: the agent host carries on as it would have.
- `cel: "<expression>"` in a `when` reads several fields, or every item of a
  list, with the variables `host`, `event` and `payload`, as in
  `payload.claude_code.tool_input.edits.exists(e, e.new_string.contains('x'))`.
  Reading a missing key is an error and an error refuses the call. The pattern
  of `matches` must be a literal.
- No pattern catches every way to write a shell command, and an `allow` on the
  start of one also allows what follows a `;`. Prefer listing what is allowed.

In the xDS form the input is `xuma.agent.v1.FieldInput`, whose `path` is
`[payload, claude_code, tool_input, command]`, and the action is
`xuma.agent.v1.Decision` with a `verdict` of `VERDICT_ALLOW`, `VERDICT_DENY` or
`VERDICT_ASK` and a `reason`. A `claude_code` rule in that form never matches on
Antigravity, which takes no match as an allow.

## Work in this order

```bash
xuma check rules.yaml
echo '{"headers": {":method": "GET", ":path": "/api/users"}}' | xuma match rules.yaml --trace
```

`check` says what the config reads. `match` prints one JSON line,
`{"kind", "action", "fallback"}`, and `--trace` says on stderr what each rule
read and did. Then, for a hook, the command to install is:

```bash
xuma hook claude_code /absolute/path/to/rules.yaml
```

Full documentation: https://mox-nexus.github.io/x.uma/
