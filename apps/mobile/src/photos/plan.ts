// What the composer decides about a picked file before any decoder sees it,
// and the shape it gives the new copy it publishes. All of it is pure, so it
// runs the same on every platform; the decode and the encode are the
// platform's (`PhotoEncoder` in `prepare.ts`).

import type { AspectRatioCode } from "@whitespace/crypto";
import { HUB_IMAGE_MAX_PIXELS } from "@whitespace/crypto/image-header";

/**
 * The largest file the composer reads: `HUB_IMAGE_MAX_BYTES` of
 * `crates/ws-ffi/src/media.rs`, which a test there ties to the hub's scan.
 * A larger file is no photo the hub would take as it is, and the composer
 * reads the whole file into memory to check its header, so it refuses one
 * before reading it. `src/__tests__/photo-plan.test.ts` reads the Rust line.
 */
export const PICK_MAX_BYTES = 64 * 2 ** 20;

/**
 * The longer side of a published photo, at most: the tallest frame a post
 * gives a photo (`PHOTO_MAX_HEIGHT` of `packages/ui`, 720 pt) at the
 * densest phone screens of 3 device pixels to a point. No screen the app
 * runs on draws more of it, and a larger copy only costs upload time,
 * storage and every reader's download. A photo smaller than this keeps its
 * size: the composer never scales up.
 */
export const PUBLISH_LONG_SIDE = 2160;

/**
 * The shorter side of a published photo, at least. A copy is cropped to
 * one of the protocol's frames, so a long strip of a few pixels across
 * would become a photo of a pixel or two that no frame can show. Owner
 * decision, see the app README.
 */
export const PUBLISH_SHORT_SIDE = 64;

/**
 * The quality of the JPEG the composer writes, from 0 to 1, as the
 * browser's `toBlob` takes it: a choice of look and size, which the hub
 * does not limit. A photo of 2160 by 1728 pixels takes about 0.5 to 1.5 MB,
 * and the browser spec `compose-photos` reads the quality back from each
 * uploaded copy's quantisation table.
 */
export const PUBLISH_QUALITY = 0.9;

/**
 * The sides the picture of a page is written in, the first that fits, and its
 * most bytes: `SIDES` and `MAX_BYTES` of
 * `crates/modules/media/src/store/pictures.rs`. The side is `avatarSize.page` of
 * `packages/ui` at 3 device pixels to a point, with room to spare.
 */
export const PICTURE_SIDES = [384, 256] as const;
export const PICTURE_MAX_BYTES = 128 * 1024;

/** The one type the composer writes. JPEG is the type every platform's encoder writes as the hub's scan accepts it. */
export const PUBLISH_TYPE = "image/jpeg";

/**
 * The types the composer decodes: the types the hub scans, and nothing a page
 * could run. An AVIF only in the one form that our apps and the hub write.
 */
export type DecodedType = "image/jpeg" | "image/png" | "image/webp" | "image/avif";

/** Image formats the composer recognises and refuses, by the name a person knows them by. */
export type OtherFormat = "GIF" | "HEIC" | "AVIF" | "SVG" | "BMP" | "TIFF";

export type Sniffed =
  | { readonly kind: "decodable"; readonly mediaType: DecodedType }
  | { readonly kind: "other"; readonly format: OtherFormat }
  | { readonly kind: "unknown" };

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

/** ISO base media brands of HEIF still images, and of AVIF. */
const HEIF_BRANDS = ["heic", "heix", "hevc", "hevx", "heim", "heis", "mif1", "msf1"];
const AVIF_BRANDS = ["avif", "avis"];

/**
 * What the first bytes of a picked file say it is. The file's name and the
 * type the platform claims for it are ignored: the person's file may be
 * named anything, and only the bytes reach a decoder. An SVG is recognised
 * so it can be refused by name: it is a document that can load and run
 * things, and no decoder of the page ever gets one.
 */
export function sniff(head: Uint8Array): Sniffed {
  if (startsWith(head, 0, [0xff, 0xd8, 0xff]))
    return { kind: "decodable", mediaType: "image/jpeg" };
  if (startsWith(head, 0, [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a])) {
    return { kind: "decodable", mediaType: "image/png" };
  }
  if (ascii(head, 0, "RIFF") && ascii(head, 8, "WEBP")) {
    return { kind: "decodable", mediaType: "image/webp" };
  }
  if (ascii(head, 0, "GIF87a") || ascii(head, 0, "GIF89a")) return { kind: "other", format: "GIF" };
  if (ascii(head, 4, "ftyp")) {
    if (AVIF_BRANDS.some((brand) => ascii(head, 8, brand)))
      return { kind: "other", format: "AVIF" };
    if (HEIF_BRANDS.some((brand) => ascii(head, 8, brand)))
      return { kind: "other", format: "HEIC" };
  }
  if (ascii(head, 0, "BM")) return { kind: "other", format: "BMP" };
  if (
    startsWith(head, 0, [0x49, 0x49, 0x2a, 0x00]) ||
    startsWith(head, 0, [0x4d, 0x4d, 0x00, 0x2a])
  ) {
    return { kind: "other", format: "TIFF" };
  }
  if (looksLikeSvg(head)) return { kind: "other", format: "SVG" };
  return { kind: "unknown" };
}

/** An XML or SVG start within the first kilobyte, after an optional byte order mark and white space. */
function looksLikeSvg(head: Uint8Array): boolean {
  const text = new TextDecoder("utf-8", { fatal: false })
    .decode(head.subarray(0, 1024))
    .replace(/^\uFEFF/, "")
    .trimStart()
    .toLowerCase();
  return text.startsWith("<?xml") || text.startsWith("<svg") || text.includes("<svg");
}

/** Whether a decoder may get an image of this size: at most the hub's pixel limit. */
export function decodable(width: number, height: number): boolean {
  return width > 0 && height > 0 && width * height <= HUB_IMAGE_MAX_PIXELS;
}

/** The six frames of the posts protocol (section 8.4), width to height, by code. */
export const ASPECTS: Readonly<Record<AspectRatioCode, readonly [number, number]>> = {
  1: [1, 1],
  2: [4, 5],
  3: [3, 4],
  4: [9, 16],
  5: [4, 3],
  6: [16, 9],
};

/** The codes in the order the composer offers them: square, then portrait, then landscape. */
export const ASPECT_CODES: readonly AspectRatioCode[] = [1, 2, 3, 4, 5, 6];

/**
 * The frame nearest to a photo of `width` by `height`, so the crop cuts
 * the least: the distance is taken between logarithms of the ratios, so
 * 2:1 and 1:2 are equally far from square. Ties go to the first code in
 * `ASPECT_CODES`.
 */
export function nearestAspect(width: number, height: number): AspectRatioCode {
  const target = Math.log(width / height);
  let best: AspectRatioCode = 1;
  let distance = Number.POSITIVE_INFINITY;
  for (const code of ASPECT_CODES) {
    const [a, b] = ASPECTS[code];
    const here = Math.abs(Math.log(a / b) - target);
    if (here < distance) {
      best = code;
      distance = here;
    }
  }
  return best;
}

/** The part of the decoded photo the copy shows, and the copy's size in pixels. */
export type Crop = {
  /** The rectangle of the source, in its pixels after orientation. */
  readonly x: number;
  readonly y: number;
  readonly width: number;
  readonly height: number;
  /** The size of the copy, which matches the frame by posts section 10.5. */
  readonly outWidth: number;
  readonly outHeight: number;
};

/**
 * The largest rectangle of the frame `aspect` inside a photo of `width` by
 * `height`, centred, and the copy's size: its longer side the rectangle's,
 * at most `longSide`, and its shorter side rounded to whole
 * pixels, so the copy matches the frame as section 10.5 counts it (one side
 * rounded, nothing more). Each side is at least 1.
 */
export function cropFor(
  width: number,
  height: number,
  aspect: AspectRatioCode,
  longSide = PUBLISH_LONG_SIDE,
): Crop {
  const [a, b] = ASPECTS[aspect];
  // The rectangle: the photo's full width, or its full height, whichever
  // keeps the frame inside the photo.
  const cropWidth = Math.min(width, (height * a) / b);
  const cropHeight = (cropWidth * b) / a;
  const wide = a >= b;
  const long = Math.max(1, Math.min(longSide, Math.round(wide ? cropWidth : cropHeight)));
  const short = Math.max(1, Math.round((long * Math.min(a, b)) / Math.max(a, b)));
  return {
    x: (width - cropWidth) / 2,
    y: (height - cropHeight) / 2,
    width: cropWidth,
    height: cropHeight,
    outWidth: wide ? long : short,
    outHeight: wide ? short : long,
  };
}

/** Whether `width` by `height` matches the frame `aspect` by posts section 10.5. */
export function matches(width: number, height: number, aspect: AspectRatioCode): boolean {
  const [a, b] = ASPECTS[aspect];
  return 2 * Math.abs(width * b - height * a) <= Math.max(a, b);
}

/** Whether a viewer needs this application segment: the ones the hub accepts, apart from Exif. */
function drawsWith(marker: number, body: Uint8Array): boolean {
  switch (marker) {
    // A header without a thumbnail: its last two bytes are the thumbnail's size.
    case 0xe0:
      return ascii(body, 0, "JFIF\0") && body.length === 14 && body[12] === 0 && body[13] === 0;
    case 0xe2:
      return ascii(body, 0, "ICC_PROFILE\0");
    case 0xee:
      return ascii(body, 0, "Adobe") && body.length === 12;
    default:
      return false;
  }
}

/**
 * Whether the last part of an image file is there, so a download that broke
 * off is refused and not published half grey: some decoders fill what is
 * missing without a word. What follows the picture, such as the video of a
 * motion photo, does not count.
 */
export function complete(bytes: Uint8Array, mediaType: DecodedType): boolean {
  const data = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  switch (mediaType) {
    case "image/jpeg": {
      // The preview inside a photo's Exif block has an end of its own, so
      // only the end after the start of the scan counts.
      let scan = 2;
      while (bytes[scan + 1] !== 0xda) {
        if (scan + 4 > bytes.length) return false;
        const marker = bytes[scan + 1] ?? 0;
        // A fill byte, or a marker without a length, as in `headerSize`.
        const alone = marker === 0x01 || (marker >= 0xd0 && marker <= 0xd7);
        scan += marker === 0xff ? 1 : alone ? 2 : 2 + data.getUint16(scan + 2);
      }
      let end = bytes.lastIndexOf(0xd9);
      while (end > scan && bytes[end - 1] !== 0xff) end = bytes.lastIndexOf(0xd9, end - 1);
      return end > scan;
    }
    case "image/png": {
      let at = 8;
      while (at + 12 <= bytes.length && !ascii(bytes, at + 4, "IEND"))
        at += 12 + data.getUint32(at);
      return at + 12 <= bytes.length;
    }
    case "image/webp":
      return data.getUint32(4, true) + 8 <= bytes.length;
    case "image/avif": {
      // The box with the picture ends the file. `scannedSize` found its head, so it is there.
      const picture = 32 + data.getUint32(32);
      return picture + data.getUint32(picture) === bytes.length;
    }
  }
}

/**
 * `jpeg` without what an encoder wrote beside the picture, or `null` for
 * bytes that are no JPEG, also when a segment is cut off. iOS adds an Exif
 * and a Photoshop segment to every JPEG, probably also to the ones Safari
 * writes, and the hub takes no file with the second one. Of the application
 * segments and comments only what a viewer needs stays: the JFIF header, the
 * colour profile and the colour transform, so also a platform that copied a
 * photo's place, camera or thumbnail into the new file would not get it out
 * of the app.
 */
export function withoutMetadata(jpeg: Uint8Array): Uint8Array<ArrayBuffer> | null {
  if (!startsWith(jpeg, 0, [0xff, 0xd8])) return null;
  const kept = [jpeg.subarray(0, 2)];
  let at = 2;
  while (at + 4 <= jpeg.length && jpeg[at] === 0xff) {
    const marker = jpeg[at + 1] ?? 0;
    // A fill byte before the marker.
    if (marker === 0xff) {
      at += 1;
      continue;
    }
    const length = ((jpeg[at + 2] ?? 0) << 8) | (jpeg[at + 3] ?? 0);
    const end = at + 2 + length;
    if (length < 2 || end > jpeg.length) return null;
    // From the start of the scan on there is only the picture.
    if (marker === 0xda) {
      kept.push(jpeg.subarray(at));
      const copy = new Uint8Array(kept.reduce((sum, part) => sum + part.length, 0));
      let to = 0;
      for (const part of kept) {
        copy.set(part, to);
        to += part.length;
      }
      return copy;
    }
    const beside = marker === 0xfe || (marker >= 0xe0 && marker <= 0xef);
    if (!beside || drawsWith(marker, jpeg.subarray(at + 4, end))) kept.push(jpeg.subarray(at, end));
    at = end;
  }
  return null;
}
