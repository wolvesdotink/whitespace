// Writes each text file and WebAssembly module of the web apps in the folders it
// is given a second time, compressed as small as Brotli makes it, as <file>.br. Caddy sends that
// one to a browser that takes it, and compresses nothing itself.
//
//   node deploy/compress.mjs <folder>...
//
// Run it last: a page that changes afterwards would be sent as it was before.

import { readdir, readFile, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { promisify } from "node:util";
import { brotliCompress, constants } from "node:zlib";

// Pictures are compressed already.
const LOOSE = /\.(css|html|js|json|ttf|wasm)$/;

const folders = process.argv.slice(2);
if (folders.length === 0) throw new Error("usage: node deploy/compress.mjs <folder>...");

const pack = promisify(brotliCompress);

/** Writes the packed copy of `file`. Node packs four files at once. */
async function copy(file) {
  const bytes = await readFile(file);
  const params = { [constants.BROTLI_PARAM_SIZE_HINT]: bytes.length };
  await writeFile(`${file}.br`, await pack(bytes, { params }));
}

for (const folder of folders) {
  const names = await readdir(folder, { recursive: true });
  await Promise.all(
    names.filter((name) => LOOSE.test(name)).map((name) => copy(join(folder, name))),
  );
}
