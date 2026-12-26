// Runs the rules of scripts/rules.mjs over every file git tracks or would
// track, and prints each finding as path:line with what to do instead.
// Exits 1 on any finding. scripts/check.sh runs it with the other checks.

import { execFileSync, spawnSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import {
  countsAssertions,
  FILE_RULES,
  goodTests,
  hostileLints,
  isText,
  listedRoutes,
  migrationListed,
  operations,
  ratchet,
  routeTables,
  suppressedAssertions,
  testListed,
} from "./rules.mjs";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");

// Tracked files and new files that are not ignored, so a check sees a file
// before its first commit. Deleted files that are still in the index drop out.
const listed = execFileSync(
  "git",
  ["ls-files", "-z", "--cached", "--others", "--exclude-standard", "--deduplicate"],
  { cwd: root, encoding: "utf8" },
)
  .split("\0")
  .filter((path) => path !== "");

const cache = new Map();
const read = (path) => {
  if (!cache.has(path)) {
    let text = null;
    try {
      text = readFileSync(join(root, path), "utf8");
    } catch (error) {
      if (error.code !== "ENOENT") throw error;
    }
    cache.set(path, text);
  }
  return cache.get(path);
};

const files = new Set(listed.filter((path) => read(path) !== null));
const findings = [];
for (const path of files) {
  if (!isText(path)) continue;
  const text = read(path);
  for (const rule of FILE_RULES) findings.push(...rule(path, text));
}
// Exceptions to the panic lints are allowed one statement at a time, and
// counted in the report so a review sees them grow.
const hostile = hostileLints(files, read);
findings.push(...hostile.findings);
findings.push(...migrationListed(files, read));
findings.push(...testListed(files, read));
findings.push(...goodTests(files, read));

// Route tables restate the API; api/openapi.json is generated from the code
// and a test keeps it current.
const ops = operations(JSON.parse(read("api/openapi.json")));
const markdown = [...files].filter((path) => path.endsWith(".md"));
const routesOf = new Map(markdown.map((path) => [path, listedRoutes(path, read(path), ops)]));
for (const path of markdown) {
  // The routes the other files list, for a table that lists a part.
  const elsewhere = new Set(
    [...routesOf].filter(([other]) => other !== path).flatMap(([, routes]) => [...routes]),
  );
  findings.push(...routeTables(path, read(path), ops, elsewhere));
}

// Type assertions Biome cannot prove safe, in code outside tests, test
// support included. Tests cast on purpose to feed wrong types, so they are
// not counted. A place hidden with a biome-ignore comment still counts.
const ASSERTIONS_BASELINE = "scripts/baseline/type-assertions.json";
// Not through pnpm: after a pull it may install first, and prints that to stdout.
const biome = spawnSync(
  "node_modules/.bin/biome",
  [
    "lint",
    "--only=nursery/noUnsafeTypeAssertion",
    "--reporter=json",
    "--max-diagnostics=none",
    ".",
  ],
  // Biome exits 1 when it finds anything; the JSON on stdout is what counts.
  { cwd: root, encoding: "utf8", stdio: ["ignore", "pipe", "ignore"], maxBuffer: 1 << 26 },
);
if (biome.status !== 0 && biome.status !== 1) throw new Error(`biome failed: ${biome.status}`);
const counts = {};
for (const { location } of JSON.parse(biome.stdout).diagnostics) {
  if (!countsAssertions(location.path)) continue;
  counts[location.path] = (counts[location.path] ?? 0) + 1;
}
for (const path of files) {
  if (!countsAssertions(path)) continue;
  const hidden = suppressedAssertions(read(path));
  if (hidden > 0) counts[path] = (counts[path] ?? 0) + hidden;
}
findings.push(
  ...ratchet(
    "type-assertion",
    ASSERTIONS_BASELINE,
    JSON.parse(read(ASSERTIONS_BASELINE)),
    counts,
    "check the value first (a type guard, or one parse function at the boundary) so no `as` is needed. A biome-ignore comment does not take a place out of the count",
  ),
);

for (const { rule, path, line, message } of findings) {
  console.error(`${path}:${line}: [${rule}] ${message}`);
}
if (findings.length > 0) {
  console.error(
    `\n${findings.length} finding(s). To keep a finding of a per-line rule on purpose, add \`check-allow(<rule>): <reason>\`, with a reason of at least three words, in a comment after the code on its line or alone on the line above. type-assertion, hostile-lints, migration-listed, test-listed and good-test take no marker: see docs/engineering.md.`,
  );
  process.exit(1);
}
console.log(`scripts/check.mjs: ${files.size} files, no findings`);
console.log(
  `hostile-lints: ${hostile.exceptions.length} exception(s) to the panic lints${hostile.exceptions.length > 0 ? ":" : ""}`,
);
for (const { path, line, lints, reason } of hostile.exceptions) {
  console.log(`  ${path}:${line}: ${lints.join(", ")}: ${reason}`);
}
