# xuma-config

xDS and `xuma.*` protobuf types for [x.uma](https://crates.io/crates/xuma-core),
plus the pieces that make them useful:

- **`AnyResolver`** — decodes a `google.protobuf.Any` into a registered config
  type. A closed-world allowlist: decoders are monomorphised at registration and
  an unregistered `type_url` is an error, so there is no reflective type lookup
  to steer.
- **`convert`** — turns an xDS `Matcher` message into an x.uma config, which is
  the path a control plane's config takes to become a matcher.
- **`kv`** — the key-value domain: match on a `String -> String` map through
  `xuma.core.v1.MapInput`. It is the simplest domain, and the one a config in this crate alone uses
  by default.

Generated code is committed rather than produced by a `build.rs`, so consuming
this crate needs no `protoc` and no network access. The codegen plugins are
pinned in the repo's `buf.gen.yaml`.

## Scope

x.uma never speaks xDS itself — no client, no subscription, no transport. The
host owns all of that. This crate covers only the step from a proto message to a
matcher.
