# Gate an agent's tool call

You want a rule to decide whether an agent may run a command. This is the path
from the rule to a hook that Claude Code or Antigravity runs before each tool
call.

## 1. Write the rule

`hooks.yaml`:

```yaml
matcherList:
  matchers:
    - predicate:
        andMatcher:
          predicate:
            - singlePredicate:
                input:
                  name: event
                  typedConfig:
                    "@type": type.googleapis.com/xuma.agent.v1.FieldInput
                    path: [event]
                valueMatch:
                  exact: tool_call
            - singlePredicate:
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

`FieldInput` reads one value by its path. `event` is `tool_call` on every agent
host when a tool is about to run. Everything under `payload` is the agent
host's own, unchanged, so read its documentation for the names. The same rule
for Antigravity reads `[payload, antigravity, toolCall, args, CommandLine]`,
and both rules can sit in one file.

Check the file before you wire it up:

```bash
$ xuma check hooks.yaml
valid
  domain:    agent
  inputs:    xuma.agent.v1.FieldInput
  actions:   1
  fallback:  none, so a context that matches no rule gets no action
```

## 2. Try it from a shell

A hook is a program that reads a payload on stdin, so you can run it by hand:

```bash
$ echo '{"hook_event_name":"PreToolUse","tool_name":"Bash","tool_input":{"command":"git push --force"}}' | xuma hook claude_code hooks.yaml
{"hookSpecificOutput":{"hookEventName":"PreToolUse","permissionDecision":"deny","permissionDecisionReason":"force pushes rewrite shared history"}}
```

A command that no rule matches prints nothing, and Claude Code carries on as it
would have without the hook.

Now check that it fails closed, which is the property to see for yourself:

```bash
$ echo 'not json' | xuma hook claude_code hooks.yaml
xuma: the payload is not JSON: expected ident at line 1 column 2
$ echo $?
2
```

Exit code 2 is how a Claude Code hook refuses.

## 3. Install it

For Claude Code, in `settings.json`:

```json
{
  "hooks": {
    "PreToolUse": [
      {
        "matcher": "Bash",
        "hooks": [
          {
            "type": "command",
            "command": "xuma hook claude_code /absolute/path/to/hooks.yaml"
          }
        ]
      }
    ]
  }
}
```

For Antigravity, install `xuma hook antigravity /absolute/path/to/hooks.yaml` as
a `PreToolUse` hook, as its own documentation describes.

Use an absolute path for the config, since the hook may not run in your project
directory.

## What each verdict does

| Verdict | Before a tool runs |
|---|---|
| `VERDICT_ALLOW` | The call is approved |
| `VERDICT_DENY` | The call is refused, and the agent is told the `reason` |
| `VERDICT_ASK` | A person is asked to approve it |

A deny or an ask must have a `reason`, and a config without one does not load.

**No match is not an allow.** It says your rules have no opinion. Claude Code
then asks its own permission rules. Antigravity has no way to say "no opinion",
and treats that answer as an allow.

**A failure refuses the tool call.** A config that does not load, a payload
that cannot be read and a crash all refuse it. On an event that cannot be
refused, or where refusing would keep the agent running, such as `Stop`, `xuma`
reports the failure and lets the agent carry on.

`xuma` cannot answer for a hook that never reaches it. If the command is not
installed or times out, both agent hosts let the call through by default. If the
agent host's name is misspelled, Claude Code refuses the call and Antigravity
lets it through. Run step 2 with the exact command you install.

## Write an allowlist

Match what is allowed, and refuse the rest with `onNoMatch`:

```yaml
matcherList:
  matchers:
    - predicate:
        singlePredicate:
          input:
            name: tool
            typedConfig:
              "@type": type.googleapis.com/xuma.agent.v1.FieldInput
              path: [payload, claude_code, tool_name]
          valueMatch:
            exact: Read
      onMatch:
        action:
          name: reading
          typedConfig:
            "@type": type.googleapis.com/xuma.agent.v1.Decision
            verdict: VERDICT_ALLOW
onNoMatch:
  action:
    name: the-rest
    typedConfig:
      "@type": type.googleapis.com/xuma.agent.v1.Decision
      verdict: VERDICT_DENY
      reason: only reading is allowed here
```

## An absent value does not match

If an input finds no value, its predicate is false. That is not an error. A
rule about a command does not fire for a tool call that has no command, and a
rule that never fires usually has a mistake in its path. `--trace` shows it as
`absent`:

```bash
xuma hook claude_code hooks.yaml --trace
```

Under `notMatcher` that false becomes true. "Allow unless the command is a
push" would allow a call that has no command. When an absent value must not
decide anything, mark the input `required`:

```yaml
typedConfig:
  "@type": type.googleapis.com/xuma.agent.v1.FieldInput
  path: [payload, claude_code, tool_input, command]
  required: true
```

If a required value is absent the result is undecided. No rule fires, neither
does `onNoMatch`, and `xuma hook` refuses the call.
