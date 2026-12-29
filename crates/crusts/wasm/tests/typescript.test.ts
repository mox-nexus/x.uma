/** What only the TypeScript package can get wrong: JavaScript values in and out. */
import { expect, test } from "bun:test";
import { type ActionMatchResult, Matcher } from "../pkg/xuma.js";
import { thrown } from "./load.js";

const CONFIG = JSON.stringify({
  matcherList: {
    matchers: [
      {
        predicate: {
          singlePredicate: {
            input: {
              name: "role",
              typedConfig: { "@type": "type.googleapis.com/xuma.core.v1.MapInput", key: "role" },
            },
            valueMatch: { exact: "admin" },
          },
        },
        onMatch: {
          action: {
            name: "allow",
            typedConfig: {
              "@type": "type.googleapis.com/xuma.core.v1.NamedAction",
              name: "allow",
              metadata: { team: "core" },
            },
          },
        },
      },
    ],
  },
});
const admin = Matcher.fromConfig("kv", CONFIG);

test("kind narrows the result to its action", () => {
  const found: ActionMatchResult = admin.match({ role: "admin" });
  const name: string | null = found.kind === "action" ? found.action.name : found.action;
  expect(name).toBe("allow");
});

test("an undefined field is absent", () => {
  expect(admin.match({ role: undefined }).kind).toBe("no_match");
});

test("a value with no JSON form is refused", () => {
  const loop: Record<string, unknown> = {};
  loop.role = loop;
  const bad: any[] = [undefined, () => 1, { role: 1n }, loop, { role: "\ud800" }];
  for (const context of bad) {
    expect(thrown(() => admin.match(context)).name).toBe("ContextError");
  }
});

test("a caller cannot change what the next one reads", () => {
  const { action } = admin.match({ role: "admin" });
  expect(() => {
    (action as any).config.metadata.team = "changed";
  }).toThrow(TypeError);
});

test("text that is not JSON is a load error", () => {
  const error = thrown(() => Matcher.fromConfig("kv", "not json"));
  expect(error).toMatchObject({ name: "LoadError", reason: "DOCUMENT_INVALID" });
});
