import { loadCrypto } from "../src/index.ts";
import { hexOf } from "./helpers.ts";

test("a root key reads back from its phrase, and a text that is none says why", async () => {
  const crypto = await loadCrypto();
  const root = crypto.generateRootKey();
  const words = root.phrase().split(" ");
  const read = crypto.readPhrase(words.join("\n").toUpperCase());
  expect(read.ok && hexOf(read.rootKey.keyId)).toBe(hexOf(root.keyId));
  const faults = [words.with(6, "whitespace"), words.slice(1), Array(24).fill("abandon")].map(
    (wrong) => crypto.readPhrase(wrong.join(" ")),
  );
  expect(faults).toEqual([
    { ok: false, fault: { kind: "wrong_word", position: 7 } },
    { ok: false, fault: { kind: "wrong_count" } },
    { ok: false, fault: { kind: "wrong_checksum" } },
  ]);
});
