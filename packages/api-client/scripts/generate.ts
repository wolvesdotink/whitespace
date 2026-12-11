// Writes src/generated from api/openapi.json. Run it with
// `pnpm --filter @whitespace/api-client generate` after the spec changes.
// With --print it writes nothing and prints the files as JSON instead, which
// the drift test uses. Node runs this file directly by stripping the types.

import { mkdirSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { render } from "./render.ts";

const outDir = fileURLToPath(new URL("../src/generated/", import.meta.url));
const files = await render();

if (process.argv.includes("--print")) {
  process.stdout.write(JSON.stringify(files));
} else {
  mkdirSync(outDir, { recursive: true });
  for (const existing of readdirSync(outDir)) {
    if (!(existing in files)) rmSync(join(outDir, existing));
  }
  for (const [name, content] of Object.entries(files)) {
    writeFileSync(join(outDir, name), content);
  }
  console.log(`Wrote ${Object.keys(files).length} files to ${outDir}`);
}
