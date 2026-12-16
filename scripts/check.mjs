// Runs the rules of scripts/rules.mjs over every file git tracks or would
// track, and prints each finding as path:line with what to do instead.
// Exits 1 on any finding. scripts/check.sh runs it with the other checks.

import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { FILE_RULES, isText } from "./rules.mjs";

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

for (const { rule, path, line, message } of findings) {
  console.error(`${path}:${line}: [${rule}] ${message}`);
}
if (findings.length > 0) {
  console.error(
    `\n${findings.length} finding(s). To keep one on purpose, add \`check-allow(<rule>): <reason>\` in a comment on its line or the line above.`,
  );
  process.exit(1);
}
console.log(`scripts/check.mjs: ${files.size} files, no findings`);
