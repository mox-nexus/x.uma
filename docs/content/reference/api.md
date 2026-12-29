# API Reference

Generated from source, so it cannot drift from the code.

**Rust** — browse the published crates at
[mox-nexus.github.io/x.uma/api/rust](https://mox-nexus.github.io/x.uma/api/rust),
built and deployed with the rest of this site. To build them locally:

```bash
just doc
```

That runs `cargo doc` over the published crates by name.

**Python** — the package ships its type stubs, `xuma.pyi`, where every class and
method is documented. An editor shows them, or read them in the source:

```bash
less crates/crusts/python/xuma.pyi
```

**TypeScript** — `just crust-wasm-build` writes the typed surface to
`crates/crusts/wasm/pkg/xuma.d.ts`.
