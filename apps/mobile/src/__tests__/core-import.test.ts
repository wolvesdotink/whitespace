// The client core is a chunk of its own that the app loads after it
// starts (`loadCore` in session/environment.ts), so the first screen does
// not wait for 1.28 MB of WebAssembly. A static import of a value from
// `@whitespace/crypto` anywhere in the app puts the core into the bundle
// every start loads; a type import costs nothing. Only the tests and their
// helpers may import values.

import { readdirSync, readFileSync, statSync } from "node:fs";
import { join, relative } from "node:path";

const ROOT = join(__dirname, "..");
const SKIPPED = new Set(["__tests__", "testing"]);

function sources(directory: string): string[] {
  return readdirSync(directory).flatMap((name) => {
    const path = join(directory, name);
    if (statSync(path).isDirectory()) return SKIPPED.has(name) ? [] : sources(path);
    return /\.tsx?$/.test(name) ? [path] : [];
  });
}

/** The import and export statements of `text` that take values from the core's package. */
function valueImportsOfCore(text: string): string[] {
  const statements = text.match(/(?:import|export)\s[^;]*?from\s+"@whitespace\/crypto"/g) ?? [];
  return statements.filter((statement) => !/^(?:import|export)\s+type\s/.test(statement));
}

it("takes only types from the client core's package, which the app loads on its own", () => {
  const found = sources(ROOT).flatMap((path) =>
    valueImportsOfCore(readFileSync(path, "utf8")).map(
      (statement) => `${relative(ROOT, path)}: ${statement.replace(/\s+/g, " ")}`,
    ),
  );
  expect(found).toEqual([]);
});

it("tells a value import from a type import", () => {
  expect(valueImportsOfCore('import type { Post } from "@whitespace/crypto";')).toEqual([]);
  expect(
    valueImportsOfCore('import {\n  type Post,\n  hintsFit,\n} from "@whitespace/crypto";'),
  ).toHaveLength(1);
  expect(valueImportsOfCore('import * as core from "@whitespace/crypto";')).toHaveLength(1);
});
