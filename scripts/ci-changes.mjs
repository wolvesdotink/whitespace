// Says which CI jobs a pull request's changed paths can affect. Reads the
// changed paths from standard input, one on each line, and prints key=true or
// key=false lines for GITHUB_OUTPUT. The job `changes` of
// .github/workflows/ci.yml runs it for pull requests; pushes to main run every
// job regardless. Detection fails open: unknown paths return true.

import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

/** Folders that hold no Rust and that no Rust build reads, but for RUST_READ. */
const RUST_APART = ["apps/", "docs/", "packages/"];

/**
 * What the Rust jobs read inside RUST_APART: a file, or a folder with a slash
 * at its end. scripts/ci-changes.test.mjs fails when a Rust source names a path
 * that is missing here.
 */
const RUST_READ = [
  "apps/mobile/e2e/support/legal-texts/",
  "apps/mobile/public/robots.txt",
  "docs/comment-guideline.md",
  "docs/data-export-and-deletion.md",
  "docs/protocol/storage.md",
  // The job `crypto-targets` builds this module and compares it.
  "packages/crypto/scripts/",
  "packages/crypto/src/generated/",
  "packages/crypto/test/fixtures/",
];

/** Docs embedded or read by Rust code and release proofs. */
const RUST_READ_DOCS = [
  "docs/comment-guideline.md",
  "docs/data-export-and-deletion.md",
  "docs/protocol/storage.md",
];

/**
 * Workspace crates and client files that crypto-targets and crypto-aarch64
 * build or test (`ws-ffi --features messenger` and its transitive workspace
 * dependencies, and the encoder of photos for the web).
 * scripts/ci-changes.test.mjs checks this list against Cargo.toml.
 */
const CRYPTO_PATHS = [
  "crates/ws-crypto/",
  "crates/ws-protocol/",
  "crates/ws-mls/",
  "crates/ws-ffi/",
  "crates/ws-qr/",
  "crates/ws-video/",
  "crates/ws-avif/",
  "crates/ws-photo-web/",
  "crates/ws-native/libaom/",
  "crates/ws-native/src/libaom.rs",
  "packages/crypto/scripts/",
  "packages/crypto/src/generated/",
  "packages/crypto/test/fixtures/",
  "Cargo.toml",
  "Cargo.lock",
  "rust-toolchain.toml",
  ".github/workflows/ci.yml",
  "scripts/ci-changes.mjs",
];

/** Folders and files known not to affect crypto-targets or crypto-aarch64. */
const CRYPTO_APART_PREFIXES = [
  "apps/",
  "bins/",
  "crates/",
  "deploy/",
  "docs/",
  "fuzz/",
  "infra/",
  "packages/",
  "scripts/",
  ".github/workflows/",
  "api/",
];

const CRYPTO_APART_FILES = new Set([
  "AGENTS.md",
  "CONTRIBUTING.md",
  "LICENSE",
  "README.md",
  "SECURITY.md",
  "biome.json",
  "clippy.toml",
  "compose.yaml",
  "deny.toml",
  "jest.machine.cjs",
  "package.json",
  "pnpm-lock.yaml",
  "pnpm-workspace.yaml",
]);

/**
 * Paths under crates/ or bins/ that JS/TS tests read directly.
 * scripts/ci-changes.test.mjs fails when an app or package file names a Rust
 * path that is missing here.
 */
const JS_READ_RUST = [
  "crates/ws-native/libaom/build.sh",
  "crates/ws-phone-push/src/lib.rs",
  "crates/ws-ffi/src/media.rs",
  "crates/ws-ffi/src/clean.rs",
  "crates/modules/media/src/store/pictures.rs",
  "crates/ws-protocol/src/post/block.rs",
  "crates/ws-protocol/tests/vectors/collaborations-v1.json",
  "crates/ws-protocol/tests/vectors/connection-v1.json",
  "crates/ws-protocol/tests/vectors/identity-openers-v1.json",
  "crates/modules/payments/README.md",
  "crates/ws-video/tests/fixtures/",
  "crates/ws-imaging/tests/fixtures/",
];

const OTHER_WORKFLOWS = new Set([
  ".github/workflows/android.yml",
  ".github/workflows/ios.yml",
  ".github/workflows/ffmpeg.yml",
  ".github/workflows/fuzz.yml",
  ".github/workflows/phone-flows.yml",
]);

/** Integration tests of Rust that the job `client-hub` runs, with the encoder of photos. */
const CLIENT_E2E_TESTS = ["crates/ws-native/tests/photo.rs"];

function matches(path, list) {
  return list.some((entry) => (entry.endsWith("/") ? path.startsWith(entry) : path === entry));
}

function isRustIntegrationTest(path) {
  return (path.startsWith("crates/") || path.startsWith("bins/")) && path.includes("/tests/");
}

function isPlainMarkdown(path) {
  return (
    path.endsWith(".md") &&
    !matches(path, RUST_READ_DOCS) &&
    !path.startsWith("packages/ui/licenses/")
  );
}

/** Whether a change of this path can alter what the main Rust job says. */
export function reachesRust(path) {
  if (!RUST_APART.some((folder) => path.startsWith(folder))) return true;
  return matches(path, RUST_READ);
}

/** Whether a change of this path can alter crypto-targets or crypto-aarch64. */
export function reachesCrypto(path) {
  if (matches(path, CRYPTO_PATHS)) return true;
  if (CRYPTO_APART_FILES.has(path) || path.endsWith(".md")) return false;
  if (CRYPTO_APART_PREFIXES.some((prefix) => path.startsWith(prefix))) return false;
  return true;
}

/** Whether a change of this path can alter the js job (typecheck, unit tests, notices). */
export function reachesJs(path) {
  if (matches(path, JS_READ_RUST)) return true;
  if (OTHER_WORKFLOWS.has(path)) return false;
  if (
    path.startsWith("crates/") ||
    path.startsWith("bins/") ||
    path.startsWith("deploy/") ||
    path.startsWith("infra/") ||
    path.startsWith("fuzz/") ||
    path.startsWith("docs/")
  ) {
    return false;
  }
  if (path.endsWith(".md") && !path.startsWith("apps/") && !path.startsWith("packages/")) {
    return false;
  }
  return true;
}

/** Whether a change of this path can alter client-e2e (hub, native, mobile and admin browser tests). */
export function reachesClientE2e(path) {
  if (matches(path, JS_READ_RUST) || matches(path, RUST_READ_DOCS)) return true;
  if (OTHER_WORKFLOWS.has(path)) return false;
  if (path.startsWith("deploy/") || path.startsWith("infra/") || path.startsWith("fuzz/")) {
    return false;
  }
  if (path.startsWith("docs/") || isPlainMarkdown(path)) return false;
  if (isRustIntegrationTest(path)) return matches(path, CLIENT_E2E_TESTS);
  return true;
}

/** Whether a change of this path can alter the release archive or deploy proof. */
export function reachesRelease(path) {
  if (path.startsWith("apps/mobile/e2e/support/legal-texts/")) return true;
  if (matches(path, RUST_READ_DOCS)) return true;
  if (OTHER_WORKFLOWS.has(path)) return false;
  if (
    path.startsWith("infra/") ||
    path.startsWith("fuzz/") ||
    path.startsWith("docs/") ||
    path.startsWith("apps/mobile/e2e/") ||
    path.startsWith("apps/admin/e2e/")
  ) {
    return false;
  }
  if (isPlainMarkdown(path)) return false;
  if (isRustIntegrationTest(path)) return false;
  if (path.includes("/__tests__/") || /\.test\.[cm]?[jt]sx?$/.test(path)) return false;
  return true;
}

/** Computes all CI job gates for a list of changed repository paths. */
export function detectChanges(paths) {
  // No path at all is no answer, so everything runs.
  const empty = paths.length === 0;
  return {
    rust: empty || paths.some(reachesRust),
    crypto: empty || paths.some(reachesCrypto),
    js: empty || paths.some(reachesJs),
    client_e2e: empty || paths.some(reachesClientE2e),
    release: empty || paths.some(reachesRelease),
  };
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const paths = readFileSync(0, "utf8")
    .split("\n")
    .filter((path) => path !== "");
  const out = detectChanges(paths);
  for (const [key, value] of Object.entries(out)) {
    console.log(`${key}=${value}`);
  }
}
