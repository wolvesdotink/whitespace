import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { copyRefusals } from "../src/cleanCopyJob.ts";
import { wasmBase64, wasmSha256 } from "../src/generated/wasm.ts";
import { errorCodes, fromBase64, loadCrypto } from "../src/index.ts";

test("loadCrypto loads the module once", async () => {
  const first = loadCrypto();
  const second = loadCrypto();
  expect(second).toBe(first);
  expect(await second).toBe(await first);
});

test("the error codes match the module's", async () => {
  const crypto = await loadCrypto();
  expect(crypto.moduleErrorCodes()).toEqual([...errorCodes]);
});

test.each([
  ["error.rs", errorCodes],
  ["clean.rs", copyRefusals],
])("the codes match crates/ws-ffi/src/%s", (file, codes) => {
  const source = readFileSync(join(__dirname, "../../../crates/ws-ffi/src", file), "utf8");
  const declared = [...source.matchAll(/^\s+[A-Z][A-Za-z]+ => "([a-z_]+)",$/gm)].map((m) => m[1]);
  expect(declared).toEqual([...codes]);
});

test("the embedded module has the hash its header names", () => {
  const bytes = fromBase64(wasmBase64);
  expect(createHash("sha256").update(bytes).digest("hex")).toBe(wasmSha256);
  // The module is WebAssembly: magic number and version 1.
  expect([...bytes.subarray(0, 8)]).toEqual([0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00]);
});
