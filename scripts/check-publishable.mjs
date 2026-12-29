#!/usr/bin/env node
/**
 * Check what `just publish-dry` cannot: that each published crate has the
 * metadata crates.io shows, that the API docs cover exactly the published
 * crates, and that every install line in the docs names a package the release
 * workflow publishes, at the version it would publish. Also that CHANGELOG.md
 * opens with this version and the directive to release it (D-087).
 */

import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { join } from "node:path";

const ROOT = new URL("..", import.meta.url).pathname.replace(/\/$/, "");

const meta = JSON.parse(
	execFileSync(
		"cargo",
		["metadata", "--no-deps", "--manifest-path", "crates/Cargo.toml", "--format-version", "1"],
		{ cwd: ROOT, encoding: "utf8", maxBuffer: 32 * 1024 * 1024 },
	),
);

const unpublishable = new Set(
	meta.packages.filter((p) => Array.isArray(p.publish) && p.publish.length === 0).map((p) => p.name),
);
const publishable = meta.packages.filter((p) => !unpublishable.has(p.name));

const problems = [];
const missingMetadata = [];

for (const pkg of publishable) {
	for (const field of ["description", "readme", "keywords", "categories", "license", "repository"]) {
		const v = pkg[field];
		if (v === null || v === undefined || (Array.isArray(v) && v.length === 0)) {
			missingMetadata.push(`${pkg.name} has no ${field}`);
		}
	}
}

console.log(`publishable: ${publishable.map((p) => p.name).sort().join(", ")}`);
console.log(`publish = false: ${[...unpublishable].sort().join(", ")}\n`);

if (problems.length || missingMetadata.length) {
	for (const p of problems) console.error(`  BLOCKER  ${p}`);
	for (const m of missingMetadata) console.error(`  metadata ${m}`);
	console.error("\ncheck-publishable: failed");
	process.exit(1);
}


const wanted = publishable.map((p) => p.name);

// ═══════════════════════════════════════════════════════════════════════════
// Do the API-doc builds document exactly the published crates?
// ═══════════════════════════════════════════════════════════════════════════
//
// `cargo doc` with no crate list documents `default-members`, which put two
// `publish = false` internals on the public site and left out `xuma-config`.
// The fix is a named list — which now exists in three places (`just doc`,
// `just docs-rust`, and `docs.yml`, which cannot call `just` because no
// workflow in this repo has it on the image). Three hand-maintained copies of
// a list is precisely the shape that drifted for `release.yml`, so it is
// checked rather than trusted. Order is not compared: `-p` order is irrelevant
// to cargo.

const DOC_SOURCES = ["justfile", ".github/workflows/docs.yml"];
const publishedNames = new Set(wanted);
let docCommands = 0;

for (const file of DOC_SOURCES) {
	const text = readFileSync(join(ROOT, file), "utf8");
	for (const line of text.split("\n")) {
		if (!line.includes("cargo doc")) continue;
		if (line.trimStart().startsWith("#")) continue; // a comment about the command
		docCommands += 1;
		const named = new Set([...line.matchAll(/-p\s+([A-Za-z0-9_-]+)/g)].map((m) => m[1]));
		if (named.size === 0) {
			problems.push(`${file}: a \`cargo doc\` names no crates, so it documents default-members`);
			continue;
		}
		for (const n of publishedNames) {
			if (!named.has(n)) problems.push(`${file}: \`cargo doc\` omits ${n}, which is published`);
		}
		for (const n of named) {
			if (!publishedNames.has(n)) problems.push(`${file}: \`cargo doc\` documents ${n}, which is not published`);
		}
	}
}

// A control for the loop itself: if the commands are renamed away, this check
// silently passes on zero input, which is the failure mode it exists to catch.
if (docCommands === 0) {
	problems.push(`no \`cargo doc\` command found in ${DOC_SOURCES.join(", ")} — this check saw nothing`);
}

console.log(`api docs: ${docCommands} \`cargo doc\` command(s), all naming the ${publishedNames.size} published crates`);
// ═══════════════════════════════════════════════════════════════════════════
// Is every package the docs tell you to install actually published by a workflow?
// ═══════════════════════════════════════════════════════════════════════════
//
// This is the gap E8 was. Two documents said `bun add xuma` for four
// months while no workflow built, packed or pushed it — a promise with nothing
// behind it, and nothing that could notice. The Cargo half of this file already
// derives its answer from `cargo metadata`; the npm and PyPI artifacts had no
// equivalent, which is exactly why they were the half that drifted.
//
// An install line in the docs is a promise. This asserts each one has a
// publisher.

const INSTALL =
	/^\s*(uv add|pip install|bun add|npm install|cargo add|cargo install)\s+(@?[a-z0-9][a-z0-9@=./_-]*|\.)(?: --version (\S+))?/gm;

const DOC_ROOTS = [
	"README.md",
	"docs/content/getting-started/python.md",
	"docs/content/getting-started/typescript.md",
	"docs/content/getting-started/rust.md",
	"crates/core/README.md",
	"crates/cli/README.md",
	"crates/crusts/python/README.md",
	"crates/crusts/wasm/README.md",
];

const workflow = readFileSync(join(ROOT, ".github/workflows/release.yml"), "utf8");

/**
 * `registry:name` for everything the workflow uploads. Keyed by registry as well as
 * name, because `xuma` is a crate on crates.io and a different package on PyPI.
 */
const published = new Set();
if (/cargo publish --workspace --manifest-path/.test(workflow)) for (const n of wanted) published.add(`crates.io:${n}`);
if (/gh-action-pypi-publish/.test(workflow)) published.add("pypi:xuma");
if (/npm publish/.test(workflow)) published.add("npm:@mox-labs/xuma");

/** Which registry an install command reaches for. */
const REGISTRY = {
	"uv add": "pypi",
	"pip install": "pypi",
	"bun add": "npm",
	"npm install": "npm",
	"cargo add": "crates.io",
	"cargo install": "crates.io",
};

// `cargo install --path .` is a build-from-source instruction, not a registry
// package.
const NOT_A_PACKAGE = new Set([".", "--path"]);

const VERSION = publishable[0].version;
/** PEP 440 spells `0.1.0-alpha.1` as `0.1.0a1`. */
const PYTHON_VERSION = VERSION.replace(/-(alpha|beta|rc)\.(\d+)$/, (_, kind, n) => `${{ alpha: "a", beta: "b", rc: "rc" }[kind]}${n}`);

const [heading, , directive] = readFileSync(join(ROOT, "CHANGELOG.md"), "utf8").split(/^## /m)[1]?.split("\n") ?? [];
if (heading !== VERSION || !/^Directed by the maintainer on \d{4}-\d{2}-\d{2}\.$/.test(directive)) {
	problems.push(`CHANGELOG.md must open with "## ${VERSION}", a blank line, and "Directed by the maintainer on <date>."`);
}

const promises = new Map();
for (const file of DOC_ROOTS) {
	const text = readFileSync(join(ROOT, file), "utf8");
	for (const m of text.matchAll(INSTALL)) {
		const [name, version = m[3]] = m[2].split(/==|(?<=.)@/);
		const tool = m[1];
		if (NOT_A_PACKAGE.has(name)) continue;
		const key = `${REGISTRY[tool]}:${name}`;
		const release = tool === "uv add" ? PYTHON_VERSION : VERSION;
		if (published.has(key) && version !== undefined && version !== release) {
			problems.push(`${file} installs ${name} ${version}, but the next release is ${release}`);
		}
		if (!promises.has(key)) promises.set(key, file);
	}
}

if (promises.size === 0) {
	problems.push(`no install commands found in ${DOC_ROOTS.length} documents — this check saw nothing`);
}

for (const [key, where] of promises) {
	if (!published.has(key)) {
		const [registry, name] = key.split(/:(.*)/);
		problems.push(`${where} says to install \`${name}\` from ${registry}, but release.yml does not publish it there`);
	}
}

console.log(`install promises: ${promises.size} package(s) named in docs, all published by release.yml`);

if (problems.length) {
	for (const p of problems) console.error(`  BLOCKER  ${p}`);
	console.error("\ncheck-publishable: failed");
	process.exit(1);
}

console.log("check-publishable: ok");
