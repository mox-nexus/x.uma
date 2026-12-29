#!/usr/bin/env node
/**
 * Assert that every `xuma ...` command appearing in the docs is one the binary
 * actually has.
 *
 * This exists because prose cannot fail a build: a how-to page can teach a
 * subcommand or flag the binary does not have, and nothing else would catch it.
 *
 * Scope is deliberately narrow: it checks the *shape* of a command — subcommand
 * and flags — against `xuma --help`. It does not execute them; a command that
 * needs a config file on disk is not something a docs check should be inventing.
 *
 * Usage: node scripts/check-doc-commands.mjs [--help-text <file>]
 */

import { readFileSync, readdirSync, statSync } from "node:fs";
import { join, relative } from "node:path";
import { spawnSync } from "node:child_process";

const ROOT = new URL("..", import.meta.url).pathname.replace(/\/$/, "");
const TARGETS = ["docs/content", "README.md"];

/** Collect .md files under a path (file or directory). */
function markdownFiles(path) {
	const abs = join(ROOT, path);
	if (statSync(abs).isFile()) return abs.endsWith(".md") ? [abs] : [];
	const out = [];
	for (const entry of readdirSync(abs)) {
		out.push(...markdownFiles(join(path, entry)));
	}
	return out;
}

/** Extract `xuma ...` invocations from fenced bash/shell blocks. */
function xumaCommands(file) {
	const text = readFileSync(file, "utf8");
	const found = [];
	const fence = /^```(bash|sh|shell|console)\n([\s\S]*?)^```/gm;
	let m;
	while ((m = fence.exec(text)) !== null) {
		const blockStart = text.slice(0, m.index).split("\n").length;
		m[2].split("\n").forEach((raw, i) => {
			// The command may be what a payload is piped into.
			const cmd = /(?:^|\| )(xuma .*)$/.exec(raw.replace(/^\$\s*/, "").trim())?.[1];
			if (cmd) found.push({ file, line: blockStart + 1 + i, cmd });
		});
	}
	return found;
}

/** Parse `xuma --help` into the set of subcommands and flags it advertises. */
function parseHelp(help) {
	const subcommands = new Set(["help"]);
	const flags = new Set();
	for (const line of help.split("\n")) {
		const sub = /^\s{2}([a-z][a-z-]*)\s/.exec(line);
		if (sub) subcommands.add(sub[1]);
		for (const f of line.matchAll(/(--[a-z][a-z-]*)/g)) flags.add(f[1]);
	}
	return { subcommands, flags };
}

const helpIdx = process.argv.indexOf("--help-text");

function readHelp() {
	if (helpIdx !== -1) return readFileSync(process.argv[helpIdx + 1], "utf8");
	const res = spawnSync(
		"cargo",
		["run", "-q", "--manifest-path", "crates/Cargo.toml", "-p", "xuma", "--", "--help"],
		{ cwd: ROOT, encoding: "utf8" },
	);
	const text = res.stdout ?? "";
	if (!text.includes("Commands:")) {
		console.error("check-doc-commands: could not read `xuma --help`; got:\n" + (text || res.stderr).slice(0, 500));
		process.exit(1);
	}
	return text;
}

const help = readHelp();

const { subcommands, flags } = parseHelp(help);
const AGENT_HOSTS = new Set(["claude_code", "antigravity"]);

const problems = [];
let checked = 0;

for (const target of TARGETS) {
	for (const file of markdownFiles(target)) {
		for (const { line, cmd } of xumaCommands(file)) {
			checked += 1;
			const tokens = cmd.split(/\s+/).slice(1);
			const where = `${relative(ROOT, file)}:${line}`;

			const head = tokens[0];
			if (head === undefined) continue;
			if (head.startsWith("-")) {
				if (!flags.has(head) && head !== "-h") {
					problems.push(`${where}: unknown flag '${head}'\n    ${cmd}`);
				}
			} else if (!subcommands.has(head)) {
				problems.push(
					`${where}: '${head}' is not a xuma subcommand (have: ${[...subcommands].sort().join(", ")})\n    ${cmd}`,
				);
			}

			for (const tok of tokens.slice(1)) {
				if (!tok.startsWith("--")) continue;
				const name = tok.split("=")[0];
				if (!flags.has(name)) {
					problems.push(`${where}: unknown flag '${name}'\n    ${cmd}`);
				}
			}

			if (head === "hook" && !AGENT_HOSTS.has(tokens[1])) {
				problems.push(`${where}: '${tokens[1]}' is not an agent host\n    ${cmd}`);
			}
		}
	}
}

if (checked === 0) {
	console.error("check-doc-commands: found no xuma commands at all — the extractor is broken");
	process.exit(1);
}

if (problems.length > 0) {
	console.error(`check-doc-commands: ${problems.length} problem(s) in ${checked} commands\n`);
	for (const p of problems) console.error(`  ${p}\n`);
	process.exit(1);
}

console.log(`check-doc-commands: ${checked} commands, all shapes match \`xuma --help\``);
