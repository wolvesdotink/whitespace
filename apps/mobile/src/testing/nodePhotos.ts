// Photo tools for tests that run in Node, which has no image decoder or
// encoder: a PNG decoder for the images `@whitespace/crypto/test-png`
// draws, a small baseline JPEG encoder (ITU T.81, the example tables of its
// annex K, 4:4:4 sampling, one table for all three components), a
// `PhotoEncoder` built from both, and a JPEG with location metadata, for
// the files a person might pick. Nothing here comes from a file of unknown
// origin: every image is drawn in code.

import { inflateSync } from "node:zlib";
import type { PhotoEncoder } from "../photos/prepare";

export type Pixels = {
  readonly width: number;
  readonly height: number;
  /** Red, green and blue, one byte each, row by row. */
  readonly rgb: Uint8Array;
};

/**
 * Decodes an 8-bit PNG of colour type 2 (RGB) or 6 (RGBA), which is what
 * `png` and `scene` write. Transparent parts are drawn over white, as the
 * web build's encoder draws them. Answers `null` for any other PNG.
 */
export function decodePng(bytes: Uint8Array): Pixels | null {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  let at = 8;
  let width = 0;
  let height = 0;
  let channels = 0;
  const data: Uint8Array[] = [];
  while (at + 8 <= bytes.length) {
    const length = view.getUint32(at);
    const kind = new TextDecoder().decode(bytes.subarray(at + 4, at + 8));
    const body = bytes.subarray(at + 8, at + 8 + length);
    if (kind === "IHDR") {
      width = view.getUint32(at + 8);
      height = view.getUint32(at + 12);
      const depth = body[8];
      const colour = body[9];
      if (depth !== 8 || (colour !== 2 && colour !== 6) || body[12] !== 0) return null;
      channels = colour === 2 ? 3 : 4;
    } else if (kind === "IDAT") {
      data.push(body);
    } else if (kind === "IEND") {
      break;
    }
    at += 12 + length;
  }
  if (width === 0 || height === 0 || channels === 0) return null;
  const raw = inflateSync(Buffer.concat(data));
  const stride = width * channels;
  const rows = new Uint8Array(height * stride);
  for (let y = 0; y < height; y++) {
    const filter = raw[y * (stride + 1)] ?? 0;
    const line = raw.subarray(y * (stride + 1) + 1, (y + 1) * (stride + 1));
    for (let x = 0; x < stride; x++) {
      const left = x >= channels ? (rows[y * stride + x - channels] ?? 0) : 0;
      const up = y > 0 ? (rows[(y - 1) * stride + x] ?? 0) : 0;
      const corner = y > 0 && x >= channels ? (rows[(y - 1) * stride + x - channels] ?? 0) : 0;
      const value = line[x] ?? 0;
      let predicted = 0;
      if (filter === 1) predicted = left;
      else if (filter === 2) predicted = up;
      else if (filter === 3) predicted = (left + up) >> 1;
      else if (filter === 4) {
        const p = left + up - corner;
        const [pa, pb, pc] = [Math.abs(p - left), Math.abs(p - up), Math.abs(p - corner)];
        predicted = pa <= pb && pa <= pc ? left : pb <= pc ? up : corner;
      }
      rows[y * stride + x] = (value + predicted) & 0xff;
    }
  }
  const rgb = new Uint8Array(width * height * 3);
  for (let i = 0; i < width * height; i++) {
    const alpha = channels === 4 ? (rows[i * 4 + 3] ?? 255) / 255 : 1;
    for (let c = 0; c < 3; c++) {
      const value = rows[i * channels + c] ?? 0;
      rgb[i * 3 + c] = Math.round(value * alpha + 255 * (1 - alpha));
    }
  }
  return { width, height, rgb };
}

const ZIGZAG = [
  0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20,
  13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59, 52,
  45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];

/** The luminance quantisation table of annex K.1, in natural order. */
const LUMA_TABLE = [
  16, 11, 10, 16, 24, 40, 51, 61, 12, 12, 14, 19, 26, 58, 60, 55, 14, 13, 16, 24, 40, 57, 69, 56,
  14, 17, 22, 29, 51, 87, 80, 62, 18, 22, 37, 56, 68, 109, 103, 77, 24, 35, 55, 64, 81, 104, 113,
  92, 49, 64, 78, 87, 103, 121, 120, 101, 72, 92, 95, 98, 112, 100, 103, 99,
];

/** The luminance DC and AC Huffman tables of annex K.3. */
const DC_BITS = [0, 1, 5, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0];
const DC_VALUES = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11];
const AC_BITS = [0, 2, 1, 3, 3, 2, 4, 3, 5, 5, 4, 4, 0, 0, 1, 0x7d];
const AC_VALUES = [
  0x01, 0x02, 0x03, 0x00, 0x04, 0x11, 0x05, 0x12, 0x21, 0x31, 0x41, 0x06, 0x13, 0x51, 0x61, 0x07,
  0x22, 0x71, 0x14, 0x32, 0x81, 0x91, 0xa1, 0x08, 0x23, 0x42, 0xb1, 0xc1, 0x15, 0x52, 0xd1, 0xf0,
  0x24, 0x33, 0x62, 0x72, 0x82, 0x09, 0x0a, 0x16, 0x17, 0x18, 0x19, 0x1a, 0x25, 0x26, 0x27, 0x28,
  0x29, 0x2a, 0x34, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3a, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48, 0x49,
  0x4a, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58, 0x59, 0x5a, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68, 0x69,
  0x6a, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7a, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88, 0x89,
  0x8a, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9a, 0xa2, 0xa3, 0xa4, 0xa5, 0xa6, 0xa7,
  0xa8, 0xa9, 0xaa, 0xb2, 0xb3, 0xb4, 0xb5, 0xb6, 0xb7, 0xb8, 0xb9, 0xba, 0xc2, 0xc3, 0xc4, 0xc5,
  0xc6, 0xc7, 0xc8, 0xc9, 0xca, 0xd2, 0xd3, 0xd4, 0xd5, 0xd6, 0xd7, 0xd8, 0xd9, 0xda, 0xe1, 0xe2,
  0xe3, 0xe4, 0xe5, 0xe6, 0xe7, 0xe8, 0xe9, 0xea, 0xf1, 0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8,
  0xf9, 0xfa,
];

type Code = { readonly code: number; readonly length: number };

function codes(bits: readonly number[], values: readonly number[]): Map<number, Code> {
  const table = new Map<number, Code>();
  let code = 0;
  let k = 0;
  for (let length = 1; length <= 16; length++) {
    for (let i = 0; i < (bits[length - 1] ?? 0); i++) {
      table.set(values[k] ?? 0, { code, length });
      k++;
      code++;
    }
    code <<= 1;
  }
  return table;
}

const DC_CODES = codes(DC_BITS, DC_VALUES);
const AC_CODES = codes(AC_BITS, AC_VALUES);

class Bits {
  readonly out: number[] = [];
  #byte = 0;
  #count = 0;

  write(value: number, length: number): void {
    for (let i = length - 1; i >= 0; i--) {
      this.#byte = (this.#byte << 1) | ((value >> i) & 1);
      this.#count++;
      if (this.#count === 8) {
        this.out.push(this.#byte);
        // A 0xFF in the entropy-coded data is followed by a stuffed zero.
        if (this.#byte === 0xff) this.out.push(0);
        this.#byte = 0;
        this.#count = 0;
      }
    }
  }

  code(table: Map<number, Code>, symbol: number): void {
    const found = table.get(symbol);
    if (found === undefined) throw new Error(`no Huffman code for ${symbol}`);
    this.write(found.code, found.length);
  }

  /** Pads the last byte with one bits. */
  finish(): void {
    while (this.#count !== 0) this.write(1, 1);
  }
}

const COS = Array.from({ length: 64 }, (_, i) =>
  Math.cos(((2 * (i % 8) + 1) * Math.floor(i / 8) * Math.PI) / 16),
);

/** The bits of `value` as T.81 F.1.2 codes a coefficient: its size and its bits. */
function sized(value: number): { size: number; bits: number } {
  const magnitude = Math.abs(value);
  const size = magnitude === 0 ? 0 : Math.floor(Math.log2(magnitude)) + 1;
  return { size, bits: value < 0 ? value + (1 << size) - 1 : value };
}

/** A baseline JPEG of `pixels` at `quality` (1 to 100), with a JFIF header and nothing else. */
export function encodeJpeg(pixels: Pixels, quality = 90): Uint8Array<ArrayBuffer> {
  const { width, height, rgb } = pixels;
  const scale = quality < 50 ? 5000 / quality : 200 - quality * 2;
  const table = LUMA_TABLE.map((t) =>
    Math.min(255, Math.max(1, Math.floor((t * scale + 50) / 100))),
  );
  const planes = [
    new Float64Array(width * height),
    new Float64Array(width * height),
    new Float64Array(width * height),
  ];
  for (let i = 0; i < width * height; i++) {
    const r = rgb[i * 3] ?? 0;
    const g = rgb[i * 3 + 1] ?? 0;
    const b = rgb[i * 3 + 2] ?? 0;
    planes[0]?.set([0.299 * r + 0.587 * g + 0.114 * b], i);
    planes[1]?.set([-0.168736 * r - 0.331264 * g + 0.5 * b + 128], i);
    planes[2]?.set([0.5 * r - 0.418688 * g - 0.081312 * b + 128], i);
  }
  const bits = new Bits();
  const previous = [0, 0, 0];
  const block = new Float64Array(64);
  for (let by = 0; by < height; by += 8) {
    for (let bx = 0; bx < width; bx += 8) {
      for (let c = 0; c < 3; c++) {
        const plane = planes[c] ?? new Float64Array();
        for (let y = 0; y < 8; y++) {
          for (let x = 0; x < 8; x++) {
            const sx = Math.min(width - 1, bx + x);
            const sy = Math.min(height - 1, by + y);
            block[y * 8 + x] = (plane[sy * width + sx] ?? 0) - 128;
          }
        }
        const quantised = new Array<number>(64).fill(0);
        for (let v = 0; v < 8; v++) {
          for (let u = 0; u < 8; u++) {
            let sum = 0;
            for (let y = 0; y < 8; y++) {
              for (let x = 0; x < 8; x++) {
                sum += (block[y * 8 + x] ?? 0) * (COS[u * 8 + x] ?? 0) * (COS[v * 8 + y] ?? 0);
              }
            }
            const cu = u === 0 ? Math.SQRT1_2 : 1;
            const cv = v === 0 ? Math.SQRT1_2 : 1;
            quantised[v * 8 + u] = Math.round((0.25 * cu * cv * sum) / (table[v * 8 + u] ?? 1));
          }
        }
        const dc = quantised[0] ?? 0;
        const diff = sized(dc - (previous[c] ?? 0));
        previous[c] = dc;
        bits.code(DC_CODES, diff.size);
        if (diff.size > 0) bits.write(diff.bits, diff.size);
        let run = 0;
        for (let k = 1; k < 64; k++) {
          const value = quantised[ZIGZAG[k] ?? 0] ?? 0;
          if (value === 0) {
            run++;
            continue;
          }
          while (run > 15) {
            bits.code(AC_CODES, 0xf0);
            run -= 16;
          }
          const ac = sized(value);
          bits.code(AC_CODES, (run << 4) | ac.size);
          bits.write(ac.bits, ac.size);
          run = 0;
        }
        if (run > 0) bits.code(AC_CODES, 0x00);
      }
    }
  }
  bits.finish();
  const segment = (marker: number, body: readonly number[]) => [
    0xff,
    marker,
    (body.length + 2) >> 8,
    (body.length + 2) & 0xff,
    ...body,
  ];
  const jfif = [0x4a, 0x46, 0x49, 0x46, 0, 1, 1, 0, 0, 1, 0, 1, 0, 0];
  const frame = [
    8,
    height >> 8,
    height & 0xff,
    width >> 8,
    width & 0xff,
    3,
    1,
    0x11,
    0,
    2,
    0x11,
    0,
    3,
    0x11,
    0,
  ];
  const huffman = [0x00, ...DC_BITS, ...DC_VALUES, 0x10, ...AC_BITS, ...AC_VALUES];
  const scan = [3, 1, 0x00, 2, 0x00, 3, 0x00, 0, 63, 0];
  return Uint8Array.from([
    0xff,
    0xd8,
    ...segment(0xe0, jfif),
    ...segment(0xdb, [0, ...ZIGZAG.map((i) => table[i] ?? 1)]),
    ...segment(0xc0, frame),
    ...segment(0xc4, huffman),
    ...segment(0xda, scan),
    ...bits.out,
    0xff,
    0xd9,
  ]);
}

/**
 * `jpeg` with an APP1 segment right after its start that holds an EXIF
 * block whose GPS directory states a latitude: location metadata, as a
 * phone's camera writes it, which the hub refuses.
 */
export function jpegWithLocation(jpeg: Uint8Array): Uint8Array<ArrayBuffer> {
  const tiff = new Uint8Array(8 + 18 + 30);
  const view = new DataView(tiff.buffer);
  tiff.set([0x49, 0x49, 0x2a, 0x00]);
  view.setUint32(4, 8, true);
  // IFD0 at 8: one entry, the GPS directory pointer (LONG) to offset 26.
  view.setUint16(8, 1, true);
  view.setUint16(10, 0x8825, true);
  view.setUint16(12, 4, true);
  view.setUint32(14, 1, true);
  view.setUint32(18, 26, true);
  view.setUint32(22, 0, true);
  // The GPS directory at 26: the latitude reference and the latitude, each a SHORT of 1.
  view.setUint16(26, 2, true);
  for (const [index, tag] of [1, 2].entries()) {
    const at = 28 + index * 12;
    view.setUint16(at, tag, true);
    view.setUint16(at + 2, 3, true);
    view.setUint32(at + 4, 1, true);
    view.setUint16(at + 8, 1, true);
  }
  view.setUint32(52, 0, true);
  const body = [...new TextEncoder().encode("Exif\0\0"), ...tiff];
  return Uint8Array.from([
    ...jpeg.subarray(0, 2),
    0xff,
    0xe1,
    (body.length + 2) >> 8,
    (body.length + 2) & 0xff,
    ...body,
    ...jpeg.subarray(2),
  ]);
}

/** Whether `jpeg` holds an APP1 segment, where EXIF and XMP live. */
export function hasApp1(jpeg: Uint8Array): boolean {
  let at = 2;
  while (at + 4 <= jpeg.length && jpeg[at] === 0xff) {
    const marker = jpeg[at + 1] ?? 0;
    if (marker === 0xe1) return true;
    if (marker === 0xda) return false;
    at += 2 + (((jpeg[at + 2] ?? 0) << 8) | (jpeg[at + 3] ?? 0));
  }
  return false;
}

/**
 * The composer's encoder in Node: decodes a PNG, takes the crop by the
 * nearest pixel, and writes a new JPEG of the copy's size, as the web
 * build's encoder does with the browser's codecs. Answers `null` for any
 * file but a PNG it can read. `written` gets every copy, in order.
 */
export function nodePhotoEncoder(written: Uint8Array[] = []): PhotoEncoder {
  let copies = 0;
  return async (source, mediaType, crop) => {
    if (mediaType !== "image/png") return null;
    const decoded = decodePng(new Uint8Array(await source.arrayBuffer()));
    if (decoded === null) return null;
    const plan = crop(decoded.width, decoded.height);
    const rgb = new Uint8Array(plan.outWidth * plan.outHeight * 3);
    for (let y = 0; y < plan.outHeight; y++) {
      for (let x = 0; x < plan.outWidth; x++) {
        const sx = Math.min(
          decoded.width - 1,
          Math.floor(plan.x + ((x + 0.5) * plan.width) / plan.outWidth),
        );
        const sy = Math.min(
          decoded.height - 1,
          Math.floor(plan.y + ((y + 0.5) * plan.height) / plan.outHeight),
        );
        for (let c = 0; c < 3; c++) {
          rgb[(y * plan.outWidth + x) * 3 + c] =
            decoded.rgb[(sy * decoded.width + sx) * 3 + c] ?? 0;
        }
      }
    }
    const jpeg = encodeJpeg({ width: plan.outWidth, height: plan.outHeight, rgb });
    written.push(jpeg);
    copies += 1;
    return {
      blob: new Blob([jpeg], { type: "image/jpeg" }),
      width: plan.outWidth,
      height: plan.outHeight,
      uri: `node-copy:${copies}`,
      release: () => {},
    };
  };
}
