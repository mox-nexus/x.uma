/**
 * The cost of loading a config and matching a context, per domain (D-066).
 *
 * The configs and contexts are the shared ones in `spec/tests/08_client`, so a
 * row here and the row of the same name in `test_bench_match.py` measure the
 * same work. Run `just bench-xuma-wasm`.
 */
import { bench, run } from "mitata";
import init, { Matcher, domains } from "../pkg/xuma.js";

await init();

const url = new URL("../../../../spec/tests/08_client/surface.json", import.meta.url);
const { loads } = await Bun.file(url).json();
const browser = Object.fromEntries(
  Array.from({ length: 12 }, (_, i) => [`x-header-${i}`, "a value of ordinary length"]),
);

for (const domain of domains()) {
  const entry = loads.find((l: any) => l.domain === domain);
  const config = JSON.stringify(entry.config);
  const matcher = Matcher.fromConfig(domain, config);
  const { context } = entry.cases[0];
  bench(`load[${domain}]`, () => Matcher.fromConfig(domain, config).free());
  bench(`match[${domain}]`, () => matcher.match(context));
  bench(`trace[${domain}]`, () => matcher.trace(context));
  if (domain === "http") {
    const many = { headers: { ...browser, ...context.headers } };
    bench("match_many_headers", () => matcher.match(many));
  }
}

await run(process.env.BENCH_JSON ? { format: "json" } : {});
