// The header check that stands between verified bytes and the platform's
// decoder: it reads the size each type states where that type states it,
// never takes one type for another, refuses what the hub's scan refuses,
// and never throws on bytes a stranger chose.

import { readFileSync } from "node:fs";
import { join } from "node:path";
import {
  HUB_IMAGE_MAX_PIXELS,
  headerSize,
  scannedSize,
  withinScanLimit,
} from "../src/imageHeader.ts";
import { SMALLEST_AVIF } from "../src/webDecoder.ts";
import { png } from "./png.ts";

function bytes(...parts: (number[] | string)[]): Uint8Array {
  return Uint8Array.from(
    parts.flatMap((part) =>
      typeof part === "string" ? [...part].map((c) => c.charCodeAt(0)) : part,
    ),
  );
}

const u16be = (n: number) => [(n >> 8) & 255, n & 255];
const u16le = (n: number) => [n & 255, (n >> 8) & 255];
const u24le = (n: number) => [n & 255, (n >> 8) & 255, (n >> 16) & 255];
const u32le = (n: number) => [n & 255, (n >> 8) & 255, (n >> 16) & 255, (n >>> 24) & 255];

/** A JPEG up to its first frame header: SOI, fill, APP0, a table, then the frame. */
function jpeg(width: number, height: number, frame = 0xc0): Uint8Array {
  return bytes(
    [0xff, 0xd8],
    [0xff, 0xff],
    [0xff, 0xe0, ...u16be(16)],
    "JFIF\0",
    [1, 1, 0, 0, 1, 0, 1, 0, 0],
    // A Huffman table, which has a marker in the frame range but is none.
    [0xff, 0xc4, ...u16be(3), 0],
    [0xff, 0xd0],
    [0xff, frame, ...u16be(17), 8, ...u16be(height), ...u16be(width), 3],
    new Array(9).fill(0),
  );
}

function webp(chunk: string, data: number[]): Uint8Array {
  const body = bytes(chunk, u32le(data.length), data);
  return bytes("RIFF", u32le(4 + body.length), "WEBP", [...body]);
}

const lossy = (w: number, h: number) =>
  webp("VP8 ", [0x10, 0x02, 0x00, 0x9d, 0x01, 0x2a, ...u16le(w), ...u16le(h), 0, 0]);
// 14 bits of width minus one, 14 of height minus one, then 4 more bits.
const lossless = (w: number, h: number) => {
  const bits = (w - 1) | ((h - 1) << 14);
  return webp("VP8L", [0x2f, ...u32le(bits >>> 0), 0, 0, 0, 0, 0]);
};
const extended = (w: number, h: number) =>
  webp("VP8X", [0, 0, 0, 0, ...u24le(w - 1), ...u24le(h - 1)]);

const avif = Uint8Array.from(Buffer.from(SMALLEST_AVIF, "base64"));
/** The same file with the four bytes at `at` after the name of `box` changed. */
function changed(box: string, at: number, value: number): Uint8Array {
  const file = Uint8Array.from(avif);
  new DataView(file.buffer).setUint32(Buffer.from(file).indexOf(box) + at, value);
  return file;
}

it("takes an AVIF only where a hub scanned it", () => {
  expect(headerSize(avif, "image/avif")).toBeNull();
});

it.each([
  ["a PNG", png(16, 9, 1), "image/png", { width: 16, height: 9 }],
  ["a baseline JPEG", jpeg(1200, 675), "image/jpeg", { width: 1200, height: 675 }],
  ["a progressive JPEG", jpeg(800, 1000, 0xc2), "image/jpeg", { width: 800, height: 1000 }],
  ["a lossy WebP", lossy(720, 1280), "image/webp", { width: 720, height: 1280 }],
  ["a lossless WebP", lossless(300, 400), "image/webp", { width: 300, height: 400 }],
  ["an AVIF", avif, "image/avif", { width: 8, height: 8 }],
  ["an extended WebP", extended(10922, 6144), "image/webp", { width: 10922, height: 6144 }],
])("reads the size of %s", (_, image, type, size) => {
  expect(scannedSize(image, type)).toEqual(size);
});

it.each([
  ["PNG bytes signed as JPEG", png(16, 9, 1), "image/jpeg"],
  ["JPEG bytes signed as PNG", jpeg(16, 9), "image/png"],
  ["WebP bytes signed as JPEG", lossy(16, 9), "image/jpeg"],
  ["PNG bytes signed as WebP", png(16, 9, 1), "image/webp"],
  ["a type that no image here has", png(16, 9, 1), "image/heic"],
  ["PNG bytes signed as AVIF", png(16, 9, 1), "image/avif"],
  [
    "an AVIF cut off in its size",
    avif.slice(0, Buffer.from(avif).indexOf("ispe") + 12),
    "image/avif",
  ],
  ["an AVIF with a width of 0", changed("ispe", 8, 0), "image/avif"],
  ["an AVIF whose picture has another size than it says", changed("ispe", 8, 9), "image/avif"],
  ["an AVIF whose picture starts elsewhere", changed("iloc", 18, 271), "image/avif"],
  ["an AVIF whose picture does not start with its header", changed("mdat", 0, 0), "image/avif"],
  [
    "a JPEG that starts its scan before any frame",
    bytes([0xff, 0xd8, 0xff, 0xda, 0, 2]),
    "image/jpeg",
  ],
  ["a JPEG segment of length 0", bytes([0xff, 0xd8, 0xff, 0xe0, 0, 0, 0, 0]), "image/jpeg"],
  [
    "a JPEG with a byte where a marker belongs",
    bytes([0xff, 0xd8, 0x00, 0xe0, 0, 4, 0, 0]),
    "image/jpeg",
  ],
  ["a WebP with another first chunk", webp("ALPH", new Array(12).fill(0)), "image/webp"],
  ["a lossy WebP without its start code", webp("VP8 ", new Array(12).fill(0)), "image/webp"],
  [
    "a PNG whose first chunk is not IHDR",
    bytes([...png(1, 1, 1).subarray(0, 12)], "IDAT", new Array(12).fill(0)),
    "image/png",
  ],
  ["a PNG that states a width of 0", png(0, 9, 1), "image/png"],
  ["a JPEG that states a height of 0", jpeg(16, 0), "image/jpeg"],
  ["a lossy WebP that states a width of 0", lossy(0, 9), "image/webp"],
])("refuses %s", (_, image, type) => {
  expect(scannedSize(image, type)).toBeNull();
});

it.each([
  ["image/png", png(16, 9, 1)],
  ["image/jpeg", jpeg(1200, 675)],
  ["image/webp", lossy(720, 1280)],
  ["image/webp", lossless(300, 400)],
  ["image/webp", extended(300, 400)],
  ["image/avif", avif],
])("never throws on any prefix of %s", (type, image) => {
  for (let length = 0; length <= image.length; length++) {
    const size = scannedSize(image.subarray(0, length), type);
    if (size !== null) expect(size).toEqual(scannedSize(image, type));
  }
});

it("never throws on bytes a stranger chose", () => {
  // A fixed generator, so a failure repeats.
  let seed = 7;
  const next = () => {
    seed = (seed * 1_103_515_245 + 12_345) % 2 ** 31;
    return seed & 255;
  };
  const starts = [
    [0xff, 0xd8],
    [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a],
    [...bytes("RIFF")],
    [...avif.subarray(0, 60)],
  ];
  for (let round = 0; round < 3000; round++) {
    const start = starts[round % starts.length] ?? [];
    const tail = Array.from({ length: round % 97 }, next);
    const image = Uint8Array.from([...start, ...tail]);
    for (const type of ["image/png", "image/jpeg", "image/webp", "image/avif"]) {
      expect(() => scannedSize(image, type)).not.toThrow();
    }
  }
});

it("reads the header of a JPEG whose bytes sit inside a larger buffer", () => {
  const image = jpeg(64, 48);
  const inside = new Uint8Array(image.length + 10);
  inside.set(image, 5);
  expect(headerSize(inside.subarray(5, 5 + image.length), "image/jpeg")).toEqual({
    width: 64,
    height: 48,
  });
});

it.each([
  [{ width: 8192, height: 8192 }, true],
  [{ width: 8193, height: 8192 }, false],
])("holds %o to the hub's scan limit: %s", (size, within) => {
  expect(withinScanLimit(size)).toBe(within);
});

it("holds the same pixel limit as the client core and the hub's scan", () => {
  const source = readFileSync(join(__dirname, "../../../crates/ws-ffi/src/media.rs"), "utf8");
  const match = /pub const HUB_IMAGE_MAX_PIXELS: u64 = 1 << (\d+);/.exec(source);
  expect(match?.[1]).toBeDefined();
  expect(HUB_IMAGE_MAX_PIXELS).toBe(2 ** Number(match?.[1]));
});
