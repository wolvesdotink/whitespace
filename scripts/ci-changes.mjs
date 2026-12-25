// Says whether a change can alter the result of the CI jobs that only build
// and test Rust. Reads the changed paths from standard input, one on each
// line, and prints `rust=true` or `rust=false` for GITHUB_OUTPUT. The job
// `changes` of .github/workflows/ci.yml runs it for pull requests.

import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

/** Folders that hold no Rust and that no Rust build reads, but for READ. */
const APART = ["apps/", "docs/", "packages/"];

/**
 * What the Rust jobs read inside those folders: a file, or a folder with a
 * slash at its end. scripts/ci-changes.test.mjs fails when a Rust source
 * names a path that is missing here.
 */
const READ = [
  "apps/mobile/e2e/support/legal-texts/",
  "apps/mobile/public/robots.txt",
  "docs/comment-guideline.md",
  "docs/data-export-and-deletion.md",
  "docs/protocol/storage.md",
  // The job `crypto-wasm-build` builds this module and compares it.
  "packages/crypto/scripts/",
  "packages/crypto/src/generated/",
  "packages/crypto/test/fixtures/",
];

/** Whether a change of this path can alter what a Rust job says. */
export function reachesRust(path) {
  if (!APART.some((folder) => path.startsWith(folder))) return true;
  return READ.some((read) => (read.endsWith("/") ? path.startsWith(read) : path === read));
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const paths = readFileSync(0, "utf8")
    .split("\n")
    .filter((path) => path !== "");
  // No path at all is no answer, so everything runs.
  console.log(`rust=${paths.length === 0 || paths.some(reachesRust)}`);
}
