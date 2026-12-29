/**
 * The engine behind every live example on this site, compiled to
 * WebAssembly. The docs run the same code a user installs as `@mox-labs/xuma`.
 *
 * WebAssembly instantiates asynchronously, so callers await `ready()` once
 * before evaluating. Evaluation itself is synchronous.
 */
import init, { type ContextError, type LoadError, Matcher } from "@mox-labs/xuma";
import wasmUrl from "@mox-labs/xuma/xuma_bg.wasm?url";
import type { EvalResult, ModeKind } from "./types.js";

let loading: Promise<void> | undefined;

/** Instantiate the engine. Idempotent; the first call does the work. */
export function ready(): Promise<void> {
  loading ??= init({ module_or_path: wasmUrl }).then(() => undefined);
  return loading;
}

/** Match a context against a protojson config, in the named domain. */
export function evaluate(domain: ModeKind, configJson: string, context: object): EvalResult {
  try {
    const matcher = Matcher.fromConfig(domain, configJson);
    try {
      return matcher.match(context);
    } finally {
      matcher.free();
    }
  } catch (e) {
    const { message, reason } = e as LoadError | ContextError;
    return { kind: "error", message, detail: reason };
  }
}
