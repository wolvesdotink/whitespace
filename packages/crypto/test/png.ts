// PNG images built in code for the tests against the real hub, which scans
// what it registers. Ported from the builders of
// crates/ws-imaging/tests/common/mod.rs.

import { deflateSync } from "node:zlib";
import { SMALLEST_AVIF } from "../src/webDecoder.ts";

const crcTable = Array.from({ length: 256 }, (_, n) => {
  let c = n;
  for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
  return c >>> 0;
});

function crc32(bytes: Uint8Array): number {
  let crc = 0xffffffff;
  for (const byte of bytes) crc = (crcTable[(crc ^ byte) & 0xff] ?? 0) ^ (crc >>> 8);
  return (crc ^ 0xffffffff) >>> 0;
}

function chunk(kind: string, data: Uint8Array): Uint8Array {
  const out = new Uint8Array(12 + data.length);
  const view = new DataView(out.buffer);
  view.setUint32(0, data.length);
  out.set(new TextEncoder().encode(kind), 4);
  out.set(data, 8);
  view.setUint32(8 + data.length, crc32(out.subarray(4, 8 + data.length)));
  return out;
}

function concat(parts: readonly Uint8Array[]): Uint8Array<ArrayBuffer> {
  const out = new Uint8Array(parts.reduce((sum, part) => sum + part.length, 0));
  let at = 0;
  for (const part of parts) {
    out.set(part, at);
    at += part.length;
  }
  return out;
}

const signature = Uint8Array.of(0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a);

/**
 * An 8-bit RGB PNG of `width` by `height` whose pixels depend on `seed`,
 * so two seeds give two originals. `extra` chunks go right after the
 * image header.
 */
export function png(
  width: number,
  height: number,
  seed: number,
  extra: readonly Uint8Array[] = [],
): Uint8Array<ArrayBuffer> {
  const header = new Uint8Array(13);
  const view = new DataView(header.buffer);
  view.setUint32(0, width);
  view.setUint32(4, height);
  header.set([8, 2, 0, 0, 0], 8);
  // Each row starts with filter type 0.
  const rows = new Uint8Array(height * (1 + width * 3));
  for (let y = 0; y < height; y++) {
    for (let x = 0; x < width; x++) {
      const at = y * (1 + width * 3) + 1 + x * 3;
      rows.set([(x * 16 + seed) % 256, (y * 16 + seed * 7) % 256, (seed * 31) % 256], at);
    }
  }
  return concat([
    signature,
    chunk("IHDR", header),
    ...extra,
    chunk("IDAT", deflateSync(rows)),
    chunk("IEND", new Uint8Array()),
  ]);
}

/** The colours of a scene, one set per seed: sky top, sky low, far hills, near hills, sun. */
const PALETTES: readonly (readonly (readonly [number, number, number])[])[] = [
  [
    [92, 140, 196],
    [214, 226, 232],
    [116, 138, 122],
    [64, 92, 70],
    [255, 244, 214],
  ],
  [
    [38, 52, 104],
    [236, 150, 112],
    [94, 74, 98],
    [46, 40, 62],
    [255, 206, 150],
  ],
  [
    [160, 186, 204],
    [238, 236, 226],
    [150, 160, 164],
    [104, 116, 108],
    [250, 250, 244],
  ],
  [
    [54, 112, 150],
    [178, 214, 220],
    [182, 160, 112],
    [120, 104, 70],
    [255, 236, 190],
  ],
];

const mix = (a: number, b: number, t: number) => Math.round(a + (b - a) * t);

/**
 * An 8-bit RGB PNG of `width` by `height` that looks like a photograph of
 * a landscape: a sky that fades towards the horizon, a sun, two ridges of
 * hills and a little grain. `seed` picks the colours, the shape of the
 * hills and where the sun stands, so screenshots of several images show
 * several pictures.
 */
export function scene(width: number, height: number, seed: number): Uint8Array<ArrayBuffer> {
  const palette = PALETTES[seed % PALETTES.length] ?? [];
  const [skyTop, skyLow, far, near, sun] = palette;
  if (skyTop === undefined || skyLow === undefined || far === undefined) throw new Error("palette");
  if (near === undefined || sun === undefined) throw new Error("palette");
  const sunX = width * (0.25 + ((seed * 0.37) % 0.5));
  const sunY = height * 0.32;
  const sunR = Math.min(width, height) * 0.07;
  const ridge = (x: number, base: number, scale: number, phase: number) =>
    height *
    (base +
      scale *
        (Math.sin((x / width) * 5.1 + phase + seed) * 0.6 +
          Math.sin((x / width) * 13.7 + phase * 2 + seed * 3) * 0.25));
  const header = new Uint8Array(13);
  const view = new DataView(header.buffer);
  view.setUint32(0, width);
  view.setUint32(4, height);
  header.set([8, 2, 0, 0, 0], 8);
  const rows = new Uint8Array(height * (1 + width * 3));
  let noise = seed * 2654435761;
  for (let y = 0; y < height; y++) {
    for (let x = 0; x < width; x++) {
      const t = y / height;
      let pixel = [0, 1, 2].map((c) => mix(skyTop[c] ?? 0, skyLow[c] ?? 0, Math.min(1, t * 1.6)));
      const glow = Math.max(0, 1 - Math.hypot(x - sunX, y - sunY) / (sunR * 4));
      pixel = pixel.map((value, c) => mix(value, sun[c] ?? 0, glow * glow * 0.6));
      if (Math.hypot(x - sunX, y - sunY) < sunR) pixel = [...sun];
      const farTop = ridge(x, 0.55, 0.06, 0);
      const nearTop = ridge(x, 0.7, 0.08, 2.4);
      if (y > farTop) {
        const depth = Math.min(1, (y - farTop) / (height * 0.3));
        pixel = far.map((value, c) => mix(value, mix(value, skyLow[c] ?? 0, 0.35), 1 - depth));
      }
      if (y > nearTop) {
        const depth = Math.min(1, (y - nearTop) / (height * 0.3));
        pixel = near.map((value) => mix(value, value * 0.7, depth));
      }
      noise = (Math.imul(noise, 1103515245) + 12345) >>> 0;
      const grain = ((noise >>> 24) % 9) - 4;
      const at = y * (1 + width * 3) + 1 + x * 3;
      rows.set(
        pixel.map((value) => Math.max(0, Math.min(255, value + grain))),
        at,
      );
    }
  }
  return concat([
    signature,
    chunk("IHDR", header),
    chunk("IDAT", deflateSync(rows)),
    chunk("IEND", new Uint8Array()),
  ]);
}

/**
 * An `eXIf` chunk whose EXIF block points to a GPS directory holding a
 * latitude reference and a latitude, as `exif_gps` in the ws-imaging
 * tests: location metadata the hub refuses.
 */
export function exifLocation(): Uint8Array {
  const block = new Uint8Array(8 + 18 + 30);
  const view = new DataView(block.buffer);
  block.set([0x49, 0x49, 0x2a, 0x00]);
  view.setUint32(4, 8, true);
  // IFD0 at 8: one entry, the GPS directory pointer (LONG) to offset 26.
  view.setUint16(8, 1, true);
  view.setUint16(10, 0x8825, true);
  view.setUint16(12, 4, true);
  view.setUint32(14, 1, true);
  view.setUint32(18, 26, true);
  view.setUint32(22, 0, true);
  // The GPS directory at 26: tags 1 and 2, each a SHORT of 1.
  view.setUint16(26, 2, true);
  for (const [index, tag] of [1, 2].entries()) {
    const at = 28 + index * 12;
    view.setUint16(at, tag, true);
    view.setUint16(at + 2, 3, true);
    view.setUint32(at + 4, 1, true);
    view.setUint16(at + 8, 1, true);
  }
  view.setUint32(52, 0, true);
  return chunk("eXIf", block);
}

/** A TIFF block, little endian, whose first directory holds one SHORT `tag` of `value`. */
function tiffShort(tag: number, value: number): Uint8Array {
  const block = new Uint8Array(8 + 2 + 12 + 4);
  const view = new DataView(block.buffer);
  block.set([0x49, 0x49, 0x2a, 0x00]);
  view.setUint32(4, 8, true);
  view.setUint16(8, 1, true);
  view.setUint16(10, tag, true);
  view.setUint16(12, 3, true);
  view.setUint32(14, 1, true);
  view.setUint16(18, value, true);
  view.setUint32(22, 0, true);
  return block;
}

/**
 * `jpeg` with an APP1 segment holding an EXIF orientation right after its
 * start-of-image marker, as `jpeg_with_exif` in the ws-imaging tests.
 */
export function jpegOriented(jpeg: Uint8Array, orientation: number): Uint8Array<ArrayBuffer> {
  const body = concat([new TextEncoder().encode("Exif\0\0"), tiffShort(0x0112, orientation)]);
  const segment = new Uint8Array(4);
  segment.set([0xff, 0xe1]);
  new DataView(segment.buffer).setUint16(2, body.length + 2);
  return concat([jpeg.subarray(0, 2), segment, body, jpeg.subarray(2)]);
}

/**
 * A PNG whose header claims `width` by `height` and whose image data is a
 * few bytes: the hub refuses its size before it decodes anything.
 */
export function pngClaiming(width: number, height: number): Uint8Array<ArrayBuffer> {
  const header = new Uint8Array(13);
  const view = new DataView(header.buffer);
  view.setUint32(0, width);
  view.setUint32(4, height);
  header.set([8, 2, 0, 0, 0], 8);
  return concat([
    signature,
    chunk("IHDR", header),
    chunk("IDAT", deflateSync(new Uint8Array(4))),
    chunk("IEND", new Uint8Array()),
  ]);
}

/**
 * An AVIF in the form of the hub that says it is `width` by `height`, each at
 * most 4096, and holds no picture, only `seed`: for what reads just its size.
 */
export function avifClaiming(width: number, height: number, seed: number): Uint8Array<ArrayBuffer> {
  const start = Uint8Array.from(atob(SMALLEST_AVIF), (char) => char.charCodeAt(0));
  const at = new DataView(start.buffer).getUint32(113);
  const out = concat([start.subarray(0, at), new Uint8Array(12)]);
  const view = new DataView(out.buffer);
  view.setUint32(184, width);
  view.setUint32(188, height);
  view.setUint32(at - 8, 20);
  // A sequence header: ten bits of a still picture, then two lengths and two sides of 12 bits.
  const bits = (0x060n << 32n) | (0xbbn << 24n) | (BigInt(width - 1) << 12n) | BigInt(height - 1);
  out.set([0x0a, 6], at);
  view.setBigUint64(at + 2, (bits << 22n) | BigInt(seed));
  return out;
}
