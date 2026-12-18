// A blurhash decoder for photo placeholders. The hash comes from the hub,
// which is a stranger to the creator's image and may be wrong or hostile, so
// every input is checked before any work: the length must be the one the
// hash's own size flag states, every character must be of the alphabet, and
// the output size is the caller's, capped at `BLURHASH_MAX_SIDE`. The work is
// at most 81 components for each of at most 64 by 64 pixels.
//
// The algorithm is the published one (https://github.com/woltapp/blurhash,
// MIT): a base 83 header, a DC colour in sRGB and AC components quantised
// to 19 steps each.

const ALPHABET =
  "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz#$%*+,-.:;=?@[]^_{|}~";

/** The largest side, in pixels, the decoder draws. A placeholder is scaled up, so more adds nothing. */
export const BLURHASH_MAX_SIDE = 64;

/** Pixels as rows of RGB bytes, top row first. */
export type DecodedBlurhash = {
  readonly width: number;
  readonly height: number;
  readonly rgb: Uint8Array;
};

function digit(char: string): number {
  return ALPHABET.indexOf(char);
}

/** The base 83 value of `text`, or -1 when a character is not of the alphabet. */
function decode83(text: string): number {
  let value = 0;
  for (const char of text) {
    const d = digit(char);
    if (d < 0) return -1;
    value = value * 83 + d;
  }
  return value;
}

function toLinear(value: number): number {
  const v = value / 255;
  return v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4;
}

function toSrgb(value: number): number {
  const v = Math.min(1, Math.max(0, value));
  const s = v <= 0.0031308 ? v * 12.92 : 1.055 * v ** (1 / 2.4) - 0.055;
  return Math.round(s * 255);
}

function signedPow(value: number, exponent: number): number {
  return Math.sign(value) * Math.abs(value) ** exponent;
}

/**
 * Whether `hash` has the form of a blurhash: a size flag, a length that
 * matches it, and only characters of the alphabet.
 */
export function isBlurhash(hash: string): boolean {
  if (hash.length < 6) return false;
  const sizeFlag = decode83(hash.charAt(0));
  // 80 is 9 by 9 components, the most the format has.
  if (sizeFlag < 0 || sizeFlag > 80) return false;
  const numX = (sizeFlag % 9) + 1;
  const numY = Math.floor(sizeFlag / 9) + 1;
  if (hash.length !== 4 + 2 * numX * numY) return false;
  return [...hash].every((char) => digit(char) >= 0);
}

/**
 * The pixels of `hash` at `width` by `height`, each side clamped to 1 to
 * `BLURHASH_MAX_SIDE`, or `null` for a string that is not a blurhash.
 */
export function decodeBlurhash(
  hash: string,
  width: number,
  height: number,
): DecodedBlurhash | null {
  if (!isBlurhash(hash)) return null;
  const w = clampSide(width);
  const h = clampSide(height);
  const sizeFlag = decode83(hash.charAt(0));
  const numX = (sizeFlag % 9) + 1;
  const numY = Math.floor(sizeFlag / 9) + 1;
  const maximum = (decode83(hash.charAt(1)) + 1) / 166;
  const colors: [number, number, number][] = [];
  const dc = decode83(hash.slice(2, 6));
  colors.push([toLinear(dc >> 16), toLinear((dc >> 8) & 255), toLinear(dc & 255)]);
  for (let i = 1; i < numX * numY; i++) {
    const value = decode83(hash.slice(4 + i * 2, 6 + i * 2));
    const r = Math.floor(value / (19 * 19));
    const g = Math.floor(value / 19) % 19;
    const b = value % 19;
    colors.push([
      signedPow((r - 9) / 9, 2) * maximum,
      signedPow((g - 9) / 9, 2) * maximum,
      signedPow((b - 9) / 9, 2) * maximum,
    ]);
  }
  const rgb = new Uint8Array(w * h * 3);
  for (let y = 0; y < h; y++) {
    for (let x = 0; x < w; x++) {
      let r = 0;
      let g = 0;
      let b = 0;
      for (let j = 0; j < numY; j++) {
        for (let i = 0; i < numX; i++) {
          const basis = Math.cos((Math.PI * x * i) / w) * Math.cos((Math.PI * y * j) / h);
          const color = colors[i + j * numX];
          if (color === undefined) continue;
          r += color[0] * basis;
          g += color[1] * basis;
          b += color[2] * basis;
        }
      }
      const at = (y * w + x) * 3;
      rgb[at] = toSrgb(r);
      rgb[at + 1] = toSrgb(g);
      rgb[at + 2] = toSrgb(b);
    }
  }
  return { width: w, height: h, rgb };
}

function clampSide(side: number): number {
  if (!Number.isFinite(side)) return 1;
  return Math.min(BLURHASH_MAX_SIDE, Math.max(1, Math.round(side)));
}

const BASE64 = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

function base64(bytes: Uint8Array): string {
  let out = "";
  for (let i = 0; i < bytes.length; i += 3) {
    const a = bytes[i] ?? 0;
    const b = bytes[i + 1] ?? 0;
    const c = bytes[i + 2] ?? 0;
    const n = (a << 16) | (b << 8) | c;
    out += BASE64.charAt((n >> 18) & 63) + BASE64.charAt((n >> 12) & 63);
    out += i + 1 < bytes.length ? BASE64.charAt((n >> 6) & 63) : "=";
    out += i + 2 < bytes.length ? BASE64.charAt(n & 63) : "=";
  }
  return out;
}

/**
 * The pixels as an uncompressed 24-bit BMP in a `data:` address, which every
 * platform's image view draws and scales smoothly. Made here, from decoded
 * numbers, so no byte of the hub's reaches a decoder.
 */
export function bmpDataUri({ width, height, rgb }: DecodedBlurhash): string {
  const rowSize = Math.ceil((width * 3) / 4) * 4;
  const size = 54 + rowSize * height;
  const bytes = new Uint8Array(size);
  const view = new DataView(bytes.buffer);
  bytes[0] = 0x42;
  bytes[1] = 0x4d;
  view.setUint32(2, size, true);
  view.setUint32(10, 54, true);
  view.setUint32(14, 40, true);
  view.setInt32(18, width, true);
  view.setInt32(22, height, true);
  view.setUint16(26, 1, true);
  view.setUint16(28, 24, true);
  view.setUint32(34, rowSize * height, true);
  // BMP rows run bottom up, each pixel blue, green, red.
  for (let y = 0; y < height; y++) {
    const row = 54 + (height - 1 - y) * rowSize;
    for (let x = 0; x < width; x++) {
      const from = (y * width + x) * 3;
      const to = row + x * 3;
      bytes[to] = rgb[from + 2] ?? 0;
      bytes[to + 1] = rgb[from + 1] ?? 0;
      bytes[to + 2] = rgb[from] ?? 0;
    }
  }
  return `data:image/bmp;base64,${base64(bytes)}`;
}
