// What the app reads of verified image bytes before the platform's decoder
// sees them. The bytes match what the creator signed, but the creator is a
// stranger too: the decoder gets only an image whose own header has the
// signed type and a pixel count the hub's scan accepts.

/**
 * The most pixels the hub's scan accepts in an image: `HUB_IMAGE_MAX_PIXELS`
 * of `crates/ws-ffi/src/media.rs`, which a test there ties to the scanner's
 * limit. `test/image-header.test.ts` reads that line, so the two
 * cannot drift. At 4 bytes a pixel a decoded image of this size takes
 * 256 MiB.
 */
export const HUB_IMAGE_MAX_PIXELS = 2 ** 26;

/** The pixel size an image's header states, before any orientation. */
export type HeaderSize = { readonly width: number; readonly height: number };

/**
 * The size the header of `bytes` states, read as `mediaType` and nothing
 * else, or `null` when the bytes do not start as that type says or state
 * no size, as a side of 0 states none. Never sniffs: PNG bytes under
 * `image/jpeg` give `null`.
 */
export function headerSize(bytes: Uint8Array, mediaType: string): HeaderSize | null {
  return positive(statedSize(bytes, mediaType));
}

/**
 * As `headerSize`, for an image that a hub scanned or made. Only such a one may
 * be an AVIF: what a decoder reads of one is checked on the hub, and this reads
 * only its size. Never for the photo of a private message, which no hub scans.
 */
export function scannedSize(bytes: Uint8Array, mediaType: string): HeaderSize | null {
  return mediaType === "image/avif" ? positive(avifSize(bytes)) : headerSize(bytes, mediaType);
}

const positive = (size: HeaderSize | null): HeaderSize | null =>
  size === null || size.width === 0 || size.height === 0 ? null : size;

function statedSize(bytes: Uint8Array, mediaType: string): HeaderSize | null {
  switch (mediaType) {
    case "image/png":
      return pngSize(bytes);
    case "image/jpeg":
      return jpegSize(bytes);
    case "image/webp":
      return webpSize(bytes);
    default:
      return null;
  }
}

/** Whether a size `headerSize` read is one the hub's scan accepts: at most `HUB_IMAGE_MAX_PIXELS`. */
export function withinScanLimit(size: HeaderSize): boolean {
  return size.width * size.height <= HUB_IMAGE_MAX_PIXELS;
}

const PNG_SIGNATURE = [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a];

function startsWith(bytes: Uint8Array, at: number, expected: readonly number[]): boolean {
  if (bytes.length < at + expected.length) return false;
  return expected.every((byte, i) => bytes[at + i] === byte);
}

function ascii(bytes: Uint8Array, at: number, text: string): boolean {
  return startsWith(
    bytes,
    at,
    [...text].map((char) => char.charCodeAt(0)),
  );
}

function view(bytes: Uint8Array): DataView {
  return new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
}

/** The signature, then the first chunk, which must be IHDR of 13 bytes. */
function pngSize(bytes: Uint8Array): HeaderSize | null {
  if (!startsWith(bytes, 0, PNG_SIGNATURE) || bytes.length < 24) return null;
  const data = view(bytes);
  if (data.getUint32(8) !== 13 || !ascii(bytes, 12, "IHDR")) return null;
  return { width: data.getUint32(16), height: data.getUint32(20) };
}

/**
 * The start of image, then segment by segment to the first start of frame.
 * Each step moves on by at least two bytes, so the loop ends within the
 * length of the bytes.
 */
function jpegSize(bytes: Uint8Array): HeaderSize | null {
  if (!startsWith(bytes, 0, [0xff, 0xd8])) return null;
  const data = view(bytes);
  let at = 2;
  while (at + 4 <= bytes.length) {
    if (bytes[at] !== 0xff) return null;
    const marker = bytes[at + 1] ?? 0;
    // Fill bytes before a marker.
    if (marker === 0xff) {
      at += 1;
      continue;
    }
    // Markers without a length: TEM and the restart markers.
    if (marker === 0x01 || (marker >= 0xd0 && marker <= 0xd7)) {
      at += 2;
      continue;
    }
    // The end of the image or the start of the scan before any frame.
    if (marker === 0xd9 || marker === 0xda) return null;
    const length = data.getUint16(at + 2);
    if (length < 2) return null;
    // SOF0 to SOF15, apart from DHT (C4), JPG (C8) and DAC (CC).
    const isFrame = marker >= 0xc0 && marker <= 0xcf && ![0xc4, 0xc8, 0xcc].includes(marker);
    if (isFrame) {
      if (length < 7 || at + 9 > bytes.length) return null;
      return { width: data.getUint16(at + 7), height: data.getUint16(at + 5) };
    }
    at += 2 + length;
  }
  return null;
}

/**
 * A still picture in the one form that the hub takes and writes
 * (`crates/ws-imaging/src/avif.rs`), where everything up to the size has a
 * fixed place. A decoder goes by the size in the AV1 stream and not by the one
 * of the file, so both must be the same.
 */
function avifSize(bytes: Uint8Array): HeaderSize | null {
  const named = [
    [4, "ftypavif"],
    [36, "meta"],
    [95, "iloc"],
    [176, "ispe"],
  ] as const;
  if (bytes.length < 192 || !named.every(([at, name]) => ascii(bytes, at, name))) return null;
  const data = view(bytes);
  const size = { width: data.getUint32(184), height: data.getUint32(188) };
  // The picture starts where the file says, right after the head of its box.
  const at = 32 + data.getUint32(32) + 8;
  if (data.getUint32(113) !== at || !ascii(bytes, at - 4, "mdat")) return null;
  // A sequence header of one still picture, with its length in one byte.
  if (bytes.length < at + 9 || bytes[at] !== 0x0a || ((bytes[at + 2] ?? 0) & 0xf8) !== 0x18) {
    return null;
  }
  let next = (at + 2) * 8 + 10;
  const read = (bits: number): number => {
    let value = 0;
    for (const end = next + bits; next < end; next++) {
      value = value * 2 + (((bytes[next >> 3] ?? 0) >> (7 - (next & 7))) & 1);
    }
    return value;
  };
  const [across, down] = [read(4) + 1, read(4) + 1];
  const same = read(across) + 1 === size.width && read(down) + 1 === size.height;
  return same ? size : null;
}

/** RIFF, WEBP, then the first chunk: VP8, VP8L or VP8X. */
function webpSize(bytes: Uint8Array): HeaderSize | null {
  if (!ascii(bytes, 0, "RIFF") || !ascii(bytes, 8, "WEBP") || bytes.length < 30) return null;
  const data = view(bytes);
  if (ascii(bytes, 12, "VP8 ")) {
    // A key frame: a frame tag of 3 bytes, the start code 9D 01 2A, then
    // 14 bits of width and of height, each with 2 bits of scale above.
    if (!startsWith(bytes, 23, [0x9d, 0x01, 0x2a])) return null;
    return { width: data.getUint16(26, true) & 0x3fff, height: data.getUint16(28, true) & 0x3fff };
  }
  if (ascii(bytes, 12, "VP8L")) {
    // The signature 0x2F, then 14 bits each of width and height, minus one.
    if (bytes[20] !== 0x2f) return null;
    const bits = data.getUint32(21, true);
    return { width: (bits & 0x3fff) + 1, height: ((bits >>> 14) & 0x3fff) + 1 };
  }
  if (ascii(bytes, 12, "VP8X")) {
    // Flags and reserved bytes, then 24 bits each of canvas width and height, minus one.
    const width = (data.getUint16(24, true) | ((bytes[26] ?? 0) << 16)) + 1;
    const height = (data.getUint16(27, true) | ((bytes[29] ?? 0) << 16)) + 1;
    return { width, height };
  }
  return null;
}
