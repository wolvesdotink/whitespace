// From a picked file to the copy the composer publishes. The picked file is
// a stranger's input to the page's decoder, so it is bounded before any
// decoder sees it: by its first bytes, its size and the pixel count its own
// header states. The copy is always new: decoded, turned by its
// orientation, cropped, scaled and encoded again by the platform, so none
// of the file's own bytes, and none of its metadata, can reach an upload.

import type { AspectRatioCode } from "@whitespace/crypto";
import { scannedSize } from "@whitespace/crypto/image-header";
import {
  type Crop,
  complete,
  cropFor,
  type DecodedType,
  decodable,
  matches,
  nearestAspect,
  type OtherFormat,
  PICK_MAX_BYTES,
  PUBLISH_SHORT_SIDE,
  PUBLISH_TYPE,
  sniff,
} from "./plan";

/**
 * What the app reads of a file: a `Blob` on the web, and the same calls over
 * a file or memory on a phone, whose `Blob` takes no bytes.
 */
export type FileBytes = Pick<Blob, "size" | "arrayBuffer"> & {
  slice(start: number, end: number): Pick<Blob, "arrayBuffer">;
  /** Deletes the picker's own copy of the file, where it made one. */
  release?(): void;
};

/** Bytes in memory as a file. */
export function inMemory(bytes: Uint8Array): FileBytes {
  return {
    size: bytes.length,
    arrayBuffer: async () => new Uint8Array(bytes).buffer,
    slice: (start, end) => inMemory(bytes.slice(start, end)),
  };
}

/** A file the person picked, as the platform's picker hands it over. */
export type PickedPhoto = { readonly name: string; readonly blob: FileBytes };

/**
 * A copy the platform's encoder wrote from decoded pixels: a JPEG of
 * `width` by `height`, with an address to draw it until `release`.
 */
export type EncodedPhoto = {
  readonly blob: FileBytes;
  readonly width: number;
  readonly height: number;
  readonly uri: string;
  readonly release: () => void;
};

/**
 * Decodes `source` as `mediaType`, turned by its orientation as viewers
 * turn it, asks `crop` for the part to keep from the size it decoded, and
 * writes that part as a new JPEG (`PUBLISH_TYPE`) of `outWidth` by
 * `outHeight`, with no metadata of the source. Resolves `null` when it cannot decode or
 * encode. The web build's is in `webPhotos.ts`, the phones' in
 * `nativePhotos.ts`.
 */
export type PhotoEncoder = (
  source: Uint8Array<ArrayBuffer>,
  mediaType: DecodedType,
  crop: (width: number, height: number) => Crop,
) => Promise<EncodedPhoto | null>;

/** A copy ready to publish, as an image block describes its original. */
export type PreparedPhoto = {
  /** The content id of `blob`'s bytes, hex, from the client core. */
  readonly contentId: string;
  readonly size: number;
  readonly mediaType: typeof PUBLISH_TYPE | "image/avif";
  readonly width: number;
  readonly height: number;
  readonly aspect: AspectRatioCode;
  /** The bytes `publishPost` asks for by content id: the encoder's, never the picked file's. */
  readonly blob: FileBytes;
  readonly uri: string;
  readonly release: () => void;
};

/** Why a picked file does not become a photo of the post. */
export type PhotoRefusal =
  /** Its first bytes are no image format the app knows. */
  | { readonly kind: "not_image" }
  /** An image format the hub does not scan, which the composer does not decode either. */
  | { readonly kind: "format"; readonly format: OtherFormat }
  /** More than `PICK_MAX_BYTES`. */
  | { readonly kind: "too_large" }
  /** A header that states more pixels than the hub's limit. */
  | { readonly kind: "too_many_pixels" }
  /** A copy whose shorter side would be under `PUBLISH_SHORT_SIDE`. */
  | { readonly kind: "too_small" }
  /** A header that does not parse, a file that is cut off, or one the platform could not decode or encode. */
  | { readonly kind: "undecodable" };

export type PhotoPrep =
  | { readonly ok: true; readonly photo: PreparedPhoto }
  | { readonly ok: false; readonly refusal: PhotoRefusal };

export type PhotoTools = {
  readonly encode: PhotoEncoder;
  /** The content id of bytes, hex: `contentIdText` of the client core. */
  readonly contentId: (bytes: Uint8Array) => string;
  /** What `encode` writes, a JPEG if it is not set. */
  readonly writes?: "image/avif";
};

/** Enough of the start of a file to tell its format, an SVG's opening tag included. */
const HEAD_BYTES = 1024;

/**
 * The copy of `source` in the frame `aspect`, or in the frame nearest to
 * the photo's own shape when `aspect` is null, cropped around the centre, its
 * longer side at most `longSide` pixels.
 */
export async function preparePhoto(
  source: FileBytes,
  aspect: AspectRatioCode | null,
  tools: PhotoTools,
  longSide?: number,
): Promise<PhotoPrep> {
  const head = new Uint8Array(await source.slice(0, HEAD_BYTES).arrayBuffer());
  const kind = sniff(head);
  switch (kind.kind) {
    case "unknown":
      return { ok: false, refusal: { kind: "not_image" } };
    case "other":
      if (kind.format !== "AVIF")
        return { ok: false, refusal: { kind: "format", format: kind.format } };
      break;
    case "decodable":
      break;
  }
  const mediaType = kind.kind === "other" ? "image/avif" : kind.mediaType;
  if (source.size > PICK_MAX_BYTES) return { ok: false, refusal: { kind: "too_large" } };
  const bytes = new Uint8Array(await source.arrayBuffer());
  const stated = scannedSize(bytes, mediaType);
  if (stated === null) {
    // An AVIF of the last draft is in the form that the hub takes, and another one is not ours to read.
    const isOther = mediaType === "image/avif";
    return {
      ok: false,
      refusal: isOther ? { kind: "format", format: "AVIF" } : { kind: "undecodable" },
    };
  }
  if (!decodable(stated.width, stated.height)) {
    return { ok: false, refusal: { kind: "too_many_pixels" } };
  }
  if (!complete(bytes, mediaType)) return { ok: false, refusal: { kind: "undecodable" } };
  const asked: { plan?: { readonly aspect: AspectRatioCode; readonly crop: Crop } } = {};
  const encoded = await tools.encode(bytes, mediaType, (width, height) => {
    const frame = aspect ?? nearestAspect(width, height);
    const crop = cropFor(width, height, frame, longSide);
    asked.plan = { aspect: frame, crop };
    return crop;
  });
  if (encoded === null) return { ok: false, refusal: { kind: "undecodable" } };
  // The encoder must have asked for the crop and written exactly it, or
  // the block would state a frame the pixels do not have.
  const plan = asked.plan;
  if (
    plan === undefined ||
    encoded.width !== plan.crop.outWidth ||
    encoded.height !== plan.crop.outHeight ||
    !matches(encoded.width, encoded.height, plan.aspect)
  ) {
    encoded.release();
    return { ok: false, refusal: { kind: "undecodable" } };
  }
  if (Math.min(encoded.width, encoded.height) < PUBLISH_SHORT_SIDE) {
    encoded.release();
    return { ok: false, refusal: { kind: "too_small" } };
  }
  const written = new Uint8Array(await encoded.blob.arrayBuffer());
  const writes = tools.writes ?? PUBLISH_TYPE;
  if (!isCopy(written, writes, encoded)) {
    encoded.release();
    return { ok: false, refusal: { kind: "undecodable" } };
  }
  return {
    ok: true,
    photo: {
      contentId: tools.contentId(written),
      size: written.length,
      mediaType: writes,
      width: encoded.width,
      height: encoded.height,
      aspect: plan.aspect,
      blob: encoded.blob,
      uri: encoded.uri,
      release: encoded.release,
    },
  };
}

/** Whether `bytes` are of the type the encoder was to write, and an AVIF also of the size. */
function isCopy(
  bytes: Uint8Array,
  type: PreparedPhoto["mediaType"],
  { width, height }: EncodedPhoto,
): boolean {
  if (type === "image/avif") {
    const size = scannedSize(bytes, type);
    return size?.width === width && size.height === height;
  }
  const kind = sniff(bytes);
  return kind.kind === "decodable" && kind.mediaType === type;
}
