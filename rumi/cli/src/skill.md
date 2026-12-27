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

## Config

An xDS `Matcher` in YAML or JSON. A field the schema does not define is an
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

The action is `xuma.agent.v1.Decision`: `VERDICT_ALLOW`, `VERDICT_DENY` or
`VERDICT_ASK`, with a `reason` that a deny or ask must have. No match is not an
allow: the agent host carries on as it would have.

`path` starts at `host`, `event` or `payload`. Under `payload` comes the agent
host, `claude_code` or `antigravity`, then the fields of its own payload.

A condition that needs several fields is shorter in CEL. The `input` is
`xuma.agent.v1.CelInput` (no fields), and the `customMatch` is
`xds.type.matcher.v3.CelMatcher` with
`exprMatch: { celExprString: "..." }`. The variables are `host`, `event` and
`payload`. Reading a missing key is an error and an error refuses the call, so
check the tool name before its arguments, joined with `&&`. The pattern of
`matches` must be a literal.

```yaml
matcherList:
  matchers:
    - predicate:
        singlePredicate:
          input:
            name: command
            typedConfig:
              "@type": type.googleapis.com/xuma.agent.v1.FieldInput
              path: [payload, claude_code, tool_input, command]
          valueMatch: { contains: "git push --force" }
      onMatch:
        action:
          name: no-force-push
          typedConfig:
            "@type": type.googleapis.com/xuma.agent.v1.Decision
            verdict: VERDICT_DENY
            reason: force pushes rewrite shared history
```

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
