# xuma

Match JSON against [xDS](https://github.com/cncf/xds) matcher rules, and answer
an agent host's hooks with them. The rules are data: the same file gives the
same result here and in the `xuma` packages for Python and TypeScript.

## Install

```sh
cargo install xuma --version 0.1.0-alpha.1
```

## Use

`rules.yaml`:

```yaml
matcherList:
  matchers:
    - predicate:
        singlePredicate:
          input:
            name: role
            typedConfig:
              "@type": type.googleapis.com/xuma.core.v1.MapInput
              key: role
          valueMatch:
            exact: admin
      onMatch:
        action:
          name: let-in
          typedConfig:
            "@type": type.googleapis.com/xuma.core.v1.NamedAction
            name: allow
```

```sh
xuma check rules.yaml
echo '{"role": "admin"}' | xuma match rules.yaml
```

`match` prints the result as one line of JSON. It exits 0 if that is an action,
1 if it is not, and 2 if the rules could not be evaluated.

To decide an agent's tool calls, write rules in the `agent` domain and install
`xuma hook claude_code <config>` or `xuma hook antigravity <config>` as a hook.
A hook that cannot decide refuses the call.

`xuma skill` prints a guide to writing configs, for a coding agent to read.

Full documentation: <https://mox-nexus.github.io/x.uma/>
