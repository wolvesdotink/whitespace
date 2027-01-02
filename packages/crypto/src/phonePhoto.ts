// A photo as AVIF on a phone, from the pixels that the app also makes the JPEG
// of. crates/ws-native encodes it on threads of its own, one photo at a time;
// this side asks whether it is done, as phoneCopy.ts does for a clean copy.

// Installs the player that opens the native library, so it comes first.
import "@ubjs/react-native";
import { type ErrorCode, isErrorCode } from "./errors.ts";
import * as native from "./generated/native/index";

/** How often the encoder is asked whether it is done, in milliseconds. */
const LOOK = 100;

/** The pixels of a photo, at most 2160 on a side. */
export interface PhotoPixels {
  /** Red, green and blue of each pixel, row by row. */
  readonly pixels: Uint8Array;
  readonly width: number;
  readonly height: number;
  /** The ICC profile of the pixels, at most 64 KiB, or none for sRGB. */
  readonly profile?: Uint8Array;
}

export type PhotoResult =
  /** The file, as the hub takes it. */
  | { readonly kind: "encoded"; readonly file: Uint8Array }
  /**
   * No file, so the JPEG goes out. `media_type_not_supported` says that this
   * build has no encoder, which no build for a phone does; any other code is a
   * fault.
   */
  | { readonly kind: "failed"; readonly code: ErrorCode }
  /** The signal came first. What the encoder still makes is dropped. */
  | { readonly kind: "aborted" };

const failed = (error: unknown): PhotoResult => {
  const text = native.Failure.hasInner(error) ? String(error.inner) : "";
  return { kind: "failed", code: isErrorCode(text) ? text : "unexpected" };
};

/**
 * Encodes `photo` as AVIF. It never rejects: a photo always has its JPEG. The
 * encoder has its own copy of the pixels, and nothing here keeps them meanwhile.
 */
export function encodePhoto(
  { pixels, width, height, profile }: PhotoPixels,
  signal?: AbortSignal,
): Promise<PhotoResult> {
  if (signal?.aborted) return Promise.resolve({ kind: "aborted" });
  try {
    return taken(
      native.PhotoEncoding.start(pixels, width, height, profile ?? new Uint8Array()),
      signal,
    );
  } catch (error) {
    return Promise.resolve(failed(error));
  }
}

async function taken(
  encoding: native.PhotoEncodingLike,
  signal: AbortSignal | undefined,
): Promise<PhotoResult> {
  try {
    for (;;) {
      await new Promise((resolve) => setTimeout(resolve, LOOK));
      if (signal?.aborted) return { kind: "aborted" };
      const file = encoding.take();
      if (file !== undefined) return { kind: "encoded", file };
    }
  } catch (error) {
    return failed(error);
  } finally {
    // Stops it too, and frees what it holds without waiting for Hermes to collect
    // it. The threads of the encoder keep what they still need.
    encoding.uniffiDestroy();
  }
}
