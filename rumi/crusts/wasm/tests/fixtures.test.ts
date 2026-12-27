/** The canonical config suite, `spec/tests/07_protojson/`. */
import { expect, test } from "bun:test";
import { readdirSync, readFileSync } from "node:fs";
import yaml from "js-yaml";
import { Matcher } from "../pkg/xuma.js";
import { SPEC, thrown } from "./load.js";

const DIR = `${SPEC}07_protojson/`;
const fixtures: any[] = readdirSync(DIR)
  .filter((f) => f.endsWith(".yaml"))
  .sort()
  .flatMap((f) => yaml.loadAll(readFileSync(DIR + f, "utf8")));

function context({ domain = "kv" }: any, testCase: any): object {
  if (domain === "kv") return testCase.context ?? {};
  const { method, path, headers } = testCase.http_request;
  return {
    headers: { ":method": method || undefined, ":path": path || undefined, ...headers },
  };
}

test("the suite is there", () => expect(fixtures.length).toBeGreaterThan(50));

for (const fixture of fixtures) {
  test(fixture.name, () => {
    const load = () =>
      Matcher.fromConfig(fixture.domain ?? "kv", JSON.stringify(fixture.proto_matcher));
    // A fixture that does not list this binding must not load here, so an
    // exception that has stopped being one is caught.
    const listed = fixture.implementations.includes("typescript");
    if (!listed || fixture.expect_error) {
      const error = thrown(load);
      expect(error.name).toBe("LoadError");
      if (listed) expect(error.message).toContain(fixture.error_contains ?? "");
      return;
    }
    const matcher = load();
    expect(fixture.cases).not.toBeEmpty();
    for (const c of fixture.cases) {
      const found = matcher.match(context(fixture, c));
      expect([c.name, found.action?.config.name ?? null, found.kind === "undecided"]).toEqual([
        c.name,
        c.expect ?? null,
        c.expect_undecided ?? false,
      ]);
    }
  });
}
