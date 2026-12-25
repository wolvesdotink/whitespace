import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { reachesRust } from "./ci-changes.mjs";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");

test("a change of screens or prose alone needs no Rust job, and anything else does", () => {
  for (const [path, reaches] of [
    ["apps/mobile/src/feed/FeedScreen.tsx", false],
    ["docs/PLAN.md", false],
    ["packages/ui/src/index.ts", false],
    ["crates/ws-core/src/lib.rs", true],
    ["crates/ws-core/README.md", true],
    ["README.md", true],
    ["Cargo.lock", true],
    [".github/workflows/ci.yml", true],
    ["packages/crypto/src/generated/wasm.ts", true],
    ["a-new-folder/file", true],
  ]) {
    assert.equal(reachesRust(path), reaches, path);
  }
});

test("every file outside the crates that a Rust source names starts the Rust jobs", () => {
  const sources = execFileSync("git", ["ls-files", "crates/*.rs", "bins/*.rs", "fuzz/*.rs"], {
    cwd: root,
    encoding: "utf8",
  })
    .split("\n")
    .filter((path) => path !== "");
  const named = sources.flatMap((source) =>
    [
      ...readFileSync(join(root, source), "utf8").matchAll(
        /"\/?(?:\.\.\/)+((?:apps|docs|packages)\/[^"\n]+)"/g,
      ),
    ].map(([, path]) => ({ source, path })),
  );
  assert.ok(named.length > 5, "the search finds the paths");
  for (const { source, path } of named) {
    assert.ok(
      reachesRust(path) || reachesRust(`${path}/`),
      `${source} reads ${path}: add it to READ in scripts/ci-changes.mjs`,
    );
  }
});
