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
 * As `headerSize`, for a smaller version that the hub made and signed. Only
 * such a one is an AVIF. Of a stranger's AVIF this size says nothing: its
 * picture can be larger.
 */
export function versionSize(bytes: Uint8Array, mediaType: string): HeaderSize | null {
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
 * The boxes of a still picture as the hub writes them: `ftyp`, then `meta`
 * with the size in `iprp`, `ipco` and `ispe`, each within the one around it.
 * Each step into or over a box moves on by at least 8 bytes, so the loop ends
 * within the length of the bytes.
 */
function avifSize(bytes: Uint8Array): HeaderSize | null {
  if (!ascii(bytes, 4, "ftypavif")) return null;
  const data = view(bytes);
  // The boxes on the way, with what stands before the first box in each.
  const way: [name: string, skip: number][] = [
    ["meta", 4],
    ["iprp", 0],
    ["ipco", 0],
  ];
  let at = 0;
  let end = bytes.length;
  while (at + 20 <= end) {
    const size = data.getUint32(at);
    if (size < 8 || at + size > end) return null;
    const [next] = way;
    if (next === undefined && size === 20 && ascii(bytes, at + 4, "ispe")) {
      return { width: data.getUint32(at + 12), height: data.getUint32(at + 16) };
    }
    if (next !== undefined && ascii(bytes, at + 4, next[0])) {
      end = at + size;
      at += 8 + next[1];
      way.shift();
    } else {
      at += size;
    }
  }
  return null;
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
