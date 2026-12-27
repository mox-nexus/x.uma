/** The client surface (D-070): the cases every implementation shares. */
import { describe, expect, test } from "bun:test";
import { Matcher, domains } from "../pkg/xuma.js";
import { SPEC, thrown } from "./load.js";

const surface = await Bun.file(`${SPEC}08_client/surface.json`).json();
const load = (entry: any) => Matcher.fromConfig(entry.domain, JSON.stringify(entry.config));

test("every domain has cases", () => {
  const covered = new Set<string>(surface.loads.map((e: any) => e.domain));
  expect([...covered].sort()).toEqual(domains().sort());
});

describe("loads", () => {
  for (const entry of surface.loads) {
    test(entry.name, () => {
      const matcher = load(entry);
      expect(entry.cases).not.toBeEmpty();
      for (const { context, result, steps } of entry.cases) {
        expect(matcher.match(context)).toEqual(result);
        const trace = matcher.trace(context);
        expect(trace.result).toEqual(result);
        expect(trace.steps.map((s) => [s.rule, s.result])).toEqual(steps);
      }
      for (const bad of entry.bad_contexts) {
        for (const run of [() => matcher.match(bad.context), () => matcher.trace(bad.context)]) {
          const error = thrown(run);
          expect(error).toBeInstanceOf(Error);
          expect(error).toMatchObject({ name: "ContextError", reason: "CONTEXT_INVALID" });
          expect(error.metadata).toMatchObject(bad.metadata);
        }
      }
    });
  }
});

describe("refused", () => {
  for (const entry of surface.refused) {
    test(entry.name, () => {
      const error = thrown(() => load(entry));
      expect(error).toBeInstanceOf(Error);
      expect(error).toMatchObject({ name: "LoadError", reason: entry.reason });
      expect(error.metadata).toMatchObject(entry.metadata);
    });
  }
});
