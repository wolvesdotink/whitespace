// The key file: what the app writes for a person, and what it takes back.

import { readFileSync } from "node:fs";
import { join } from "node:path";
import { loadCrypto, newKeyFile, openKeyFile, toHex, type WhitespaceCrypto } from "../src/index.ts";

let crypto: WhitespaceCrypto;
beforeAll(async () => {
  crypto = await loadCrypto();
});

const NOTICE = "Diese Datei öffnet ein Konto.\nWer sie hat, hat das Konto.";
const bytesOf = (text: string) => new TextEncoder().encode(text);
const textOf = (bytes: Uint8Array) => new TextDecoder().decode(bytes);

test("a file opens to the opener that it was made for, and each one has its own", () => {
  const [one, two] = [newKeyFile(crypto, NOTICE), newKeyFile(crypto, NOTICE)];
  const read = openKeyFile(crypto, one.bytes);
  expect(read).toMatchObject({ opener: one.opener, name: one.name, account: null });
  expect(read?.secret).toHaveLength(32);
  expect(two.opener).not.toBe(one.opener);
  expect(textOf(one.bytes).startsWith(`${NOTICE}\n\n`)).toBe(true);
  expect(one.name).toBe(`whitespace-key-${one.opener.slice(0, 4)}.txt`);
});

// The opener "key-file" of the protocol's vectors, as a file.
const vectors: { openers: { name: string; secret: string; public_key_hash: string }[] } =
  JSON.parse(
    readFileSync(
      join(__dirname, "../../../crates/ws-protocol/tests/vectors/identity-openers-v1.json"),
      "utf8",
    ),
  );
const known = vectors.openers.find(({ name }) => name === "key-file");
const LINE = `whitespace-key-1:${"e2".repeat(32)}:a5e7b2426eb23118`;

test("the line of the protocol's example is what every version reads", () => {
  for (const text of [LINE, `Other words.\r\n${LINE}\r\nAnd more.`, `\ufeff${LINE}`]) {
    const read = openKeyFile(crypto, bytesOf(text));
    expect(read?.opener).toBe(known?.public_key_hash);
    expect(toHex(read?.secret ?? new Uint8Array())).toBe(known?.secret);
  }
});

test("no other text and no damaged line gives a key", () => {
  const damaged = Array.from(LINE, (letter, at) => {
    const other = letter === "0" ? "1" : "0";
    return `${LINE.slice(0, at)}${other}${LINE.slice(at + 1)}`;
  });
  const cut = Array.from(LINE, (_, at) => LINE.slice(0, at));
  const longer = [`${LINE}0`, `${LINE} `, `Key: ${LINE}`, ` ${LINE}`, `a\n\ufeff${LINE}`];
  const upper = LINE.replace("e2e2", "E2E2");
  const large = `${" ".repeat(4096)}${LINE}`;
  // The next letters would count as 16 and more, which end up as other digits.
  const opener = crypto.opener(new Uint8Array(32));
  const check = toHex(opener.id.subarray(0, 8));
  opener.dispose();
  const zeros = `whitespace-key-1:${"0".repeat(64)}:${check}`;
  expect(openKeyFile(crypto, bytesOf(zeros))).not.toBeNull();
  const letter = zeros.replace(":0", ":g");
  for (const text of [...damaged, ...cut, ...longer, upper, letter, large, NOTICE]) {
    expect([text, openKeyFile(crypto, bytesOf(text))]).toEqual([text, null]);
  }
});
