import { readFileSync } from "node:fs";
import { join } from "node:path";
import { copyRefusals } from "../src/cleanCopyJob.ts";
import { errorCodes, loadCrypto } from "../src/index.ts";

test("the error codes match the module's", async () => {
  const crypto = await loadCrypto();
  expect(crypto.moduleErrorCodes()).toEqual([...errorCodes]);
});

test("the codes match crates/ws-ffi/src/clean.rs", () => {
  const source = readFileSync(join(__dirname, "../../../crates/ws-ffi/src/clean.rs"), "utf8");
  const declared = [...source.matchAll(/^\s+[A-Z][A-Za-z]+ => "([a-z_]+)",$/gm)].map((m) => m[1]);
  expect(declared).toEqual([...copyRefusals]);
});
