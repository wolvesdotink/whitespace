// The client core is a script and a module of its own that the app loads beside its
// start (ahead.ts and `loadCore` in session/environment.ts), so the first script
// does not wait for them. Any import of `@whitespace/crypto`,
// or of a subpath of it, that is not a type import puts the core into the
// bundle every start loads: a value import, a bare or side-effect import,
// a `require`, or a dynamic `import(` anywhere but in those two files.
// That holds for the app's sources and for the design system's, which the
// app bundles. Only the tests and their helpers may import values. A scan
// of sources cannot see an import that reaches the core through another
// package; `buildExport` of the browser suite is the gate for that. Eight
// subpaths hold no core, the image header check, the frame's ratio, the web
// decoder and the feed of the player, which the admin app shares, the
// contract of the store of conversations, the passkeys, the encoder of photos
// and what fetches the modules, which are files of their own: they may be
// imported, and the last test names every file they bring along.

import { readdirSync, readFileSync, statSync } from "node:fs";
import { join, relative } from "node:path";

const APP = join(__dirname, "..");
const UI = join(__dirname, "../../../../packages/ui/src");
const SKIPPED = new Set(["__tests__", "testing"]);
/** The files that may load the core, by a dynamic import: the session's, and the one that asks ahead of it. */
const LOADERS = ["apps/mobile/src/session/environment.ts", "apps/mobile/src/ahead.ts"];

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
  "core-module": "modules.web.ts",
  feed: "feed.ts",
  "image-header": "imageHeader.ts",
  "image-ratio": "imageRatio.ts",
  "web-decoder": "webDecoder.ts",
  "message-store": "messageStore.ts",
  passkey: "passkey.ts",
  "web-photo": "webPhoto.ts",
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
    return coreImports(readFileSync(path, "utf8"), LOADERS.includes(file)).map(
      (statement) => `${file}: ${statement.replace(/\s+/g, " ")}`,
    );
  });
  expect(found).toEqual([]);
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
    "fetchModule.ts",
    "generated/messenger.wasm",
    "generated/photo.wasm",
    "generated/ws_ffi.wasm",
    "imageHeader.ts",
    "imageRatio.ts",
    "messageStore.ts",
    "modules.web.ts",
    "newSecret.ts",
    "once.ts",
    "passkey.ts",
    "refusal.ts",
    "webDecoder.ts",
    "webPhoto.ts",
  ]);
});
