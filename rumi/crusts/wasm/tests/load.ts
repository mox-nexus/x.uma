import init from "../pkg/xuma.js";

await init();

/** The repository's `spec/tests`. */
export const SPEC = new URL("../../../../spec/tests/", import.meta.url).pathname;

/** What `run` threw. */
export function thrown(run: () => unknown): any {
  try {
    run();
  } catch (e) {
    return e;
  }
  throw new Error("nothing was thrown");
}
