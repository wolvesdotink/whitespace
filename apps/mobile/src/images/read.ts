// From a verified image block to something the screen can draw: the media
// type check, the download that hands out only bytes matching the signed
// manifest, the header check, and the platform's decoder. Every road ends in
// one `ImageRead`, so a screen never meets an error it has no words for.

import type { DownloadResult, HubHints, ProviderAddresses } from "@whitespace/crypto";
import { headerSize, withinScanLimit } from "./header";

/** One image of a verified post, as the app needs it to fetch and frame it. */
export type PostImage = {
  /** The content id of the original, from the signed manifest. */
  readonly original: string;
  /** Its exact size in bytes, from the signed manifest. */
  readonly size: number;
  /** Its MIME type, from the signed manifest, or null for one this version does not know. */
  readonly mediaType: string | null;
  /** The providers to fetch it from, in the manifest's order. */
  readonly locations: readonly string[];
  /** Width over height of the frame the creator signed (posts protocol section 8.4). */
  readonly ratio: number;
  /** The creator's alt text, empty when there is none. */
  readonly altText: string;
  /** The hub's display hints, its word and not the creator's, or null. */
  readonly hints: HubHints | null;
  /**
   * Where the providers are kept: the directory lookup of the viewer state
   * that verified the post, which holds the hub key certificates that
   * verify a provider entry.
   */
  readonly addresses: ProviderAddresses;
};

/**
 * An image ready to draw. `release` frees what holds it, such as an object
 * address on the web; the owner calls it once, when no screen shows it.
 */
export type DecodedImage = {
  readonly uri: string;
  /** The size as the platform shows it, after any orientation. */
  readonly width: number;
  readonly height: number;
  /**
   * The encoded bytes held for it, for the owner's budget. What the platform
   * holds decoded while it draws the image is its own and not counted.
   */
  readonly bytes: number;
  readonly release: () => void;
};

/**
 * Hands verified bytes of the stated type to the platform's decoder, or
 * resolves `null` when it cannot decode them. The web build's is in
 * `webDecoder.ts`. The native builds will need one that writes the bytes to
 * a file in the cache folder and deletes it on `release`.
 */
export type ImageDecoder = (bytes: Uint8Array, mediaType: string) => Promise<DecodedImage | null>;

/** Why an image is not shown. Only `unreachable` can change on another try. */
export type ImageFailure =
  /** No provider answered with the bytes: no answer, a time limit, a status. */
  | "unreachable"
  /** Every provider that answered sent other bytes than the creator signed. */
  | "altered"
  /** No provider has an address the app may use: a directory entry that does not verify, one in clear text, or no provider named at all. */
  | "unlisted"
  /** A media type the hub does not scan, or one this version does not know. */
  | "format"
  /** Bytes that matched but whose header or decoding failed. */
  | "undecodable"
  /** A signed size, or a header's pixel count, above what the hub accepts for an image. */
  | "too_large"
  /** This platform cannot download within the signed size, or has no decoder. */
  | "platform";

export type ImageRead =
  | {
      readonly kind: "shown";
      readonly image: DecodedImage;
      /** Whether the hub's hints agree with the decoded size; false without hints. */
      readonly hintsFit: boolean;
    }
  | { readonly kind: "failed"; readonly failure: ImageFailure }
  /** The caller's signal stopped it. Nothing is held. */
  | { readonly kind: "aborted" };

export type ReadImageDeps = {
  /** The client core's download (`downloadImage` of `@whitespace/crypto`). */
  readonly download: (image: PostImage, signal: AbortSignal) => Promise<DownloadResult>;
  readonly decode: ImageDecoder | undefined;
  /** The MIME types the hub scans (`hubImageTypes`). */
  readonly types: readonly string[];
  /**
   * The client core's `hintsFit`. It comes in here, from the core the
   * session loaded, so no screen imports the core's package: a static
   * import would put the client core in the bundle every start loads.
   */
  readonly hintsFit: (hints: HubHints, width: number, height: number) => boolean;
};

/** Whether another try may show the image. */
export function canRetry(failure: ImageFailure): boolean {
  return failure === "unreachable";
}

/**
 * Downloads and decodes `image`. Nothing is fetched for a type the hub does
 * not scan or a platform without a decoder. The decoder sees only bytes
 * whose size and content id match the manifest, whose own header states the
 * signed type, and whose pixel count the hub's scan accepts.
 */
export async function readImage(
  deps: ReadImageDeps,
  image: PostImage,
  signal: AbortSignal,
): Promise<ImageRead> {
  const { mediaType } = image;
  if (mediaType === null || !deps.types.includes(mediaType)) return failed("format");
  if (deps.decode === undefined) return failed("platform");
  // No provider to ask: no try can find where the image is kept.
  if (image.locations.length === 0) return failed("unlisted");
  const result = await deps.download(image, signal);
  if (!result.ok) {
    switch (result.reason) {
      case "aborted":
        return { kind: "aborted" };
      case "too_large":
        return failed("too_large");
      case "unsupported_platform":
        return failed("platform");
      case "not_served":
        return failed(failureOf(result.attempts));
    }
  }
  const size = headerSize(result.bytes, mediaType);
  if (size === null) return failed("undecodable");
  if (!withinScanLimit(size)) return failed("too_large");
  const decoded = await deps.decode(result.bytes, mediaType);
  if (decoded === null) return failed("undecodable");
  if (signal.aborted) {
    decoded.release();
    return { kind: "aborted" };
  }
  const { hints } = image;
  return {
    kind: "shown",
    image: decoded,
    hintsFit: hints !== null && deps.hintsFit(hints, decoded.width, decoded.height),
  };
}

function failed(failure: ImageFailure): ImageRead {
  return { kind: "failed", failure };
}

type Attempts = Extract<DownloadResult, { ok: false }>["attempts"];

/**
 * What a download that no provider served says to a person. A provider
 * that could not be reached may answer later, so it wins; a provider that
 * sent other bytes says that the image was altered on its way; addresses
 * the app may not use say that nobody can tell where the image is kept.
 * No attempt at all, for an image that names a provider, means no
 * provider's addresses could be read, which another try may change.
 */
export function failureOf(attempts: Attempts): ImageFailure {
  if (attempts.length === 0) return "unreachable";
  let altered = false;
  for (const { outcome } of attempts) {
    switch (outcome) {
      case "network":
      case "timeout":
      case "status":
        return "unreachable";
      case "hash_mismatch":
      case "size_mismatch":
        altered = true;
        break;
      case "unverified_entry":
      case "unsafe_address":
        break;
    }
  }
  return altered ? "altered" : "unlisted";
}
