// Writes the icon components into src/icons/generated. Run it with
// `pnpm --filter @whitespace/ui icons` after you change src/icons/icon-list.ts.
// Node runs this file directly by stripping the types, so it uses only
// syntax that can be erased.

import { mkdirSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { renderIconFiles } from "./icons.ts";

const require = createRequire(import.meta.url);
const sourceDir = dirname(require.resolve("@coolicons/svg/package.json"));
const outDir = fileURLToPath(new URL("../src/icons/generated/", import.meta.url));

const files = renderIconFiles(sourceDir);
mkdirSync(outDir, { recursive: true });
for (const existing of readdirSync(outDir)) {
  if (!(existing in files)) rmSync(join(outDir, existing));
}
for (const [name, content] of Object.entries(files)) {
  writeFileSync(join(outDir, name), content);
}
console.log(`Wrote ${Object.keys(files).length} files to ${outDir}`);
