// What the tests put in the place of the real thing stays out of the app. A
// build that held the passkeys of packages/crypto/test/passkeys.ts would keep
// every account's secret in plain memory, and nobody would see a difference.

import { readdirSync, readFileSync } from "node:fs";
import { join, relative } from "node:path";

const root = join(__dirname, "../../../..");
const SHIPPED = [
  "apps/mobile/src",
  "apps/admin/src",
  "packages/api-client/src",
  "packages/crypto/src",
  "packages/i18n/src",
  "packages/ui/src",
];
/** The folders of the app that hold tests and what they share. */
const TESTS = /(^|\/)(__tests__|testing)\//;
/** An import from such a folder, or from an entry of `@whitespace/crypto` for tests. */
const FORBIDDEN =
  /(?:from|import|import\(|require\()\s*["'][^"']*(?:\/(?:__tests__|testing|test)\/|@whitespace\/[a-z-]+\/test-)[^"']*["']/;

test("no source that ships imports what is for tests", () => {
  const files = SHIPPED.flatMap((folder) =>
    readdirSync(join(root, folder), { recursive: true, encoding: "utf8" })
      .filter((file) => /\.tsx?$/.test(file) && !TESTS.test(file))
      .map((file) => join(root, folder, file)),
  );
  expect(files.length).toBeGreaterThan(300);
  const found = files.filter((file) => FORBIDDEN.test(readFileSync(file, "utf8")));
  expect(found.map((file) => relative(root, file))).toEqual([]);
  // The rule sees the import it is about.
  expect('import { memoryPasskeys } from "@whitespace/crypto/test-passkeys";').toMatch(FORBIDDEN);
});
