// From a verified image block to something the screen can draw: the media
// type check, the download that hands out only bytes matching the signed
// manifest, the header check, and the platform's decoder. Every road ends in
// one `ImageRead`, so a screen never meets an error it has no words for.

import type {
  DownloadOptions,
  DownloadResult,
  HubHints,
  ImageVersion,
  PhotoResult,
  ProviderAddresses,
} from "@whitespace/crypto";
import { headerSize, scannedSize, withinScanLimit } from "@whitespace/crypto/image-header";
import type { DecodedImage, ImageDecoder } from "@whitespace/crypto/web-decoder";
import { largestVersion } from "./versions";

/** One image of a verified post, as the app needs it to fetch and frame it. */
export type PostImage = {
  /** The account that signed it, 32 lowercase hex digits. */
  readonly account: string;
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
  /** Whether a decision took it off the platform for good. Nothing is fetched then. */
  readonly removed?: boolean;
  /** Smaller versions of it that this device can draw, which the hub made and signed, kept where the original is. */
  readonly versions?: readonly ImageVersion[];
  /** For a smaller version: the image it stands for, which is read if the version cannot be had. */
  readonly whole?: PostImage;
  /**
   * The verified post or story that shows it, by whose rules the hub's relay
   * gives it out. `inProject` is the hub's word that a project shows the post.
   * `null` for the photo of a private message: the relay gives none out, and
   * asking it would tell the hub which message somebody reads.
   */
  readonly shownBy: { readonly id: string; readonly inProject: boolean } | null;
  /**
   * How the photo of a private message comes: the bytes that its provider
   * holds are sealed. `original` names those then, and `size` the photo.
   */
  readonly open?: (options: Omit<DownloadOptions, "image" | "crypto">) => Promise<PhotoResult>;
};

/** Why an image is not shown. `canRetry` says which can change on another try by the person. */
export type ImageFailure =
  /** No provider answered with the bytes: no answer, a time limit, a status. */
  | "unreachable"
  /** A person's own computer failed so often that the image store leaves it alone for a while. */
  | "away"
  /** The hub's relay did not bring it from the person's own computer that keeps it. */
  | "not_relayed"
  /** The hub's relay has no such file for this reader: it was deleted or taken down, or the computer lost it. */
  | "missing"
  /** A decision took it off the platform for good. */
  | "removed"
  /** The hub's relay gives it only to people who are signed in. */
  | "signed_in_only"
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
  /** A type the hub scans that this browser is too old to draw, which is AVIF. Nothing is fetched. */
  | "old_browser"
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

export type { DecodedImage, ImageDecoder };

export type ReadImageDeps = {
  /** The client core's download (`downloadImage` of `@whitespace/crypto`). */
  readonly download: (
    image: PostImage,
    signal: AbortSignal,
  ) => Promise<DownloadResult | PhotoResult>;
  readonly decode: ImageDecoder | undefined;
  /** The MIME types every hub scans (`hubImageTypes`). */
  readonly types: readonly string[];
  /**
   * The client core's `hintsFit`. It comes in here, from the core the
   * session loaded, so no screen imports the core's package: a static
   * import would put the client core in the bundle every start loads.
   */
  readonly hintsFit: (hints: HubHints, width: number, height: number) => boolean;
};

/** The type that the hub writes smaller versions in, and scans where it is set up for it. */
const AVIF = "image/avif";

/** Whether another try may show the image. */
export function canRetry(failure: ImageFailure): boolean {
  return failure === "unreachable" || failure === "not_relayed";
}

/**
 * Downloads and decodes `image`. Nothing is fetched for a type the hub does
 * not scan or a platform without a decoder. The decoder sees only bytes
 * whose size and content id match the manifest, whose own header states the
 * signed type, and whose pixel count the hub's scan accepts. A smaller version
 * that fails says nothing about the photo, so the original is read in its place.
 * Where this browser cannot draw the original, its largest version stands in.
 */
export async function readImage(
  deps: ReadImageDeps,
  image: PostImage,
  signal: AbortSignal,
): Promise<ImageRead> {
  const read = await readFile(deps, image, signal);
  if (read.kind !== "failed") return read;
  const other = image.whole ?? (read.failure === "old_browser" ? largestVersion(image) : undefined);
  if (other === undefined) return read;
  const second = await readFile(deps, other, signal);
  // Another try may bring the version, and never an original this browser cannot draw.
  return second.kind === "failed" && second.failure === "old_browser" ? read : second;
}

async function readFile(
  deps: ReadImageDeps,
  image: PostImage,
  signal: AbortSignal,
): Promise<ImageRead> {
  if (image.removed) return failed("removed");
  const { mediaType } = image;
  // No hub has seen the photo of a private message.
  const types = image.open === undefined ? deps.types : deps.types.filter((type) => type !== AVIF);
  if (mediaType === null || !types.includes(mediaType)) return failed("format");
  if (deps.decode === undefined) return failed("platform");
  if ((await deps.decode.draws?.(mediaType)) === false) return failed("old_browser");
  // No provider to ask: no try can find where the image is kept.
  if (image.locations.length === 0 && image.open === undefined) return failed("unlisted");
  const result = await deps.download(image, signal);
  if (!result.ok) {
    switch (result.reason) {
      case "aborted":
        return { kind: "aborted" };
      case "damaged":
        return failed("undecodable");
      case "too_large":
        return failed("too_large");
      case "unsupported_platform":
        return failed("platform");
      case "not_served":
        return failed(failureOf(result.attempts));
    }
  }
  const stated = image.open === undefined ? scannedSize : headerSize;
  const size = stated(result.bytes, mediaType);
  if (size === null) return failed("undecodable");
  if (!withinScanLimit(size)) return failed("too_large");
  const decoded = await deps.decode(result.bytes, mediaType);
  if (decoded === null) return failed("undecodable");
  if (signal.aborted) {
    decoded.release();
    return { kind: "aborted" };
  }
  const { hints, whole } = image;
  const fits = whole === undefined ? deps.hintsFit : sameShape;
  return {
    kind: "shown",
    image: decoded,
    hintsFit: hints !== null && fits(hints, decoded.width, decoded.height),
  };
}

/** Whether a smaller version has the shape that `hints` state for the original, to a pixel. */
function sameShape(hints: HubHints, width: number, height: number): boolean {
  const off = Math.abs(width * hints.height - height * hints.width);
  return off <= Math.max(hints.width, hints.height);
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
