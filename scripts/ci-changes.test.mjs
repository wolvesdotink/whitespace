import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import {
  reachesClientE2e,
  reachesCrypto,
  reachesJs,
  reachesRelease,
  reachesRust,
} from "./ci-changes.mjs";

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
    ["packages/crypto/src/generated/ws_ffi.wasm", true],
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
      `${source} reads ${path}: add it to RUST_READ in scripts/ci-changes.mjs`,
    );
  }
});

test("crypto jobs run only for ws-ffi, its transitive workspace crates, and build files", () => {
  for (const [path, reaches] of [
    ["crates/ws-crypto/src/lib.rs", true],
    ["crates/ws-protocol/src/lib.rs", true],
    ["crates/ws-mls/src/lib.rs", true],
    ["crates/ws-ffi/src/lib.rs", true],
    ["crates/ws-qr/src/lib.rs", true],
    ["crates/ws-video/src/lib.rs", true],
    ["packages/crypto/src/generated/ws_ffi.wasm", true],
    ["packages/crypto/scripts/build-wasm.sh", true],
    ["Cargo.lock", true],
    ["rust-toolchain.toml", true],
    [".github/workflows/ci.yml", true],
    ["bins/ws-api/src/main.rs", false],
    ["crates/modules/posts/src/lib.rs", false],
    ["crates/ws-storage/src/lib.rs", false],
    ["apps/mobile/src/feed/FeedScreen.tsx", false],
    ["docs/PLAN.md", false],
    ["deploy/release.sh", false],
    ["a-new-folder/file", true],
  ]) {
    assert.equal(reachesCrypto(path), reaches, path);
  }
});

test("every workspace crate ws-ffi depends on starts the crypto jobs", () => {
  const seen = new Set(["ws-ffi"]);
  const queue = ["ws-ffi"];
  while (queue.length > 0) {
    const crate = queue.pop();
    const manifest = readFileSync(join(root, "crates", crate, "Cargo.toml"), "utf8");
    for (const [, dep] of manifest.matchAll(/^(ws-[a-z0-9-]+)\s*=/gm)) {
      if (!seen.has(dep)) {
        seen.add(dep);
        queue.push(dep);
      }
    }
  }
  assert.ok(seen.size >= 4, "ws-ffi workspace dependencies are discovered");
  for (const crate of seen) {
    assert.equal(
      reachesCrypto(`crates/${crate}/src/lib.rs`),
      true,
      `ws-ffi depends on ${crate}: add crates/${crate}/ to CRYPTO_PATHS`,
    );
  }
});

test("js, client-e2e and release gates skip unaffected paths and fail open", () => {
  assert.equal(reachesJs("crates/modules/posts/src/lib.rs"), false);
  assert.equal(reachesJs("deploy/setup.sh"), false);
  assert.equal(reachesJs("docs/PLAN.md"), false);
  assert.equal(reachesJs("Cargo.lock"), true);
  assert.equal(reachesJs("api/openapi.json"), true);
  assert.equal(reachesJs("apps/mobile/src/index.ts"), true);
  assert.equal(reachesJs("crates/ws-ffi/src/media.rs"), true);
  assert.equal(reachesJs("a-new-folder/file"), true);

  assert.equal(reachesClientE2e("docs/PLAN.md"), false);
  assert.equal(reachesClientE2e("deploy/setup.sh"), false);
  assert.equal(reachesClientE2e("crates/modules/posts/tests/posts.rs"), false);
  assert.equal(reachesClientE2e("crates/ws-native/tests/photo.rs"), true);
  assert.equal(reachesClientE2e("bins/ws-api/src/main.rs"), true);
  assert.equal(reachesClientE2e("apps/mobile/src/index.ts"), true);
  assert.equal(reachesClientE2e("crates/ws-video/tests/fixtures/good.mp4"), true);
  assert.equal(reachesClientE2e("a-new-folder/file"), true);

  assert.equal(reachesRelease("docs/PLAN.md"), false);
  assert.equal(reachesRelease("infra/main.tf"), false);
  assert.equal(reachesRelease("apps/mobile/e2e/specs/feed.e2e.ts"), false);
  assert.equal(reachesRelease("apps/mobile/src/__tests__/feed.test.tsx"), false);
  assert.equal(reachesRelease("crates/modules/posts/tests/posts.rs"), false);
  assert.equal(reachesRelease("apps/mobile/e2e/support/legal-texts/en.md"), true);
  assert.equal(reachesRelease("docs/comment-guideline.md"), true);
  assert.equal(reachesRelease("apps/mobile/src/index.ts"), true);
  assert.equal(reachesRelease("deploy/release.sh"), true);
  assert.equal(reachesRelease("a-new-folder/file"), true);
});

test("every file under crates or bins that an app or package reads starts the js and client-e2e jobs", () => {
  const sources = execFileSync(
    "git",
    [
      "ls-files",
      "apps/*.ts",
      "apps/*.tsx",
      "apps/*.js",
      "apps/*.mjs",
      "apps/*.cjs",
      "packages/*.ts",
      "packages/*.tsx",
      "packages/*.js",
      "packages/*.mjs",
      "packages/*.cjs",
    ],
    { cwd: root, encoding: "utf8" },
  )
    .split("\n")
    .filter((path) => path !== "");
  const named = sources.flatMap((source) =>
    [
      ...readFileSync(join(root, source), "utf8").matchAll(
        /"\/?(?:\.\.\/)+((?:crates|bins)\/[^"\n]+)"/g,
      ),
    ].map(([, path]) => ({ source, path })),
  );
  assert.ok(named.length > 5, "the search finds Rust paths read by JS");
  for (const { source, path } of named) {
    assert.ok(
      reachesJs(path) || reachesJs(`${path}/`),
      `${source} reads ${path}: add it to JS_READ_RUST in scripts/ci-changes.mjs`,
    );
    assert.ok(
      reachesClientE2e(path) || reachesClientE2e(`${path}/`),
      `${source} reads ${path}: add it to JS_READ_RUST in scripts/ci-changes.mjs`,
    );
  }
});
