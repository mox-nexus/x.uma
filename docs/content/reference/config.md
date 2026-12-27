# Config Format

A config is written in one of two forms. The [short form](#the-short-form) is a
list of rules, for the `http` and `agent` domains. The xDS form is the full
`Matcher` message, which is what the short form compiles to when it loads. Both
load in Python, in TypeScript, in the `xuma` command and through a Rust
`Domain`.

## The short form

```yaml
domain: http
rules:
  - name: no-guest-delete
    when:
      method: DELETE
      path: { prefix: /admin/ }
      header: { x-role: guest }
    action: refuse
otherwise: { action: pass }
```

Rules are tried in order and the first that matches answers. Everything under
`when` must hold. Without `otherwise`, a context that matches no rule gets no
action.

| Key | Meaning |
|---|---|
| `domain` | `http` or `agent` |
| `host`, `event` | `agent` only, both required: `claude_code` or `antigravity`, and `tool_call` |
| `rules` | Each has a `name` no other rule has, a `when`, and one action |
| `otherwise` | The action when no rule matches. Its name in a result is `otherwise` |

| Domain | In `when` | Action |
|---|---|---|
| `http` | `method`, `path`, `authority`, `scheme`, and `header` and `query` with names under them | `action: <name>` |
| `agent` | `payload` with the agent host's field names under it, joined by dots, and `cel` with [an expression](#cel-expressions) | `allow`, `deny` or `ask`, with a reason |

**Comparing.** `tool_name: Bash` is short for `{ exact: Bash }`, and
`[Write, Edit]` means any of these.

| Written | Matches |
|---|---|
| `exact`, `prefix`, `suffix`, `contains` | Text. `exact` also takes a list |
| `regex` | Text that has a match anywhere in it. Use single quotes in YAML |
| `bool: true` | A boolean, under `payload` |
| `ignoreCase: true` | Beside any of the text comparisons |
| `required: true` | Beside any of them: if the value is absent, nothing is decided |

A bare value is always text. `true` and `5` without quotes are refused, because
YAML readers disagree about which words are booleans.

**Combining.** `any` and `all` take a list of `when` blocks, and `not` takes
one. `not` with two entries means "not both". A field under `not` must say
`required: true` or `required: false`, because an absent value would otherwise
make the rule match.

The order of keys under `when` means nothing. In each block, what can always be
decided is checked first, then what holds a `required` field, then what holds a
`cel`. So write `tool_name` in the same block as a `required` argument, and the
rule does not refuse other tools for lacking it.

`xuma schema agent` prints these tables as a JSON Schema, for an editor or for a
model that writes rules. It cannot say everything, so `xuma check` has the last
word.

A key that is not in these tables is refused, and the error says where it is.
Integers, items of a list and nested matchers need the xDS form, except that
`cel` can read all of them for `agent`.

## The xDS form

This form is canonical protojson — protobuf's own JSON mapping of
`xds.type.matcher.v3.Matcher`. The engine and both `xuma` packages read
the same document and agree on the same answers; see [`DECISIONS.md` D-026](https://github.com/mox-nexus/x.uma/blob/main/DECISIONS.md)
for why this format and not a bespoke one.

**Field names accept `lowerCamelCase` (canonical) or the proto's own
`snake_case`.** A third spelling, or a field the schema does not define, is a
load error — not a silently ignored typo. That is deliberate: a misspelled key
in a deny rule must not become a rule that never fires.

## Matcher

Top-level config for a matcher — a `oneof`, so exactly one of `matcherList` /
`matcherTree` is set.

Use `matcherList` to evaluate rules in order, first match wins. Use
`matcherTree` to dispatch on a single key: it is a map lookup rather than a
linear scan, and longest-prefix routing is the one thing a list cannot express
— a list matches in written order, so it returns `/api` for `/api/v2` whenever
`/api` is listed first.

`onNoMatch` belongs to the `Matcher`, never to the tree. A tree that finds no
entry falls through to it, so there is exactly one place a miss is handled.

```json
{
  "matcherList": { "matchers": [ ... ] },
  "onNoMatch": { ... }
}
```

| Field | Type | Required | Description |
|-------|------|----------|-------------|
| `matcherList` | `MatcherList` | One of | Field matchers evaluated in order, first match wins |
| `matcherTree` | `MatcherTree` | One of | Map lookup on one extracted key |
| `onNoMatch` | `OnMatch` | No | Fallback when no field matcher matches |

## MatcherTree

Dispatches on a key extracted from the context.

```json
{
  "input": {
    "name": "role",
    "typedConfig": { "@type": "type.googleapis.com/xuma.core.v1.MapInput", "key": "role" }
  },
  "exactMatchMap": {
    "map": {
      "admin": { "action": { ... } },
      "viewer": { "action": { ... } }
    }
  }
}
```

| Field | Type | Required | Description |
|-------|------|----------|-------------|
| `input` | `TypedExtensionConfig` | Yes | Produces the lookup key. A string for either map; what a `customMatch` reads is its own |
| `exactMatchMap` | `MatchMap` | One of | O(1) exact key lookup |
| `prefixMatchMap` | `MatchMap` | One of | Longest matching prefix first; a nested miss tries the next shorter prefix |
| `customMatch` | `TypedExtensionConfig` | One of | A lookup an extension supplies. `Int64RangeMatcher` is built in |

A `MatchMap` is `{"map": {"<key>": OnMatch}}`. Entry values are `OnMatch`, so
an entry may carry a nested `Matcher` rather than an action.

`xds.type.matcher.v3.Int64RangeMatcher` picks an entry by the range a number is
in. A range includes `start` and excludes `end`, and an omitted bound is 0:

```json
"customMatch": {
  "name": "size",
  "typedConfig": {
    "@type": "type.googleapis.com/xds.type.matcher.v3.Int64RangeMatcher",
    "rangeMatchers": [
      { "ranges": [{ "end": 100 }], "onMatch": { "action": { ... } } },
      { "ranges": [{ "start": 100, "end": 1000 }], "onMatch": { "action": { ... } } }
    ]
  }
}
```

If more than one entry holds the number, the first in the list is taken. If a
nested matcher under it matches nothing, the next that holds the number is
tried. Each range counts as one predicate against the
[evaluation limit](../explain/security.md). To add a lookup of your own in Rust,
implement `TreeLookup`.

Rejected at load, rather than silently doing nothing:

- **no map set at all.** An empty tree matches nothing, so it would fall
  straight through to `onNoMatch` and turn a rule written to deny into
  whatever the fallback says.
- **a range that holds no number**, or a range matcher with no ranges.
- **duplicate keys**, here and anywhere else in the document. A map keeps the
  last writer, which would make one of two configured rules vanish without a
  word. If you turn YAML into JSON before `from_config`, your YAML reader has
  to refuse them: `yaml.safe_load` in Python does not. `xuma check` does.
- **an `input` of a type the lookup cannot read**, such as an integer for a
  map. It could never match anything.

Tree entries count toward the 32-level depth limit, exactly as nested
`matcherList` matchers do.

## FieldMatcher

A single rule inside `matcherList.matchers`: predicate + action.

```json
{
  "predicate": { ... },
  "onMatch": { ... }
}
```

| Field | Type | Required | Description |
|-------|------|----------|-------------|
| `predicate` | `Predicate` | Yes | Condition to evaluate |
| `onMatch` | `OnMatch` | Yes | What to do when predicate matches |

## Predicate

A `oneof`: exactly one of `singlePredicate` / `andMatcher` / `orMatcher` /
`notMatcher` is set.

### singlePredicate

Extract a value and match it:

```json
{
  "singlePredicate": {
    "input": {
      "name": "method",
      "typedConfig": { "@type": "type.googleapis.com/xuma.core.v1.MapInput", "key": "method" }
    },
    "valueMatch": { "exact": "GET" }
  }
}
```

| Field | Type | Required | Description |
|-------|------|----------|-------------|
| `input` | `TypedExtensionConfig` | Yes | Data input reference (resolved via registry) |
| `valueMatch` | `StringMatcher` | One of | Built-in string match |
| `customMatch` | `TypedExtensionConfig` | One of | Custom matcher via registry |

Exactly one of `valueMatch` or `customMatch` must be set — setting both, or
neither, is a load error.

The built-in custom matchers are `xuma.core.v1.Int64Matcher`,
`xuma.core.v1.BoolMatcher` and `xds.type.matcher.v3.ListStringMatcher`. The last
matches if any of its `patterns` does. Each pattern is a `StringMatcher` and
counts as one predicate:

```json
"customMatch": {
  "name": "shells",
  "typedConfig": {
    "@type": "type.googleapis.com/xds.type.matcher.v3.ListStringMatcher",
    "patterns": [{ "exact": "bash" }, { "prefix": "zsh" }]
  }
}
```

### andMatcher / orMatcher

All (`andMatcher`) or any (`orMatcher`) child predicates must match:

```json
{ "andMatcher": { "predicate": [ { "singlePredicate": { ... } }, { "singlePredicate": { ... } } ] } }
```

### notMatcher

Negate a predicate:

```json
{ "notMatcher": { "singlePredicate": { ... } } }
```

## OnMatch

A `oneof`: exactly one of `action` / `matcher` is set — never both, never
neither. This enforces `OnMatch` exclusivity from the xDS spec.

### action

Return a value. `xuma.core.v1.NamedAction` is the action type this engine
ships — its own `name` field carries the value the engine returns:

```json
{
  "action": {
    "name": "route-get",
    "typedConfig": { "@type": "type.googleapis.com/xuma.core.v1.NamedAction", "name": "route-get" }
  }
}
```

An empty `name` is a load error, not a rule that fires and returns nothing.
`metadata` is an optional `map<string, string>` for attaching data the engine
does not interpret.

### matcher

Continue evaluation with a nested matcher:

```json
{
  "matcher": {
    "matcherList": { "matchers": [ ... ] },
    "onNoMatch": { ... }
  }
}
```

A nested matcher that fails to match does **not** fall back to the parent's
next rule with a match recorded — the parent continues to its next field
matcher.

`keepMatching: true` is a sibling field of `action`/`matcher` in xDS. It is
**not implemented** — it would record the action and keep evaluating, and this
engine returns the first match — so setting it is a load error rather than a
silently ignored field.

## TypedExtensionConfig

Reference to a registered type, carrying an `Any` payload:

```json
{
  "name": "method",
  "typedConfig": {
    "@type": "type.googleapis.com/xuma.core.v1.MapInput",
    "key": "method"
  }
}
```

| Field | Type | Required | Description |
|-------|------|----------|-------------|
| `name` | string | Yes | A label, not part of matching — any short string |
| `typedConfig` | `Any` | Yes | `@type` names the message; its own fields sit beside it |

`@type` must carry the full `type.googleapis.com/` prefix — protojson requires
it, and a bare name is refused. It is resolved at load time; unknown type URLs
produce an error listing available types.

## StringMatcher

Built-in string matchers, plus an optional `ignoreCase` sibling:

```json
{ "exact": "hello" }
{ "prefix": "/api" }
{ "suffix": ".json" }
{ "contains": "admin" }
{ "safeRegex": { "regex": "^Bearer .+$" } }
{ "exact": "hello", "ignoreCase": true }
```

| Variant | Matches |
|---------|---------|
| `exact` | Exact string equality |
| `prefix` | String starts with value |
| `suffix` | String ends with value |
| `contains` | String contains value |
| `safeRegex.regex` | RE2 regex pattern (linear time) |
| `ignoreCase` | Case-insensitive comparison, any variant above |

`ignoreCase: true` on a regex that turns case-insensitivity back off inline
with `(?-i)` is a load error — an inline flag always wins, so the combination
would silently read one way and behave another.

## Type URL Reference

### Core

In the `kv` and `http` domains:

| Type URL | Type | Config |
|----------|------|--------|
| `xuma.core.v1.NamedAction` | action | `{ "name": "...", "metadata": {...} }` |

### Key-Value Domain

| Type URL | Config | Extracts |
|----------|--------|----------|
| `xuma.core.v1.MapInput` | `{ "key": "port", "type": "int" }` | Value for key from a string map context, read as `type`: `"string"` (default), `"int"` or `"bool"`. A value that does not parse is absent. |

### HTTP Domain

| Type URL | Config | Extracts |
|----------|--------|----------|
| `xuma.http.v1.PathInput` | `{}` | Request path, without query string |
| `xuma.http.v1.MethodInput` | `{}` | HTTP method |
| `xuma.http.v1.HeaderInput` | `{ "name": "content-type" }` | Header value by name |
| `xuma.http.v1.QueryParamInput` | `{ "name": "page" }` | Query parameter by name |
| `xuma.http.v1.AuthorityInput` | `{}` | `:authority` pseudo-header (Host in HTTP/1) |
| `xuma.http.v1.SchemeInput` | `{}` | `:scheme` pseudo-header |

Every HTTP input also takes `required`, described below.

### Agent Domain

| Type URL | Type | Config |
|----------|------|--------|
| `xuma.agent.v1.FieldInput` | input | `{ "path": ["payload", "claude_code", "tool_name"], "type": "string" }`. Reads the value at `path`, which starts at `host`, `event` or `payload`. |
| `xuma.agent.v1.CelInput` | input | `{}`. Hands the event to a [CEL expression](#cel-expressions). |
| `xuma.agent.v1.Decision` | action | `{ "verdict": "VERDICT_DENY", "reason": "..." }`. The verdict is `VERDICT_ALLOW`, `VERDICT_DENY` or `VERDICT_ASK`; a deny or ask must have a reason. |

### CEL expressions

In the `agent` domain, one [CEL](https://cel.dev) expression can replace a tree
of predicates. `CelInput` gives it three variables: `host`, `event` (null when
absent) and `payload`.

```json
"singlePredicate": {
  "input": {
    "name": "event",
    "typedConfig": { "@type": "type.googleapis.com/xuma.agent.v1.CelInput" }
  },
  "customMatch": {
    "name": "force-push",
    "typedConfig": {
      "@type": "type.googleapis.com/xds.type.matcher.v3.CelMatcher",
      "exprMatch": {
        "celExprString": "payload.claude_code.tool_name == 'Bash' && payload.claude_code.tool_input.command.matches('^git push .*--force')"
      }
    }
  }
}
```

The predicate matches when the expression is `true`. **Reading a key that is not
there is an error**, and an error leaves the evaluation undecided, which
`xuma hook` refuses. Test what the event is first, as above, or use
`has(payload.claude_code.agent_id)`. A false condition on either side of `&&`
hides an error on the other.

Refused at load:

- an expression over 8,192 bytes or 32 levels deep;
- a function CEL here does not have, `timestamp` and `duration` included;
- `matches` with a pattern that is not a string literal;
- building a value inside a loop: no `map`, no `+`, and no list or map that is
  not all literals;
- a loop over anything but a variable, a part of one, or a list of those: write
  `xs.exists(x, a && b)`, not `xs.filter(x, a).exists(x, b)`;
- optional syntax, such as `payload.?claude_code`: use `has()`;
- `exprMatch` given as a parsed or checked expression.

An evaluation that loops more than 1,000 times is an error.

This domain's only action is `Decision`. `NamedAction` does not load in it.

### Required inputs

Every input whose value can be missing takes `"required": true`: `MapInput`,
all six HTTP inputs and `FieldInput`. By default a missing
value makes its predicate false (and `not` of it true). A required value that
is missing leaves the whole evaluation **undecided** instead. No later rule fires, `onNoMatch` does not fire, and the
result's kind is `undecided`, so the host can apply its own default.

## Full Examples

### HTTP Route Matching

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
            name: content-type
            typedConfig:
              "@type": type.googleapis.com/xuma.http.v1.HeaderInput
              name: content-type
          valueMatch:
            exact: application/json
      onMatch:
        action:
          name: json_handler
          typedConfig:
            "@type": type.googleapis.com/xuma.core.v1.NamedAction
            name: json_handler

onNoMatch:
  action:
    name: not_found
    typedConfig:
      "@type": type.googleapis.com/xuma.core.v1.NamedAction
      name: not_found
```

### Agent Hook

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
          valueMatch:
            contains: "git push --force"
      onMatch:
        action:
          name: no-force-push
          typedConfig:
            "@type": type.googleapis.com/xuma.agent.v1.Decision
            verdict: VERDICT_DENY
            reason: force pushes rewrite shared history
```

### Key-Value Domain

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
                    "@type": type.googleapis.com/xuma.core.v1.MapInput
                    key: method
                valueMatch:
                  exact: GET
            - singlePredicate:
                input:
                  name: path
                  typedConfig:
                    "@type": type.googleapis.com/xuma.core.v1.MapInput
                    key: path
                valueMatch:
                  prefix: /api
      onMatch:
        action:
          name: api_get
          typedConfig:
            "@type": type.googleapis.com/xuma.core.v1.NamedAction
            name: api_get

    - predicate:
        singlePredicate:
          input:
            name: path
            typedConfig:
              "@type": type.googleapis.com/xuma.core.v1.MapInput
              key: path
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

## Validation Limits

Configs are validated at load time:

| Limit | Value | Error |
|-------|-------|-------|
| Max nesting depth | 32 levels | `DepthExceeded` |
| Max predicates one evaluation can reach | 256 | `TooManyPredicatesPerEvaluation` |
| Max entries per tree | 65,536 | `TooManyTreeEntries` |
| Max predicates per document | 65,536 | `TooManyDocumentPredicates` |
| Max regexes per document | 64 | `TooManyRegexes` |
| Max pattern length | 8192 chars | `PatternTooLong` |
| Max regex pattern length | 4096 chars | `PatternTooLong` |
| Max document nesting (before a matcher exists) | 128 levels | rejected during `@type` expansion |

If a config loads successfully, the resulting matcher is guaranteed to be
structurally valid. Parse, don't validate.
