// The files the browser spec picks, drawn in code, and a reader of the
// copies the composer uploads. Every name and string in the metadata below
// is made up.

import { crc32, deflateSync } from "node:zlib";
import type { Page } from "@playwright/test";
import { decodePng, encodeJpeg, type Pixels } from "../../src/testing/nodePhotos";

/** A JPEG segment: its marker byte and its payload without the length. */
export type Segment = { readonly marker: number; readonly payload: Buffer };

/**
 * The segments of `jpeg` in order, up to and with the start of scan, then
 * the end-of-image marker, which must close the file. Restart markers in
 * the scan are skipped; any other marker there, or a length past the end,
 * throws.
 */
export function segments(jpeg: Buffer): Segment[] {
  if (jpeg.readUInt16BE(0) !== 0xffd8) throw new Error("no start-of-image marker");
  const found: Segment[] = [];
  let at = 2;
  for (;;) {
    if (jpeg[at] !== 0xff) throw new Error(`no marker at ${at}`);
    const marker = jpeg.readUInt8(at + 1);
    const length = jpeg.readUInt16BE(at + 2);
    if (at + 2 + length > jpeg.length) throw new Error(`segment ${marker.toString(16)} too long`);
    found.push({ marker, payload: jpeg.subarray(at + 4, at + 2 + length) });
    at += 2 + length;
    if (marker === 0xda) break;
  }
  for (; at + 1 < jpeg.length; at++) {
    if (jpeg[at] !== 0xff) continue;
    const next = jpeg.readUInt8(at + 1);
    if (next === 0x00 || (next >= 0xd0 && next <= 0xd7)) continue;
    if (next === 0xd9 && at + 2 === jpeg.length) {
      found.push({ marker: 0xd9, payload: Buffer.alloc(0) });
      return found;
    }
    throw new Error(`marker ${next.toString(16)} inside the scan at ${at}`);
  }
  throw new Error("no end-of-image marker");
}

/**
 * The segments a copy may hold, by marker: APP0 (JFIF), APP2 (the ICC
 * profile the browser's encoder writes), DQT, SOF0 (baseline), DHT, DRI,
 * SOS and EOI. Anything else, APP1 (EXIF, XMP), APP13 (IPTC) or a comment
 * among them, came from somewhere else.
 */
export const COPY_MARKERS: ReadonlySet<number> = new Set([
  0xe0, 0xe2, 0xdb, 0xc0, 0xc4, 0xdd, 0xda, 0xd9,
]);

/**
 * The APP0 payload Chromium's JPEG encoder writes, as of Chromium 159:
 * "JFIF", version 1.01, no density unit, a density of 1 by 1 and no
 * thumbnail. Any other byte, such as a thumbnail or text after "JFIF",
 * did not come from the encoder.
 */
export const CHROMIUM_JFIF = Buffer.from([
  0x4a, 0x46, 0x49, 0x46, 0x00, 0x01, 0x01, 0x00, 0x00, 0x01, 0x00, 0x01, 0x00, 0x00,
]);

/**
 * The sRGB profile Chromium's JPEG encoder writes into its APP2 segment
 * (456 bytes, description "sRGB", copyright "Google Inc. 2016"), as of
 * Chromium 159: the browser's own, not one of the picked file. A browser
 * update may write other bytes; then the spec fails here. Read the new
 * profile's description and copyright, and replace these bytes only if it
 * is still the browser's own sRGB profile.
 */
export const CHROMIUM_SRGB = Buffer.from(
  "AAAByAAAAAAEMAAAbW50clJHQiBYWVogB+AAAQABAAAAAAAAYWNzcAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAEAAPbWAAEAAAAA0y0AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAJZGVzYwAAAPAAAAAkclhZWgAAARQAAAAUZ1hZWgAAASgAAAAUYlhZWgAAATwAAAAUd3RwdAAAAVAAAAAUclRSQwAAAWQAAAAoZ1RSQwAAAWQAAAAoYlRSQwAAAWQAAAAoY3BydAAAAYwAAAA8bWx1YwAAAAAAAAABAAAADGVuVVMAAAAIAAAAHABzAFIARwBCWFlaIAAAAAAAAG+iAAA49QAAA5BYWVogAAAAAAAAYpkAALeFAAAY2lhZWiAAAAAAAAAkoAAAD4QAALbPWFlaIAAAAAAAAPbWAAEAAAAA0y1wYXJhAAAAAAAEAAAAAmZmAADypwAADVkAABPQAAAKWwAAAAAAAAAAbWx1YwAAAAAAAAABAAAADGVuVVMAAAAgAAAAHABHAG8AbwBnAGwAZQAgAEkAbgBjAC4AIAAyADAAMQA2",
  "base64",
);

/** The ICC profile in an APP2 payload: after "ICC_PROFILE\0", its sequence number and count. */
export function iccProfile(payload: Buffer): Buffer | null {
  const header = Buffer.from("ICC_PROFILE\0", "latin1");
  if (!payload.subarray(0, header.length).equals(header)) return null;
  return payload.subarray(header.length + 2);
}

// The example tables of ITU T.81 annex K, row by row.
const LUMA = [
  16, 11, 10, 16, 24, 40, 51, 61, 12, 12, 14, 19, 26, 58, 60, 55, 14, 13, 16, 24, 40, 57, 69, 56,
  14, 17, 22, 29, 51, 87, 80, 62, 18, 22, 37, 56, 68, 109, 103, 77, 24, 35, 55, 64, 81, 104, 113,
  92, 49, 64, 78, 87, 103, 121, 120, 101, 72, 92, 95, 98, 112, 100, 103, 99,
];
const CHROMA = [
  17,
  18,
  24,
  47,
  99,
  99,
  99,
  99,
  18,
  21,
  26,
  66,
  99,
  99,
  99,
  99,
  24,
  26,
  56,
  99,
  99,
  99,
  99,
  99,
  47,
  66,
  99,
  99,
  99,
  99,
  99,
  99,
  ...Array<number>(32).fill(99),
];
const ZIGZAG = [
  0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20,
  13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59, 52,
  45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];

/**
 * The two 8-bit quantisation tables, in the zigzag order a DQT segment
 * holds them, that an IJG encoder (libjpeg, libjpeg-turbo) writes at
 * `quality` from 1 to 100: annex K's tables scaled as `jpeg_set_quality`
 * scales them. Each is a DQT payload: the table's number, then 64 bytes.
 */
export function ijgTables(quality: number): Buffer[] {
  const scale = quality < 50 ? 5000 / quality : 200 - quality * 2;
  return [LUMA, CHROMA].map((table, id) =>
    Buffer.from([
      id,
      ...ZIGZAG.map((index) =>
        Math.min(255, Math.max(1, Math.floor(((table[index] ?? 0) * scale + 50) / 100))),
      ),
    ]),
  );
}

/**
 * The class and number (0x00, 0x01 DC; 0x10, 0x11 AC) of each Huffman
 * table a DHT payload holds, which must be whole tables and
 * nothing else. Chromium's encoder optimises its tables for each photo, so
 * their bytes differ from copy to copy; each must still be a table a
 * baseline scan can use: class DC or AC, number 0 or 1, a prefix code
 * (Kraft sum at most 1), distinct symbols, DC symbols up to 11 and AC
 * symbols a run of up to 15 zeros with a size from 1 to 10, end of block
 * or a run of 16 zeros. Anything else, such as bytes appended to a table,
 * throws.
 */
export function huffmanTables(payload: Buffer): number[] {
  const ids: number[] = [];
  let at = 0;
  while (at < payload.length) {
    const id = payload.readUInt8(at);
    if (![0x00, 0x01, 0x10, 0x11].includes(id)) throw new Error(`no Huffman table ${id} at ${at}`);
    if (at + 17 > payload.length) throw new Error(`Huffman table ${id} cut off at ${at}`);
    const counts = [...payload.subarray(at + 1, at + 17)];
    const total = counts.reduce((sum, n) => sum + n, 0);
    const kraft = counts.reduce((sum, n, i) => sum + n / 2 ** (i + 1), 0);
    if (total === 0 || kraft > 1) throw new Error(`Huffman table ${id} is no prefix code`);
    if (at + 17 + total > payload.length) throw new Error(`Huffman table ${id} cut off at ${at}`);
    const symbols = [...payload.subarray(at + 17, at + 17 + total)];
    const valid =
      id >> 4 === 0
        ? (symbol: number) => symbol <= 11
        : (symbol: number) =>
            symbol === 0x00 || symbol === 0xf0 || ((symbol & 0x0f) >= 1 && (symbol & 0x0f) <= 10);
    if (new Set(symbols).size !== total || !symbols.every(valid)) {
      throw new Error(`Huffman table ${id} holds symbols no baseline scan uses`);
    }
    ids.push(id);
    at += 17 + total;
  }
  return ids;
}

/**
 * A JPEG of 256 by 256 stored pixels in four quadrants, red top left,
 * green top right, blue bottom left, yellow bottom right, with an EXIF
 * block that gives the `orientation` to show it in.
 */
export function quadrants(orientation: number): Buffer {
  const size = 256;
  const rgb = new Uint8Array(size * size * 3);
  for (let y = 0; y < size; y++) {
    for (let x = 0; x < size; x++) {
      const colour = QUADRANT_COLOURS[(y < size / 2 ? 0 : 2) + (x < size / 2 ? 0 : 1)] ?? "red";
      rgb.set(RGB[colour], (y * size + x) * 3);
    }
  }
  const jpeg = encodeJpeg({ width: size, height: size, rgb });
  return withSegments(jpeg, [app1(exif([entry(0x0112, SHORT, short(orientation))]))]);
}

export type Colour = "red" | "green" | "blue" | "yellow" | "white";

export const RGB: Readonly<Record<Colour, readonly [number, number, number]>> = {
  red: [220, 30, 30],
  green: [30, 180, 60],
  blue: [30, 60, 220],
  yellow: [240, 220, 40],
  white: [255, 255, 255],
};

/** The stored quadrants, top left, top right, bottom left, bottom right. */
const QUADRANT_COLOURS: readonly Colour[] = ["red", "green", "blue", "yellow"];

/**
 * The quadrants as a viewer shows a `quadrants(orientation)` file (EXIF
 * 2.32, tag 0x0112), top left, top right, bottom left, bottom right.
 */
export const UPRIGHT: Readonly<Record<number, readonly Colour[]>> = {
  2: ["green", "red", "yellow", "blue"],
  3: ["yellow", "blue", "green", "red"],
  4: ["blue", "yellow", "red", "green"],
  5: ["red", "blue", "green", "yellow"],
  6: ["blue", "red", "yellow", "green"],
  7: ["yellow", "green", "blue", "red"],
  8: ["green", "yellow", "red", "blue"],
};

/**
 * A 200 by 200 RGBA PNG: its left half opaque blue, its right half fully
 * transparent black.
 */
export function halfTransparent(): Buffer {
  const size = 200;
  const rows = Buffer.alloc(size * (1 + size * 4));
  for (let y = 0; y < size; y++) {
    for (let x = 0; x < size / 2; x++) {
      rows.set([...RGB.blue, 255], y * (1 + size * 4) + 1 + x * 4);
    }
  }
  const header = Buffer.alloc(13);
  header.writeUInt32BE(size, 0);
  header.writeUInt32BE(size, 4);
  header.set([8, 6, 0, 0, 0], 8);
  return Buffer.concat([
    Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]),
    pngChunk("IHDR", header),
    pngChunk("IDAT", deflateSync(rows)),
    pngChunk("IEND", Buffer.alloc(0)),
  ]);
}

function pngChunk(kind: string, data: Buffer): Buffer {
  const head = Buffer.alloc(8);
  head.writeUInt32BE(data.length, 0);
  head.write(kind, 4, "latin1");
  const tail = Buffer.alloc(4);
  tail.writeUInt32BE(crc32(Buffer.concat([head.subarray(4), data])), 0);
  return Buffer.concat([head, data, tail]);
}

/**
 * The strings a camera file below carries in its metadata blocks: none may
 * reach an upload.
 */
export const CAMERA_STRINGS = {
  make: "Imaginary Optics",
  model: "Pretend Camera 9000",
  place: "Nowhere Valley, a made-up place",
  xmp: "Invented Photographer Zed",
  iptc: "Fictional Byline Agency",
  comment: "Comment written by a camera that does not exist",
  device: "Made-up Device Display Profile",
} as const;

/**
 * A JPEG as a camera writes one, drawn from `pixels`: an EXIF block with
 * make, model, a GPS directory (latitude, and an area name) and a
 * thumbnail, an XMP packet, an IPTC block, a comment, and an ICC profile
 * with a device description, each holding one of `CAMERA_STRINGS`. The
 * thumbnail is `thumbnail`, which no upload may contain either. The picture
 * shows turned by `orientation`, as in `quadrants`.
 */
export function cameraFile(pixels: Pixels, thumbnail: Buffer, orientation = 1): Buffer {
  const s = CAMERA_STRINGS;
  const block = exif(
    [
      entry(0x010f, ASCII, ascii(s.make)),
      entry(0x0110, ASCII, ascii(s.model)),
      entry(0x0112, SHORT, short(orientation)),
    ],
    [
      entry(0x0001, ASCII, ascii("N")),
      entry(0x0002, RATIONAL, rationals([47, 1], [30, 1], [0, 1])),
      entry(0x001c, UNDEFINED, Buffer.concat([Buffer.from("ASCII\0\0\0"), Buffer.from(s.place)])),
    ],
    thumbnail,
  );
  const xmp = Buffer.concat([
    Buffer.from("http://ns.adobe.com/xap/1.0/\0", "latin1"),
    Buffer.from(
      `<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:creator>${s.xmp}</dc:creator></rdf:Description></rdf:RDF></x:xmpmeta>`,
    ),
  ]);
  const byline = Buffer.from(s.iptc);
  const iptc = Buffer.concat([Buffer.from([0x1c, 0x02, 0x50, 0, byline.length]), byline]);
  const resource = Buffer.concat([
    Buffer.from("8BIM"),
    Buffer.from([0x04, 0x04, 0, 0]),
    u32(iptc.length),
    iptc,
    iptc.length % 2 === 1 ? Buffer.alloc(1) : Buffer.alloc(0),
  ]);
  const photoshop = Buffer.concat([Buffer.from("Photoshop 3.0\0", "latin1"), resource]);
  const icc = Buffer.concat([
    Buffer.from("ICC_PROFILE\0", "latin1"),
    Buffer.from([1, 1]),
    device(),
  ]);
  return withSegments(encodeJpeg(pixels), [
    app1(block),
    segment(0xe1, xmp),
    segment(0xed, photoshop),
    segment(0xfe, Buffer.from(s.comment)),
    segment(0xe2, icc),
  ]);
}

/** A small JPEG of `pixels`, for an EXIF thumbnail. */
export function thumbnailOf(png: Uint8Array): Buffer {
  const pixels = decodePng(png);
  if (pixels === null) throw new Error("the thumbnail did not decode");
  return Buffer.from(encodeJpeg(pixels));
}

/** A display profile header and one `desc` tag naming the made-up device. */
function device(): Buffer {
  const name = Buffer.from(`${CAMERA_STRINGS.device}\0`, "latin1");
  const desc = Buffer.concat([
    Buffer.from("desc\0\0\0\0", "latin1"),
    u32(name.length),
    name,
    Buffer.alloc(4 + 4 + 2 + 1 + 67),
  ]);
  const tags = Buffer.concat([u32(1), Buffer.from("desc"), u32(128 + 4 + 12), u32(desc.length)]);
  const header = Buffer.alloc(128);
  header.writeUInt32BE(128 + tags.length + desc.length, 0);
  header.write("lcms", 4, "latin1");
  header.writeUInt32BE(0x02100000, 8);
  header.write("mntrRGB XYZ ", 12, "latin1");
  header.write("acsp", 36, "latin1");
  return Buffer.concat([header, tags, desc]);
}

// EXIF, big endian ("MM").
const ASCII = 2;
const SHORT = 3;
const LONG = 4;
const RATIONAL = 5;
const UNDEFINED = 7;
const SIZES: Readonly<Record<number, number>> = {
  [ASCII]: 1,
  [SHORT]: 2,
  [LONG]: 4,
  [RATIONAL]: 8,
  [UNDEFINED]: 1,
};

type Entry = { readonly tag: number; readonly type: number; readonly value: Buffer };

function entry(tag: number, type: number, value: Buffer): Entry {
  return { tag, type, value };
}

function u16(value: number): Buffer {
  const out = Buffer.alloc(2);
  out.writeUInt16BE(value, 0);
  return out;
}

function u32(value: number): Buffer {
  const out = Buffer.alloc(4);
  out.writeUInt32BE(value, 0);
  return out;
}

function short(value: number): Buffer {
  return u16(value);
}

function ascii(value: string): Buffer {
  return Buffer.from(`${value}\0`, "latin1");
}

function rationals(...values: readonly (readonly [number, number])[]): Buffer {
  return Buffer.concat(values.flatMap(([top, bottom]) => [u32(top), u32(bottom)]));
}

/**
 * A directory at `offset` of the TIFF block: its entries, then `next`, the
 * offset of the following directory, then the values that do not fit in
 * four bytes.
 */
function directory(entries: readonly Entry[], offset: number, next: number): Buffer {
  const fixed = 2 + entries.length * 12 + 4;
  const heads: Buffer[] = [];
  const values: Buffer[] = [];
  let at = offset + fixed;
  for (const { tag, type, value } of entries) {
    const count = value.length / (SIZES[type] ?? 1);
    let field: Buffer;
    if (value.length <= 4) {
      field = Buffer.concat([value, Buffer.alloc(4 - value.length)]);
    } else {
      field = u32(at);
      const padded = value.length % 2 === 1 ? Buffer.concat([value, Buffer.alloc(1)]) : value;
      values.push(padded);
      at += padded.length;
    }
    heads.push(Buffer.concat([u16(tag), u16(type), u32(count), field]));
  }
  return Buffer.concat([u16(entries.length), ...heads, u32(next), ...values]);
}

/**
 * A TIFF block: IFD0 with `main`, a GPS directory with `gps` when given,
 * and IFD1 pointing to `thumbnail` when given.
 */
function exif(main: readonly Entry[], gps: readonly Entry[] = [], thumbnail?: Buffer): Buffer {
  const parts: Buffer[] = [Buffer.from("MM\0\x2a", "latin1"), u32(8)];
  const size = (entries: readonly Entry[]) =>
    2 +
    entries.length * 12 +
    4 +
    entries.reduce(
      (sum, { value }) => sum + (value.length > 4 ? value.length + (value.length % 2) : 0),
      0,
    );
  const ifd0Entries = gps.length > 0 ? [...main, entry(0x8825, LONG, u32(0))] : [...main];
  const ifd0Size = size(ifd0Entries);
  const gpsAt = 8 + ifd0Size;
  const ifd1At = gpsAt + (gps.length > 0 ? size(gps) : 0);
  const withGps = ifd0Entries.map((item) =>
    item.tag === 0x8825 ? entry(0x8825, LONG, u32(gpsAt)) : item,
  );
  parts.push(directory(withGps, 8, thumbnail === undefined ? 0 : ifd1At));
  if (gps.length > 0) parts.push(directory(gps, gpsAt, 0));
  if (thumbnail !== undefined) {
    const ifd1 = [entry(0x0201, LONG, u32(0)), entry(0x0202, LONG, u32(thumbnail.length))];
    const thumbAt = ifd1At + size(ifd1);
    ifd1[0] = entry(0x0201, LONG, u32(thumbAt));
    parts.push(directory(ifd1, ifd1At, 0), thumbnail);
  }
  return Buffer.concat(parts);
}

function app1(tiff: Buffer): Buffer {
  return segment(0xe1, Buffer.concat([Buffer.from("Exif\0\0", "latin1"), tiff]));
}

function segment(marker: number, payload: Buffer): Buffer {
  return Buffer.concat([Buffer.from([0xff, marker]), u16(payload.length + 2), payload]);
}

/** `jpeg` with `extra` segments right after its start-of-image marker. */
function withSegments(jpeg: Uint8Array, extra: readonly Buffer[]): Buffer {
  return Buffer.concat([Buffer.from(jpeg.subarray(0, 2)), ...extra, Buffer.from(jpeg.subarray(2))]);
}

/** The colour nearest to `rgb` among the quadrants' colours, white and black. */
function nearest(rgb: readonly number[]): Colour | "black" {
  const named: [Colour | "black", readonly number[]][] = [
    ["red", RGB.red],
    ["green", RGB.green],
    ["blue", RGB.blue],
    ["yellow", RGB.yellow],
    ["white", RGB.white],
    ["black", [0, 0, 0]],
  ];
  let best: Colour | "black" = "black";
  let distance = Number.POSITIVE_INFINITY;
  for (const [name, value] of named) {
    const d = value.reduce((sum, channel, index) => sum + (channel - (rgb[index] ?? 0)) ** 2, 0);
    if (d < distance) {
      best = name;
      distance = d;
    }
  }
  return best;
}

/**
 * The size of the photo `body` as Chromium decodes it, and the colours at
 * the middle of its quadrants: top left, top right, bottom left, bottom
 * right.
 */
export async function quadrantsOf(
  page: Page,
  body: Buffer,
  type = "image/jpeg",
): Promise<{ width: number; height: number; colours: (Colour | "black")[] }> {
  const read = await page.evaluate(
    async ([base64, type]) => {
      const bytes = Uint8Array.from(atob(base64), (char) => char.charCodeAt(0));
      const bitmap = await createImageBitmap(new Blob([bytes], { type }));
      const canvas = document.createElement("canvas");
      canvas.width = bitmap.width;
      canvas.height = bitmap.height;
      const context = canvas.getContext("2d");
      if (context === null) throw new Error("no canvas");
      context.drawImage(bitmap, 0, 0);
      const at = (x: number, y: number) => [
        ...context
          .getImageData(Math.floor(bitmap.width * x), Math.floor(bitmap.height * y), 1, 1)
          .data.subarray(0, 3),
      ];
      return {
        width: bitmap.width,
        height: bitmap.height,
        rgb: [at(0.25, 0.25), at(0.75, 0.25), at(0.25, 0.75), at(0.75, 0.75)],
      };
    },
    [body.toString("base64"), type] as const,
  );
  return { width: read.width, height: read.height, colours: read.rgb.map(nearest) };
}
