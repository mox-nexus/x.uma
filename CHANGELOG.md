# Changelog

One section for each released version, newest first. A section is also the
directive to release: raising the version needs one, and merging it to `main`
publishes (D-087).

## 0.1.0-alpha.1

Directed by the maintainer on 2026-12-29.

The first release. The config format and the APIs may still change.

- The xDS Unified Matcher engine in Rust, bound for Python (`xuma` on PyPI) and
  TypeScript (`@mox-labs/xuma` on npm), with the same conformance suite run in
  all three.
- Rules as an xDS `Matcher` in protojson, or in a shorter authoring form.
- Three domains: `kv`, `http`, and `agent` for tool calls from Claude Code and
  Antigravity.
- CEL expressions, bounded when the config loads.
- The `xuma` command: check a config, run it, trace it, and answer agent hooks.
