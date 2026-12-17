// Reading the images of a verified post: what the signed manifest says of
// each, the hub's display hints joined as the hub's word, where to fetch
// the bytes, and a download that hands out bytes only once their size and
// content id match (storage HTTP binding section 8.6).

import type { ApiClient, components } from "@whitespace/api-client";
import { fromBase64, fromHex } from "./bytes.ts";
import type { PostBlock, VerifiedPost, ViewerState, WhitespaceCrypto } from "./core.ts";
import { CryptoError } from "./errors.ts";
import { isSafeAddress, providerRequest } from "./publish.ts";

type DisplayHints = components["schemas"]["DisplayHints"];

/**
 * The hub's display hints for one image (posts protocol section 10.4). The
 * creator did not sign them and no viewer can check them before the bytes
 * arrive: use them for a placeholder only, never for what the post says or
 * shows, and drop them once the decoded image disagrees (`hintsFit`).
 */
export interface HubHints {
  readonly width: number;
  readonly height: number;
  readonly blurhash: string;
  /** `#rrggbb`. */
  readonly dominantColour: string;
  /** Mean relative luminance in thousandths: 0 black, 1000 white. */
  readonly luminance: number;
}

/** One image block of a verified post, with what a viewer needs to show it. */
export interface VerifiedImage {
  /** The index of the block in the post. */
  readonly block: number;
  /** The content id of the original, 66 lowercase hex digits. */
  readonly original: string;
  /** From the signed manifest: the exact size in bytes. */
  readonly size: number;
  /** From the signed manifest: the MIME type, or null for one this version does not know. */
  readonly mediaType: string | null;
  /** From the signed manifest: the provider ids to fetch from, in order. */
  readonly locations: readonly string[];
  /** From the signed post: the alt text, or null. */
  readonly altText: string | null;
  /** From the signed post: the aspect ratio code the image is shown in (posts section 10.5). */
  readonly aspectRatio: number;
  /** The hub's word, not the creator's: null if the hub sent none or sent them malformed. */
  readonly hub: HubHints | null;
}

/** Hints whose members have the form the API states, or null. */
function checkedHints(hints: DisplayHints | undefined): HubHints | null {
  if (hints === undefined) return null;
  const dimension = (value: unknown) =>
    typeof value === "number" && Number.isInteger(value) && value > 0 && value <= 0xffffffff;
  const valid =
    dimension(hints.width) &&
    dimension(hints.height) &&
    typeof hints.blurhash === "string" &&
    /^[0-9A-Za-z#$%*+,\-.:;=?@[\]^_{|}~]{6,128}$/.test(hints.blurhash) &&
    typeof hints.dominant_colour === "string" &&
    /^#[0-9a-f]{6}$/.test(hints.dominant_colour) &&
    typeof hints.luminance === "number" &&
    Number.isInteger(hints.luminance) &&
    hints.luminance >= 0 &&
    hints.luminance <= 1000;
  if (!valid) return null;
  return Object.freeze({
    width: hints.width,
    height: hints.height,
    blurhash: hints.blurhash,
    dominantColour: hints.dominant_colour,
    luminance: hints.luminance,
  });
}

/**
 * The image blocks of `post`, each with the hints of `hints` (the
 * `display_hints` of its `PostView`) that name its original.
 */
export function imagesOf(
  post: VerifiedPost,
  hints: readonly DisplayHints[] = [],
): readonly VerifiedImage[] {
  return Object.freeze(
    post.blocks.flatMap((block: PostBlock, index) => {
      if (
        block.kind !== "image" ||
        block.imageOriginal === null ||
        block.imageSize === null ||
        block.aspectRatio === null
      ) {
        return [];
      }
      const original = block.imageOriginal;
      return [
        Object.freeze({
          block: index,
          original,
          size: block.imageSize,
          mediaType: block.imageMediaType,
          locations: block.imageLocations,
          altText: block.altText,
          aspectRatio: block.aspectRatio,
          hub: checkedHints(hints.find((hint) => hint.original === original)),
        }),
      ];
    }),
  );
}

/**
 * Whether the hub's hints agree with the image as decoded from verified
 * bytes. If not, the app drops them: the hub was wrong, and the image and
 * the signed aspect ratio are what count.
 */
export function hintsFit(hints: HubHints, width: number, height: number): boolean {
  return hints.width === width && hints.height === height;
}

/** Where a provider's addresses come from: a provider id, hex, to base URLs. */
export type ProviderAddresses = (providerId: string) => Promise<readonly string[]>;

/**
 * Addresses from the hub's key directory: `GET /directory/providers/{id}`,
 * verified with the hub directory key `viewer` holds (directory protocol
 * section 11.5). An entry that does not verify gives no address. Each
 * provider is asked once per returned function.
 */
export function directoryAddresses(client: ApiClient, viewer: ViewerState): ProviderAddresses {
  const known = new Map<string, Promise<readonly string[]>>();
  return (providerId) => {
    let found = known.get(providerId);
    if (found === undefined) {
      found = (async () => {
        const answer = await client.get("/directory/providers/{provider_id}", {
          path: { provider_id: providerId },
        });
        if (!answer.ok) {
          known.delete(providerId);
          return [];
        }
        try {
          return viewer.verifyProviderEntry(fromHex(providerId), fromBase64(answer.data.entry));
        } catch (error: unknown) {
          if (error instanceof CryptoError || error instanceof TypeError) return [];
          throw error;
        }
      })();
      known.set(providerId, found);
    }
    return found;
  };
}

/** What happened at one address. */
export interface DownloadAttempt {
  readonly address: string;
  readonly outcome: /** The address is not `https:` and not loopback, so nothing was sent. */
    | "unsafe_address"
    /** No answer, a redirect or a broken connection. */
    | "network"
    /** An answer other than 200, such as 404 for an object not served. */
    | "status"
    /** Other bytes than the signed size: more stops the download at once. */
    | "size_mismatch"
    /** The bytes do not hash to the content id. */
    | "hash_mismatch";
  /** The HTTP status, for `status`. */
  readonly status: number | null;
}

export type DownloadResult =
  /** The bytes, checked against size and content id. */
  | { readonly ok: true; readonly bytes: Uint8Array; readonly mediaType: string | null }
  /** No location served the object, or the signal aborted the download. */
  | {
      readonly ok: false;
      readonly aborted: boolean;
      readonly attempts: readonly DownloadAttempt[];
    };

export interface DownloadOptions {
  readonly crypto: WhitespaceCrypto;
  readonly image: Pick<VerifiedImage, "original" | "size" | "mediaType" | "locations">;
  readonly addresses: ProviderAddresses;
  /** Defaults to `globalThis.fetch`. */
  readonly fetch?: (input: string, init: RequestInit) => Promise<Response>;
  readonly signal?: AbortSignal;
}

/**
 * Downloads the original of `image`, trying each location the signed
 * manifest names, and each address of it, in order. The request carries
 * no account, signature, cookie, referrer or header of its own: only
 * `GET`, the path and what the platform adds. Bytes come out only after
 * the whole object checked out; a wrong, short or long answer hands out
 * nothing and the next address is tried.
 */
export async function downloadImage(options: DownloadOptions): Promise<DownloadResult> {
  const { crypto, image, signal } = options;
  const fetchImpl = options.fetch ?? ((input, init) => globalThis.fetch(input, init));
  const attempts: DownloadAttempt[] = [];
  const aborted = () => signal?.aborted === true;
  const end = (): DownloadResult => ({
    ok: false,
    aborted: aborted(),
    attempts: Object.freeze(attempts),
  });
  for (const provider of image.locations) {
    if (aborted()) return end();
    let addresses: readonly string[];
    try {
      addresses = await options.addresses(provider);
    } catch {
      addresses = [];
    }
    for (const address of addresses) {
      if (aborted()) return end();
      if (!isSafeAddress(address)) {
        attempts.push({ address, outcome: "unsafe_address", status: null });
        continue;
      }
      const attempt = await fetchChecked(
        crypto,
        fetchImpl,
        `${address}/v1/objects/${image.original}`,
        image.size,
        image.original,
        signal,
      );
      if (attempt.ok) return { ok: true, bytes: attempt.bytes, mediaType: image.mediaType };
      attempts.push({ address, outcome: attempt.outcome, status: attempt.status });
    }
  }
  return end();
}

type Fetched =
  | { readonly ok: true; readonly bytes: Uint8Array }
  | {
      readonly ok: false;
      readonly outcome: DownloadAttempt["outcome"];
      readonly status: number | null;
    };

async function fetchChecked(
  crypto: WhitespaceCrypto,
  fetchImpl: (input: string, init: RequestInit) => Promise<Response>,
  url: string,
  size: number,
  original: string,
  signal: AbortSignal | undefined,
): Promise<Fetched> {
  let response: Response;
  try {
    response = await fetchImpl(url, {
      ...providerRequest,
      method: "GET",
      ...(signal !== undefined && { signal }),
    });
  } catch {
    return { ok: false, outcome: "network", status: null };
  }
  if (response.status !== 200) {
    await response.body?.cancel().catch(() => undefined);
    return { ok: false, outcome: "status", status: response.status };
  }
  const check = crypto.objectCheck(fromHex(original), size);
  try {
    const chunks: Uint8Array[] = [];
    const reader = response.body?.getReader();
    if (reader === undefined) {
      // A platform without response streams reads the body at once.
      const whole = new Uint8Array(await response.arrayBuffer());
      check.update(whole);
      chunks.push(whole);
    } else {
      for (;;) {
        const { done, value } = await reader.read();
        if (done) break;
        try {
          check.update(value);
        } catch (error: unknown) {
          await reader.cancel().catch(() => undefined);
          throw error;
        }
        chunks.push(value);
      }
    }
    check.finish();
    const bytes = new Uint8Array(size);
    let at = 0;
    for (const chunk of chunks) {
      bytes.set(chunk, at);
      at += chunk.length;
    }
    return { ok: true, bytes };
  } catch (error: unknown) {
    if (error instanceof CryptoError) {
      const outcome = error.code === "hash_mismatch" ? "hash_mismatch" : "size_mismatch";
      return { ok: false, outcome, status: 200 };
    }
    return { ok: false, outcome: "network", status: 200 };
  } finally {
    check.dispose();
  }
}
