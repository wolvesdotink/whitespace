// The blurhash decoder takes the hub's word for a photo it has not shown
// yet: each malformed string gives no picture and no error, and the work is
// bounded by the size the caller asks for, whatever the string says.

import { BLURHASH_MAX_SIDE, bmpDataUri, decodeBlurhash, isBlurhash } from "../blurhash";

const ALPHABET =
  "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz#$%*+,-.:;=?@[]^_{|}~";

function encode83(value: number, length: number): string {
  let out = "";
  for (let i = 1; i <= length; i++) {
    out += ALPHABET.charAt(Math.floor(value / 83 ** (length - i)) % 83);
  }
  return out;
}

/** A blurhash of one colour and no waves: size flag 0, no AC maximum, the DC colour. */
function solid(rgb: number): string {
  return `00${encode83(rgb, 4)}`;
}

// The example of the reference implementation's README: 4 by 3 components.
const EXAMPLE = "LEHV6nWB2yk8pyo0adR*.7kCMdnj";

it("draws a one-colour hash as that colour, every pixel", () => {
  const decoded = decodeBlurhash(solid(0x7a4e2d), 4, 3);
  expect(decoded).not.toBeNull();
  expect(decoded?.width).toBe(4);
  expect(decoded?.height).toBe(3);
  const rgb = [...(decoded?.rgb ?? [])];
  expect(rgb).toHaveLength(4 * 3 * 3);
  for (let i = 0; i < rgb.length; i += 3) {
    expect(rgb.slice(i, i + 3)).toEqual([0x7a, 0x4e, 0x2d]);
  }
});

it("draws the reference example with colour that changes across the picture", () => {
  const decoded = decodeBlurhash(EXAMPLE, 32, 32);
  if (decoded === null) throw new Error("the example does not decode");
  const first = [...decoded.rgb.slice(0, 3)];
  const last = [...decoded.rgb.slice(-3)];
  expect(first).not.toEqual(last);
  expect(decoded.rgb.every((value) => value >= 0 && value <= 255)).toBe(true);
});

it.each([
  ["an empty string", ""],
  ["a string shorter than the header", "00AB"],
  ["a length that does not match the size flag", `${EXAMPLE}0`],
  ["a length one short of the size flag", EXAMPLE.slice(0, -1)],
  ["a character outside the alphabet", `${EXAMPLE.slice(0, -1)}!`],
  ["a space", `${EXAMPLE.slice(0, 10)} ${EXAMPLE.slice(11)}`],
  ["a letter outside ASCII", `${EXAMPLE.slice(0, -1)}é`],
  ["an emoji, two code units", `${EXAMPLE.slice(0, -2)}🙂`],
  ["a size flag outside the alphabet", `!${EXAMPLE.slice(1)}`],
  // Flag 82 would be 2 by 10 components, so 44 characters.
  ["a size flag past 9 by 9 components", `~${"0".repeat(43)}`],
])("refuses %s", (_, hash) => {
  expect(isBlurhash(hash)).toBe(false);
  expect(decodeBlurhash(hash, 8, 8)).toBeNull();
});

it("decodes the largest hash, 9 by 9 components, within the size asked for", () => {
  // Size flag 80: 9 by 9 components, 4 + 2 * 81 = 166 characters.
  const hash = `~${"0".repeat(165)}`.replace(/^~/, encode83(80, 1));
  expect(hash).toHaveLength(166);
  expect(isBlurhash(hash)).toBe(true);
  const decoded = decodeBlurhash(hash, 10, 7);
  expect(decoded?.rgb).toHaveLength(10 * 7 * 3);
});

it.each([
  ["a side far above the cap", 100_000, 3, BLURHASH_MAX_SIDE, 3],
  ["no side at all", 0, -5, 1, 1],
  ["sides that are not numbers", Number.NaN, Number.POSITIVE_INFINITY, 1, 1],
  ["sides with fractions", 2.6, 1.2, 3, 1],
])("holds %s to the cap", (_, width, height, w, h) => {
  const decoded = decodeBlurhash(solid(0x808080), width, height);
  expect(decoded?.width).toBe(w);
  expect(decoded?.height).toBe(h);
  expect(decoded?.rgb).toHaveLength(w * h * 3);
});

it("writes a BMP whose rows run bottom up and whose pixels are blue, green, red", () => {
  const uri = bmpDataUri({ width: 1, height: 2, rgb: Uint8Array.of(1, 2, 3, 4, 5, 6) });
  expect(uri.startsWith("data:image/bmp;base64,")).toBe(true);
  const bytes = Buffer.from(uri.slice("data:image/bmp;base64,".length), "base64");
  // Each row of one pixel is padded from 3 to 4 bytes.
  expect(bytes.length).toBe(54 + 2 * 4);
  expect(bytes.subarray(0, 2).toString("latin1")).toBe("BM");
  expect(bytes.readUInt32LE(2)).toBe(bytes.length);
  expect(bytes.readInt32LE(18)).toBe(1);
  expect(bytes.readInt32LE(22)).toBe(2);
  expect(bytes.readUInt16LE(28)).toBe(24);
  // The bottom row, the second pixel, comes first.
  expect([...bytes.subarray(54, 57)]).toEqual([6, 5, 4]);
  expect([...bytes.subarray(58, 61)]).toEqual([3, 2, 1]);
});
