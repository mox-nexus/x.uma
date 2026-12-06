#!/usr/bin/env node
/**
 * Check workspace structural invariants over `cargo metadata` and `buf.gen*.yaml`:
 *
 *   1. INV-CORE-DEPS: `rumi-core` declares no normal dependencies outside
 *      {regex, serde, serde_json}, and no required normal dep other than `regex`.
 *   2. INV-LAYER-GRAPH: every workspace crate is explicitly ranked in LAYER_RANK,
 *      and every normal workspace edge flows strictly downward (rank(dep) < rank(pkg)).
 *      Pending (D-073): `rumi-core` exposes no domain feature (e.g. `claude`).
 *   3. INV-LOCKSTEP-PINS: `xuma-crust` exact-pins `wasm-bindgen` (`=x.y.z`), and
 *      `buf.gen.yaml` / `buf.gen.rust.yaml` carry identical `:vX.Y.Z` plugin tags
 *      with `clean: true` in `buf.gen.yaml` only.
 *
 * `--self-test` runs every rule (including pending rules) against in-memory bad
 * fixtures and exits 1 if any rule fails to fire or flags the clean fixture.
 */

import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { join } from "node:path";

const ROOT = new URL("..", import.meta.url).pathname.replace(/\/$/, "");

/**
 * Rules gated on an unbuilt decision. Remove a name when its decision lands
 * so CI enforces it without touching the check logic.
 *
 * - "INV-LAYER-GRAPH/core-no-domain-feature": D-073 (extract `claude` from rumi-core)
 */
const PENDING_RULES = new Set([
	"INV-LAYER-GRAPH/core-no-domain-feature",
]);

/**
 * Architectural layer rank for every workspace crate.
 *
 * Normal workspace edges must satisfy `rank(dep) < rank(pkg)`. Any workspace
 * crate missing from this table is a failure so a new crate cannot go unranked.
 *
 * Ranks:
 *   0 = core engine
 *   1 = proto / config layer (becomes `rumi-config` under D-073)
 *   2 = domain crates (no domain-to-domain edges; D-073 adds `rumi-claude`, `rumi-cel`)
 *   3 = test harness (consumes domains; consumed optionally by crusts under `fixtures`)
 *   4 = leaf binaries, bindings, and doc-test harness
 */
const LAYER_RANK = {
	"rumi-core": 0,
	"rumi-proto": 1,
	"rumi-kv": 2,
	"rumi-http": 2,
	"rumi-test": 3,
	"rumi-cli": 4,
	"xuma-crust-python": 4,
	"xuma-crust": 4,
	"rumi-docs-tests": 4,
};

const CORE_ALLOWED_DEPS = new Set(["regex", "serde", "serde_json"]);
const CORE_REQUIRED_DEPS = new Set(["regex"]);
const CORE_ALLOWED_FEATURES = new Set(["default", "serde", "registry"]);

function checkCoreDeps(meta) {
	const problems = [];
	const core = meta.packages.find((p) => p.name === "rumi-core");
	if (!core) {
		problems.push("INV-CORE-DEPS: workspace package `rumi-core` not found in cargo metadata");
		return problems;
	}

	for (const dep of core.dependencies) {
		// kind === null is a normal dependency; dev and build deps do not ship.
		if (dep.kind !== null) continue;
		if (!CORE_ALLOWED_DEPS.has(dep.name)) {
			problems.push(
				`INV-CORE-DEPS (design-mastery §4, rust-mastery §5): rumi-core declares forbidden normal dependency \`${dep.name}\` (allowed: ${[...CORE_ALLOWED_DEPS].join(", ")})`,
			);
		}
		if (!dep.optional && !CORE_REQUIRED_DEPS.has(dep.name)) {
			problems.push(
				`INV-CORE-DEPS (rust-mastery §1): rumi-core normal dependency \`${dep.name}\` must be optional so --no-default-features depends only on \`regex\``,
			);
		}
	}
	return problems;
}

function checkLayerGraph(meta, layerRank, pending) {
	const problems = [];
	const workspaceNames = new Set(meta.packages.map((p) => p.name));

	for (const pkg of meta.packages) {
		if (!Object.hasOwn(layerRank, pkg.name)) {
			problems.push(
				`INV-LAYER-GRAPH (CLAUDE.md Architecture): workspace crate \`${pkg.name}\` is missing from LAYER_RANK in scripts/check-structure.mjs`,
			);
		}
	}

	for (const pkg of meta.packages) {
		if (!Object.hasOwn(layerRank, pkg.name)) continue;
		const pkgRank = layerRank[pkg.name];
		for (const dep of pkg.dependencies) {
			if (dep.kind !== null) continue;
			if (!workspaceNames.has(dep.name)) continue;
			if (!Object.hasOwn(layerRank, dep.name)) continue;
			const depRank = layerRank[dep.name];
			if (depRank >= pkgRank) {
				problems.push(
					`INV-LAYER-GRAPH (CLAUDE.md Architecture): \`${pkg.name}\` (rank ${pkgRank}) depends on \`${dep.name}\` (rank ${depRank}); normal workspace edges must flow strictly downward`,
				);
			}
		}
	}

	if (!pending.has("INV-LAYER-GRAPH/core-no-domain-feature")) {
		const core = meta.packages.find((p) => p.name === "rumi-core");
		if (core) {
			for (const feature of Object.keys(core.features ?? {})) {
				if (!CORE_ALLOWED_FEATURES.has(feature)) {
					problems.push(
						`INV-LAYER-GRAPH/core-no-domain-feature (D-073): rumi-core exposes non-core feature \`${feature}\` (allowed: ${[...CORE_ALLOWED_FEATURES].join(", ")})`,
					);
				}
			}
		}
	}

	return problems;
}

function parseBufGen(text) {
	const stripped = text
		.split("\n")
		.map((line) => line.replace(/#.*$/, ""))
		.join("\n");
	const hasCleanTrue = /^\s*clean:\s*true\s*$/m.test(stripped);
	const remotes = [...stripped.matchAll(/^\s*-?\s*remote:\s*(\S+)\s*$/gm)].map((m) => m[1]);
	return { hasCleanTrue, remotes };
}

function checkLockstepPins(meta, bufGenYaml, bufGenRustYaml) {
	const problems = [];

	const wasm = meta.packages.find((p) => p.name === "xuma-crust");
	if (!wasm) {
		problems.push("INV-LOCKSTEP-PINS: workspace package `xuma-crust` not found in cargo metadata");
	} else {
		const wb = wasm.dependencies.find((d) => d.kind === null && d.name === "wasm-bindgen");
		if (!wb) {
			problems.push("INV-LOCKSTEP-PINS: `xuma-crust` has no normal `wasm-bindgen` dependency");
		} else if (!/^=\d+\.\d+\.\d+$/.test(wb.req)) {
			problems.push(
				`INV-LOCKSTEP-PINS (rust-mastery §4): \`xuma-crust\` must exact-pin \`wasm-bindgen\` (=x.y.z), found \`${wb.req}\``,
			);
		}
	}

	const first = parseBufGen(bufGenYaml);
	const second = parseBufGen(bufGenRustYaml);

	if (!first.hasCleanTrue) {
		problems.push("INV-LOCKSTEP-PINS (protocol-mastery §2): buf.gen.yaml must set `clean: true`");
	}
	if (second.hasCleanTrue) {
		problems.push("INV-LOCKSTEP-PINS (protocol-mastery §2): buf.gen.rust.yaml must not set `clean: true`");
	}

	if (first.remotes.length === 0) {
		problems.push("INV-LOCKSTEP-PINS (protocol-mastery §2): buf.gen.yaml lists no `remote:` plugins");
	}
	if (second.remotes.length === 0) {
		problems.push("INV-LOCKSTEP-PINS (protocol-mastery §2): buf.gen.rust.yaml lists no `remote:` plugins");
	}

	const pinnedTag = /:v\d+\.\d+\.\d+$/;
	for (const remote of first.remotes) {
		if (!pinnedTag.test(remote)) {
			problems.push(
				`INV-LOCKSTEP-PINS (protocol-mastery §2): buf.gen.yaml plugin \`${remote}\` must carry an explicit :vX.Y.Z tag`,
			);
		}
	}
	for (const remote of second.remotes) {
		if (!pinnedTag.test(remote)) {
			problems.push(
				`INV-LOCKSTEP-PINS (protocol-mastery §2): buf.gen.rust.yaml plugin \`${remote}\` must carry an explicit :vX.Y.Z tag`,
			);
		}
	}

	const firstSorted = [...first.remotes].sort();
	const secondSorted = [...second.remotes].sort();
	if (JSON.stringify(firstSorted) !== JSON.stringify(secondSorted)) {
		problems.push(
			`INV-LOCKSTEP-PINS (protocol-mastery §2): buf.gen.yaml (${firstSorted.join(", ")}) and buf.gen.rust.yaml (${secondSorted.join(", ")}) plugin pins disagree`,
		);
	}

	return problems;
}

function checkAll({ meta, bufGenYaml, bufGenRustYaml, layerRank, pending }) {
	return [
		...checkCoreDeps(meta),
		...checkLayerGraph(meta, layerRank, pending),
		...checkLockstepPins(meta, bufGenYaml, bufGenRustYaml),
	];
}

function makeCleanFixture() {
	return {
		meta: {
			packages: [
				{
					name: "rumi-core",
					features: { default: ["registry"], serde: ["dep:serde"], registry: ["serde", "dep:serde_json"] },
					dependencies: [
						{ name: "regex", kind: null, optional: false, req: "^1" },
						{ name: "serde", kind: null, optional: true, req: "^1" },
						{ name: "serde_json", kind: null, optional: true, req: "^1" },
						{ name: "rumi-kv", kind: "dev", optional: false, req: "*" },
					],
				},
				{
					name: "rumi-proto",
					features: {},
					dependencies: [{ name: "rumi-core", kind: null, optional: false, req: "^0.0.2" }],
				},
				{
					name: "rumi-kv",
					features: { registry: [] },
					dependencies: [
						{ name: "rumi-core", kind: null, optional: false, req: "^0.0.2" },
						{ name: "rumi-proto", kind: null, optional: true, req: "^0.0.2" },
					],
				},
				{
					name: "rumi-http",
					features: { registry: [] },
					dependencies: [
						{ name: "rumi-core", kind: null, optional: false, req: "^0.0.2" },
						{ name: "rumi-proto", kind: null, optional: true, req: "^0.0.2" },
					],
				},
				{
					name: "rumi-test",
					features: {},
					dependencies: [
						{ name: "rumi-core", kind: null, optional: false, req: "^0.0.2" },
						{ name: "rumi-kv", kind: null, optional: false, req: "^0.0.2" },
						{ name: "rumi-http", kind: null, optional: true, req: "^0.0.2" },
						{ name: "rumi-proto", kind: null, optional: true, req: "^0.0.2" },
					],
				},
				{
					name: "rumi-cli",
					features: {},
					dependencies: [
						{ name: "rumi-core", kind: null, optional: false, req: "^0.0.2" },
						{ name: "rumi-http", kind: null, optional: false, req: "^0.0.2" },
						{ name: "rumi-kv", kind: null, optional: false, req: "^0.0.2" },
						{ name: "rumi-proto", kind: null, optional: false, req: "^0.0.2" },
					],
				},
				{
					name: "xuma-crust-python",
					features: {},
					dependencies: [
						{ name: "rumi-core", kind: null, optional: false, req: "*" },
						{ name: "rumi-http", kind: null, optional: false, req: "*" },
						{ name: "rumi-kv", kind: null, optional: false, req: "*" },
						{ name: "rumi-proto", kind: null, optional: false, req: "^0.0.2" },
						{ name: "rumi-test", kind: null, optional: true, req: "*" },
					],
				},
				{
					name: "xuma-crust",
					features: {},
					dependencies: [
						{ name: "wasm-bindgen", kind: null, optional: false, req: "=0.2.127" },
						{ name: "rumi-core", kind: null, optional: false, req: "*" },
						{ name: "rumi-http", kind: null, optional: false, req: "*" },
						{ name: "rumi-kv", kind: null, optional: false, req: "*" },
						{ name: "rumi-proto", kind: null, optional: false, req: "^0.0.2" },
						{ name: "rumi-test", kind: null, optional: true, req: "*" },
					],
				},
				{
					name: "rumi-docs-tests",
					features: {},
					dependencies: [{ name: "rumi-core", kind: "dev", optional: false, req: "*" }],
				},
			],
		},
		bufGenYaml: [
			"version: v2",
			"clean: true",
			"plugins:",
			"  - remote: buf.build/community/neoeinstein-prost:v0.4.0",
			"  - remote: buf.build/community/neoeinstein-prost-serde:v0.3.0",
		].join("\n"),
		bufGenRustYaml: [
			"version: v2",
			"plugins:",
			"  - remote: buf.build/community/neoeinstein-prost:v0.4.0",
			"  - remote: buf.build/community/neoeinstein-prost-serde:v0.3.0",
		].join("\n"),
	};
}

function selfTest() {
	let failed = false;

	const clean = makeCleanFixture();
	const cleanProblems = checkAll({ ...clean, layerRank: LAYER_RANK, pending: new Set() });
	if (cleanProblems.length !== 0) {
		console.error(`self-test: clean fixture was flagged:\n  ${cleanProblems.join("\n  ")}`);
		failed = true;
	}

	const cases = [
		[
			"INV-CORE-DEPS forbidden dep",
			"INV-CORE-DEPS",
			(f) => {
				f.meta.packages[0].dependencies.push({ name: "thiserror", kind: null, optional: false, req: "^2" });
			},
		],
		[
			"INV-CORE-DEPS non-optional serde",
			"INV-CORE-DEPS",
			(f) => {
				f.meta.packages[0].dependencies.find((d) => d.name === "serde").optional = false;
			},
		],
		[
			"INV-LAYER-GRAPH unranked workspace crate",
			"INV-LAYER-GRAPH",
			(f) => {
				f.meta.packages.push({ name: "rumi-mystery", features: {}, dependencies: [] });
			},
		],
		[
			"INV-LAYER-GRAPH domain-to-domain edge",
			"INV-LAYER-GRAPH",
			(f) => {
				f.meta.packages
					.find((p) => p.name === "rumi-http")
					.dependencies.push({ name: "rumi-kv", kind: null, optional: false, req: "^0.0.2" });
			},
		],
		[
			"INV-LAYER-GRAPH upward edge",
			"INV-LAYER-GRAPH",
			(f) => {
				f.meta.packages
					.find((p) => p.name === "rumi-proto")
					.dependencies.push({ name: "rumi-http", kind: null, optional: false, req: "^0.0.2" });
			},
		],
		[
			"INV-LAYER-GRAPH/core-no-domain-feature",
			"INV-LAYER-GRAPH/core-no-domain-feature",
			(f) => {
				f.meta.packages[0].features.claude = ["serde"];
			},
		],
		[
			"INV-LOCKSTEP-PINS caret wasm-bindgen pin",
			"INV-LOCKSTEP-PINS",
			(f) => {
				f.meta.packages
					.find((p) => p.name === "xuma-crust")
					.dependencies.find((d) => d.name === "wasm-bindgen").req = "^0.2.127";
			},
		],
		[
			"INV-LOCKSTEP-PINS floating buf plugin tag",
			"INV-LOCKSTEP-PINS",
			(f) => {
				f.bufGenYaml = f.bufGenYaml.replace(":v0.4.0", "");
			},
		],
		[
			"INV-LOCKSTEP-PINS mismatched buf plugin tags",
			"INV-LOCKSTEP-PINS",
			(f) => {
				f.bufGenRustYaml = f.bufGenRustYaml.replace(":v0.4.0", ":v0.5.0");
			},
		],
		[
			"INV-LOCKSTEP-PINS missing clean in buf.gen.yaml",
			"INV-LOCKSTEP-PINS",
			(f) => {
				f.bufGenYaml = f.bufGenYaml.replace("clean: true", "");
			},
		],
		[
			"INV-LOCKSTEP-PINS clean: true in buf.gen.rust.yaml",
			"INV-LOCKSTEP-PINS",
			(f) => {
				f.bufGenRustYaml = `clean: true\n${f.bufGenRustYaml}`;
			},
		],
	];

	for (const [label, expectedTag, mutate] of cases) {
		const fixture = makeCleanFixture();
		mutate(fixture);
		const problems = checkAll({ ...fixture, layerRank: LAYER_RANK, pending: new Set() });
		if (!problems.some((p) => p.includes(expectedTag))) {
			console.error(`self-test: "${label}" did not fire (expected ${expectedTag})`);
			failed = true;
		}
	}

	// Verify pending gating suppresses the pending rule when listed in PENDING_RULES.
	const gated = makeCleanFixture();
	gated.meta.packages[0].features.claude = ["serde"];
	const gatedProblems = checkAll({ ...gated, layerRank: LAYER_RANK, pending: PENDING_RULES });
	if (gatedProblems.length !== 0) {
		console.error(`self-test: PENDING_RULES did not gate core-no-domain-feature: ${gatedProblems.join("; ")}`);
		failed = true;
	}

	console.log(
		failed
			? "check-structure self-test: FAILED"
			: `check-structure self-test: passed (${cases.length} bad fixtures caught, clean fixture and pending gate verified)`,
	);
	process.exit(failed ? 1 : 0);
}

if (process.argv.includes("--self-test")) selfTest();

const includePending = process.argv.includes("--include-pending");
const pending = includePending ? new Set() : PENDING_RULES;

const meta = JSON.parse(
	execFileSync(
		"cargo",
		["metadata", "--no-deps", "--manifest-path", "rumi/Cargo.toml", "--format-version", "1"],
		{ cwd: ROOT, encoding: "utf8", maxBuffer: 32 * 1024 * 1024 },
	),
);
const bufGenYaml = readFileSync(join(ROOT, "buf.gen.yaml"), "utf8");
const bufGenRustYaml = readFileSync(join(ROOT, "buf.gen.rust.yaml"), "utf8");

const problems = checkAll({ meta, bufGenYaml, bufGenRustYaml, layerRank: LAYER_RANK, pending });

if (problems.length) {
	for (const p of problems) console.error(p);
	process.exit(1);
}

const pendingNote = pending.size ? ` (pending: ${[...pending].join(", ")})` : "";
console.log(
	`check-structure: ${meta.packages.length} workspace crates ranked, core deps and lockstep pins verified${pendingNote}`,
);
