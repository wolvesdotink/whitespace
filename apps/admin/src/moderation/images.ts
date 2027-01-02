// The images of a reported post or story, as pure functions: what one press of
// "Show" ends in, from the download through the header check to the
// decoder, and which images the hub delisted. Nothing here fetches before
// the case screen calls `openImage`, which it does only on that press. And
// what plays of a video or a sound, once the moderator presses play.

import {
  type DerivedObject,
  type DownloadResult,
  type PostRead,
  type ProviderAddresses,
  readPlayback,
  type VerifiedImage,
} from "@whitespace/crypto";
import { type LoadObject, type RecordingRead, recordingRead } from "@whitespace/crypto/feed";
import { headerSize, withinScanLimit } from "@whitespace/crypto/image-header";
import type { DecodedImage, ImageDecoder } from "@whitespace/crypto/web-decoder";
import type { Decision, MessagesShown, StoryShown } from "./words";

/** Why an image is not shown. */
export type ImageFailure =
  /** No provider answered with the bytes: no answer, a time limit, a status other than 404. */
  | "unreachable"
  /** A provider sent other bytes than the author signed. */
  | "altered"
  /** The signed size or the header's pixel count is above what the hub accepts. */
  | "too_large"
  /**
   * Every provider that answered said 404: the object is lost or its storage
   * unconfirmed. For the photo of a message: the hub does not hold it or cannot open it.
   */
  | "missing"
  /** No provider has an address the app may use. */
  | "unlisted"
  /** The image is kept on another origin, which the page's policy does not let it reach. */
  | "elsewhere"
  /** A type the hub does not scan, or bytes that matched but do not decode as it. */
  | "unshowable"
  /** A type the hub scans that this browser is too old to draw, which is AVIF. Nothing is fetched. */
  | "old_browser"
  /** The hub holds neither the image of a case nor a preview of it. */
  | "no_preview"
  /** The hub keeps the picture of a page no more: it was replaced, or went with the page. */
  | "no_picture"
  /** The hub delisted the image: it is neither fetched nor shown. */
  | "delisted";

/** What the frame of one image shows. */
export type Frame =
  | { readonly kind: "covered" }
  | { readonly kind: "loading" }
  | {
      readonly kind: "shown";
      readonly image: DecodedImage;
      /** Set when it is the hub's preview, which nothing the author signed names. */
      readonly preview?: true;
      /** Set when a list of known pictures knows it: it shows grey and blurred until a press of its own. */
      readonly known?: boolean;
    }
  | { readonly kind: "failed"; readonly failure: ImageFailure };

/** Whether another try may show the image. */
export function canRetry(failure: ImageFailure): boolean {
  return failure === "unreachable";
}

/** An image, a video's poster or a recording's cover: what it takes to open it. */
export type OpenedImage = Omit<VerifiedImage, "block" | "aspectRatio" | "altText" | "hub">;

export type OpenDeps = {
  /** `downloadImage` of `@whitespace/crypto`, with the addresses it is to use. */
  readonly download: (
    image: OpenedImage,
    addresses: ProviderAddresses,
    signal: AbortSignal,
  ) => Promise<DownloadResult>;
  /** The provider addresses from the hub's directory (`directoryAddresses`). */
  readonly addresses: ProviderAddresses;
  /** The only origin the page may connect to: the hub's. */
  readonly origin: string;
  readonly decode: ImageDecoder;
  /** The MIME types the hub scans (`hubImageTypes`). */
  readonly types: readonly string[];
  /**
   * The hub's WebP preview of an image of the case, or `null` if it keeps
   * none; rejects without an answer. Absent for an image no case names.
   */
  readonly preview?: (original: string, signal: AbortSignal) => Promise<Uint8Array | null>;
  /** The originals of the case that a list of known pictures knows. */
  readonly known?: ReadonlySet<string>;
};

/**
 * Fetches, checks and decodes `image`, or says why not; `null` when
 * `signal` stopped it, with nothing held. Only addresses on `origin` are
 * asked, since the page's policy refuses every other. The decoder sees
 * only bytes whose size and content id match the manifest, whose header
 * states the signed type, and whose pixel count the hub's scan accepts. For an
 * image that the hub does not hold it shows the hub's preview, if `deps` can
 * ask for one: the author may have put the image on a computer they chose,
 * which would learn of the moderator if this app asked it.
 */
export async function openImage(
  deps: OpenDeps,
  image: OpenedImage,
  signal: AbortSignal,
): Promise<Frame | null> {
  const { mediaType } = image;
  if (mediaType === null || !deps.types.includes(mediaType)) return failed("unshowable");
  if ((await deps.decode.draws?.(mediaType)) === false) return failed("old_browser");
  const known = deps.known?.has(image.original) === true;
  let elsewhere = false;
  const addresses: ProviderAddresses = async (provider, lookup) => {
    const found = await deps.addresses(provider, lookup);
    if (found === "unverified") return found;
    const here = found.filter((address) => originOf(address) === deps.origin);
    if (here.length < found.length) elsewhere = true;
    return here;
  };
  const result = await deps.download(image, addresses, signal);
  if (!result.ok) {
    switch (result.reason) {
      case "aborted":
        return null;
      case "too_large":
        return failed("too_large");
      case "unsupported_platform":
        return failed("unshowable");
      case "not_served": {
        const failure = failureOf(result.attempts, elsewhere);
        if (failure !== "missing" || deps.preview === undefined) return failed(failure);
        let preview: Uint8Array | null;
        try {
          preview = await deps.preview(image.original, signal);
        } catch {
          return signal.aborted ? null : failed("unreachable");
        }
        if (preview === null) return failed("no_preview");
        const frame = await decodedFrame(deps, preview, "image/webp", known, signal);
        return frame?.kind === "shown" ? { ...frame, preview: true } : frame;
      }
    }
  }
  return decodedFrame(deps, result.bytes, mediaType, known, signal);
}

/**
 * The picture of a reported page, from the hub's answer to `read`, and whether
 * a list of known pictures knows it. Nobody signed it: that it is the page's is
 * the hub's word, as with the page's name.
 */
export async function openPicture(
  read: (signal: AbortSignal) => Promise<Response>,
  decode: ImageDecoder,
  known: boolean,
  signal: AbortSignal,
): Promise<Frame | null> {
  let bytes: Uint8Array;
  try {
    const answer = await read(signal);
    if (!answer.ok) return failed("no_picture");
    bytes = new Uint8Array(await answer.arrayBuffer());
  } catch {
    return signal.aborted ? null : failed("unreachable");
  }
  return decodedFrame({ decode }, bytes, "image/jpeg", known, signal);
}

/**
 * Loads the photo of a reported message with `load`, the hub's staff read,
 * checks it as `openImage` does and decodes it, or says why not; `null` when
 * `signal` stopped it. The hub opened the bytes and checked them against the
 * message. No scan has seen them, and its sender chose `mediaType`. Nothing is
 * loaded that this browser is too old to draw.
 */
export async function openPhoto(
  decode: ImageDecoder,
  load: (signal: AbortSignal) => Promise<Response>,
  mediaType: string,
  signal: AbortSignal,
): Promise<Frame | null> {
  if ((await decode.draws?.(mediaType)) === false) return failed("old_browser");
  let bytes: Uint8Array;
  try {
    const answer = await load(signal);
    if (!answer.ok) return failed(answer.status === 404 ? "missing" : "unreachable");
    bytes = new Uint8Array(await answer.arrayBuffer());
  } catch {
    return signal.aborted ? null : failed("unreachable");
  }
  return decodedFrame({ decode }, bytes, mediaType, false, signal);
}

/**
 * Decodes `bytes` if their header states `mediaType` and a pixel count the
 * hub's scan accepts.
 */
async function decodedFrame(
  deps: Pick<OpenDeps, "decode">,
  bytes: Uint8Array,
  mediaType: string,
  known: boolean,
  signal: AbortSignal,
): Promise<Frame | null> {
  const size = headerSize(bytes, mediaType);
  if (size === null) return failed("unshowable");
  if (!withinScanLimit(size)) return failed("too_large");
  const decoded = await deps.decode(bytes, mediaType);
  if (decoded === null) return failed("unshowable");
  if (signal.aborted) {
    decoded.release();
    return null;
  }
  return { kind: "shown", image: decoded, ...(known && { known }) };
}

/**
 * What plays of a reported video or sound, of whose pieces and playlists
 * `objects` tells: the version its author signed. The smaller ones another
 * program made, so they may show something else. Of a video on a computer its
 * author chose the hub keeps one of these alone, which then plays, `smaller`.
 */
export async function readReported(
  objects: readonly DerivedObject[],
  load: LoadObject,
  signal: AbortSignal,
): Promise<{ readonly read: RecordingRead; readonly smaller: boolean }> {
  // Both tries read the list of all versions first.
  const loaded = new Map<string, ReturnType<LoadObject>>();
  const one = (object: DerivedObject) => {
    const answer = loaded.get(object.contentId) ?? load(object, signal);
    loaded.set(object.contentId, answer);
    return answer;
  };
  const own = recordingRead(await readPlayback(objects, one, "original"), load);
  if (own.kind !== "failed" || own.failure !== "missing") return { read: own, smaller: false };
  const read = recordingRead(await readPlayback(objects, one), load);
  return { read, smaller: read.kind === "ready" };
}

function originOf(address: string): string | null {
  try {
    return new URL(address).origin;
  } catch {
    return null;
  }
}

function failed(failure: ImageFailure): Frame {
  return { kind: "failed", failure };
}

type Attempts = Extract<DownloadResult, { ok: false }>["attempts"];

/**
 * Why no provider served the image. One that could not be reached may
 * answer later, so it wins; then other bytes; then an address on another
 * origin, where the image may be; then a 404, which a provider answers for
 * a lost, unconfirmed or delisted object alike. No attempt at all means no
 * provider's addresses could be read, which another try may change.
 */
function failureOf(attempts: Attempts, elsewhere: boolean): ImageFailure {
  const outcomes = attempts.map(({ outcome, status }) =>
    outcome === "status" && status === 404 ? "missing" : outcome,
  );
  if (outcomes.some((o) => o === "network" || o === "timeout" || o === "status")) {
    return "unreachable";
  }
  if (outcomes.some((o) => o === "hash_mismatch" || o === "size_mismatch")) return "altered";
  if (elsewhere) return "elsewhere";
  if (outcomes.includes("missing")) return "missing";
  return attempts.length === 0 ? "unreachable" : "unlisted";
}

/**
 * The originals of a post or a story the hub delisted: those its answer
 * names, and every original once a decision of this case delisted its
 * media, since the case screen does not read it again. Of messages, the ids
 * of those whose photos the warning delisted.
 */
export function delistedOf(
  read: PostRead | StoryShown | MessagesShown | null,
  decision: Decision | null,
): ReadonlySet<string> {
  if (read?.kind === "messages") {
    const places = decision?.delist_media === true ? (decision.messages ?? []) : [];
    return new Set(places.flatMap((place) => read.messages[place]?.message_id ?? []));
  }
  if (read?.kind !== "verified" && read?.kind !== "story") return new Set();
  if (decision?.delist_media !== true || !decision.withheld) return new Set(read.delisted);
  const shown = read.kind === "story" ? [read.story.content] : read.post.blocks;
  const originals = shown.flatMap((part) => [
    "imageOriginal" in part ? part.imageOriginal : null,
    "recordingOriginal" in part ? part.recordingOriginal : null,
  ]);
  return new Set(originals.filter((original) => original !== null));
}
