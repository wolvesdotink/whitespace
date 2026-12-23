// The client core is a chunk of its own that the app loads after it
// starts (`loadCore` in session/environment.ts), so the first screen does
// not wait for 1.63 MB of WebAssembly. Any import of `@whitespace/crypto`,
// or of a subpath of it, that is not a type import puts the core into the
// bundle every start loads: a value import, a bare or side-effect import,
// a `require`, or a dynamic `import(` anywhere but the session's loader.
// That holds for the app's sources and for the design system's, which the
// app bundles. Only the tests and their helpers may import values. A scan
// of sources cannot see an import that reaches the core through another
// package; the `slow-core` browser spec is the gate for that. Five
// subpaths hold no core, the image header check, the frame's ratio, the web
// decoder and the feed of the player, which the admin app shares, and the
// contract of the store of conversations: they may be imported, and the last
// test names every file they bring along.

import { readdirSync, readFileSync, statSync } from "node:fs";
import { join, relative } from "node:path";

const APP = join(__dirname, "..");
const UI = join(__dirname, "../../../../packages/ui/src");
const SKIPPED = new Set(["__tests__", "testing"]);
/** The one file that may load the core, by a dynamic import. */
const LOADER = "apps/mobile/src/session/environment.ts";

function sources(directory: string): string[] {
  return readdirSync(directory).flatMap((name) => {
    const path = join(directory, name);
    if (statSync(path).isDirectory()) return SKIPPED.has(name) ? [] : sources(path);
    // Metro takes a `.native` file for iOS and Android alone.
    return /(?<!\.native)\.tsx?$/.test(name) ? [path] : [];
  });
}

/** The subpaths of the package that hold no core, and their files. */
const CORE_FREE = {
  feed: "feed.ts",
  "image-header": "imageHeader.ts",
  "image-ratio": "imageRatio.ts",
  "web-decoder": "webDecoder.ts",
  "message-store": "messageStore.ts",
};

/** The package or a subpath of it but those, in either kind of quotes. */
const CORE = String.raw`(["'])@whitespace\/crypto(?:\/(?!(?:${Object.keys(CORE_FREE).join("|")})["'])[^"']*)?\1`;

/** Space and comments, which may stand between `import` or `require`, the parenthesis and the name. */
const GAP = String.raw`(?:\s|\/\*[\s\S]*?\*\/|\/\/[^\n]*\n)*`;

/**
 * The imports of the core's package in `text` that bring it in at run time.
 * `loader` says whether the file may import it dynamically.
 */
function coreImports(text: string, loader = false): string[] {
  const found = (pattern: string) =>
    [...text.matchAll(new RegExp(pattern, "g"))].map((match) => match[0]);
  const statements = found(String.raw`\b(?:import|export)\s[^;]*?\sfrom\s*${CORE}`).filter(
    (statement) => !/^(?:import|export)\s+type\s/.test(statement),
  );
  return [
    ...statements,
    ...found(String.raw`\bimport${GAP}${CORE}`),
    ...found(String.raw`\brequire${GAP}\(${GAP}${CORE}`),
    ...(loader ? [] : found(String.raw`\bimport${GAP}\(${GAP}${CORE}`)),
  ];
}

it("takes only types from the client core's package, in the app and in the design system", () => {
  const root = join(APP, "../../..");
  const found = [...sources(APP), ...sources(UI)].flatMap((path) => {
    const file = relative(root, path);
    return coreImports(readFileSync(path, "utf8"), file === LOADER).map(
      (statement) => `${file}: ${statement.replace(/\s+/g, " ")}`,
    );
  });
  expect(found).toEqual([]);
});

it("finds every form of import that brings the core in", () => {
  expect(coreImports('import type { Post } from "@whitespace/crypto";')).toEqual([]);
  expect(coreImports('import type * as Core from "@whitespace/crypto";')).toEqual([]);
  expect(coreImports('export type { Post } from "@whitespace/crypto";')).toEqual([]);
  for (const form of [
    'import {\n  type Post,\n  hintsFit,\n} from "@whitespace/crypto";',
    'import * as core from "@whitespace/crypto";',
    'export { hintsFit } from "@whitespace/crypto";',
    'import "@whitespace/crypto";',
    "import '@whitespace/crypto';",
    'import { png } from "@whitespace/crypto/test-png";',
    'const core = require("@whitespace/crypto");',
    'const core = await import("@whitespace/crypto");',
    'const core = await import(/* webpackChunkName: "core" */ "@whitespace/crypto");',
    'const core = await import(\n  // the core\n  "@whitespace/crypto"\n);',
    'const core = require(/* x */ "@whitespace/crypto");',
    'import /* x */ "@whitespace/crypto";',
  ]) {
    expect([form, coreImports(form)]).toEqual([form, [expect.any(String)]]);
  }
  expect(coreImports('const core = () => import("@whitespace/crypto");', true)).toEqual([]);
  expect(coreImports('import { headerSize } from "@whitespace/crypto/image-header";')).toEqual([]);
});

it("keeps the core-free subpaths free of the core", () => {
  const brought = new Set<string>(Object.values(CORE_FREE));
  // A set hands out what is added while it is read.
  for (const name of brought) {
    const text = readFileSync(join(APP, "../../../packages/crypto/src", name), "utf8");
    for (const [, from] of text.matchAll(/^import (?!type )[^"]*"([^"]+)"/gm)) {
      if (from !== undefined) brought.add(from.replace("./", ""));
    }
  }
  expect([...brought].sort()).toEqual([
    "choice.ts",
    "feed.ts",
    "imageHeader.ts",
    "imageRatio.ts",
    "messageStore.ts",
    "refusal.ts",
    "webDecoder.ts",
  ]);
});
