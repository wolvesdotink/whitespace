// Reading the images of a verified post: what the signed manifest says of
// each, the hub's display hints joined as the hub's word, where to fetch
// the bytes, and a download that hands out bytes only once their size and
// content id match (storage HTTP binding section 8.6).

import type { ApiClient, components } from "@whitespace/api-client";
import { fromBase64, fromHex } from "./bytes.ts";
import type {
  PostBlock,
  VerifiedPost,
  VerifiedStory,
  ViewerState,
  WhitespaceCrypto,
} from "./core.ts";
import { CryptoError } from "./errors.ts";
import { isSafeAddress, providerRequest } from "./publish.ts";
import { refusal } from "./refusal.ts";

export type DisplayHints = components["schemas"]["DisplayHints"];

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
export function checkedHints(hints: DisplayHints | undefined): HubHints | null {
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

/** The image of `story` as a post's image block, or `null` for a text card. */
export function storyImageOf({ content }: VerifiedStory): VerifiedImage | null {
  if (content.kind !== "image") return null;
  return Object.freeze({
    block: 0,
    original: content.imageOriginal,
    size: content.imageSize,
    mediaType: content.imageMediaType,
    locations: content.imageLocations,
    altText: content.altText,
    aspectRatio: content.aspectRatio,
    hub: null,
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
    post.blocks.flatMap((block, index) => {
      if (block.kind !== "image" || block.aspectRatio === null) return [];
      const image = pictureOf(block, hints);
      if (image === null) return [];
      return [Object.freeze({ block: index, ...image, aspectRatio: block.aspectRatio })];
    }),
  );
}

/**
 * The picture of `block` with its hints: an image, a video's poster or a
 * recording's cover. `null` for a block without one.
 */
export function pictureOf(
  block: PostBlock,
  hints: readonly DisplayHints[] = [],
): Omit<VerifiedImage, "block" | "aspectRatio"> | null {
  const { imageOriginal: original, imageSize: size } = block;
  if (original === null || size === null) return null;
  return {
    original,
    size,
    mediaType: block.imageMediaType,
    locations: block.imageLocations,
    altText: block.altText,
    hub: checkedHints(hints.find((hint) => hint.original === original)),
  };
}

/**
 * Whether the hub's hints agree with the image as decoded from verified
 * bytes. If not, the app drops them: the hub was wrong, and the image and
 * the signed aspect ratio are what count.
 */
export function hintsFit(hints: HubHints, width: number, height: number): boolean {
  return hints.width === width && hints.height === height;
}

/**
 * Where a provider's addresses come from: a provider id, hex, to base
 * URLs, or `unverified` when the provider's directory entry did not verify.
 * `signal` says when the caller no longer waits.
 */
export type ProviderAddresses = (
  providerId: string,
  signal?: AbortSignal,
) => Promise<readonly string[] | "unverified">;

/**
 * How a provider did while a download had leave to ask it: `answered` with
 * the bytes or with a status that says it serves none, `failed` with no
 * answer, a wrong or slow one, or a status that says it cannot now, or
 * `stopped`, when the caller ended the download first.
 */
export type ProviderHeard = "answered" | "failed" | "stopped";

/**
 * Leave to ask a provider. `downloadImage` calls it with the provider id
 * and the addresses of its verified entry before its first request to any
 * of them, and waits. It resolves with the function that gives the leave
 * back, which the download calls once, as soon as it moves on to the next
 * location or ends, or with `null` when the provider may not be asked: the
 * download then sends nothing there and goes on to the next location. A
 * gate should resolve at once with a function that does nothing when
 * `signal` aborts while it waits; a leave granted after the download
 * stopped waiting is given back at once all the same.
 */
export type ProviderGate = (
  providerId: string,
  addresses: readonly string[],
  signal?: AbortSignal,
) => Promise<((heard: ProviderHeard) => void) | null>;

/** `wait`, or `null` as soon as `signal` aborts, whichever comes first. */
function unlessAborted<T>(wait: Promise<T>, signal: AbortSignal | undefined): Promise<T | null> {
  if (signal === undefined) return wait;
  if (signal.aborted) return Promise.resolve(null);
  return new Promise<T | null>((resolve, reject) => {
    const onAbort = () => resolve(null);
    signal.addEventListener("abort", onAbort, { once: true });
    wait.then(
      (value) => {
        signal.removeEventListener("abort", onAbort);
        resolve(value);
      },
      (error: unknown) => {
        signal.removeEventListener("abort", onAbort);
        reject(error);
      },
    );
  });
}

/** One lookup of a provider's entry, and how many callers wait for it. */
interface Lookup {
  /** The verified addresses, `unverified`, or null if the lookup failed. */
  readonly found: Promise<readonly string[] | "unverified" | null>;
  readonly stop: AbortController;
  waiting: number;
  settled: boolean;
}

/**
 * Addresses from the hub's key directory: `GET /directory/providers/{id}`,
 * verified with the hub directory key `viewer` holds (directory protocol
 * section 11.5). An entry that does not verify gives `unverified`. Each
 * provider is asked once per returned function, and its answer kept. A
 * caller whose signal aborts gets no address at once; the lookup goes on
 * for the other callers, and once none waits it is stopped and dropped, as
 * a failed one is, so the next caller asks again.
 */
export function directoryAddresses(client: ApiClient, viewer: ViewerState): ProviderAddresses {
  const known = new Map<string, Lookup>();
  const drop = (providerId: string, lookup: Lookup) => {
    if (known.get(providerId) === lookup) known.delete(providerId);
  };
  const ask = async (
    providerId: string,
    signal: AbortSignal,
  ): Promise<readonly string[] | "unverified" | null> => {
    const answer = await client.get("/directory/providers/{provider_id}", {
      path: { provider_id: providerId },
      signal,
    });
    if (!answer.ok) return null;
    try {
      return viewer.verifyProviderEntry(fromHex(providerId), fromBase64(answer.data.entry));
    } catch (error: unknown) {
      if (error instanceof CryptoError || error instanceof TypeError) return "unverified";
      throw error;
    }
  };
  const start = (providerId: string): Lookup => {
    const stop = new AbortController();
    const lookup: Lookup = {
      found: ask(providerId, stop.signal),
      stop,
      waiting: 0,
      settled: false,
    };
    known.set(providerId, lookup);
    // Before any caller's wait resumes, so that it sees the lookup settled.
    lookup.found.then(
      (found) => {
        lookup.settled = true;
        if (found === null) drop(providerId, lookup);
      },
      () => {
        lookup.settled = true;
        drop(providerId, lookup);
      },
    );
    return lookup;
  };
  return async (providerId, signal) => {
    const lookup = known.get(providerId) ?? start(providerId);
    lookup.waiting += 1;
    try {
      return (await unlessAborted(lookup.found, signal)) ?? [];
    } finally {
      lookup.waiting -= 1;
      if (lookup.waiting === 0 && !lookup.settled) {
        drop(providerId, lookup);
        lookup.stop.abort();
      }
    }
  };
}

/**
 * The time limits of one download attempt.
 *
 * - `idleMs`: the longest wait for the status and headers, and then for
 *   each next part of the body. A provider that sends nothing for this
 *   long is left.
 * - `bytesPerSecond`: the slowest rate the body may come at on average.
 *   The whole attempt, headers included, ends `idleMs` plus the object's
 *   size at this rate after it began. 8 KiB/s is 64 kbit/s: eight
 *   downloads at once on a link of 1 Mbit/s get about 15.6 KiB/s each,
 *   twice that. A photo of 4 MiB gets 30 + 512 seconds, the largest image
 *   the hub accepts (64 MiB) 30 + 8192 seconds, so a provider that sends a
 *   byte every 29 seconds holds one attempt at most that long.
 */
export const downloadLimits = Object.freeze({ idleMs: 30_000, bytesPerSecond: 8 * 1024 });

/** The timers a download uses: the platform's by default, fakes in tests. */
export interface Timers {
  /** Calls `callback` after `ms` milliseconds, unless the returned function is called first. */
  after(ms: number, callback: () => void): () => void;
}

const platformTimers: Timers = {
  after: (ms, callback) => {
    const handle = globalThis.setTimeout(callback, ms);
    return () => globalThis.clearTimeout(handle);
  },
};

/** What happened at one address. */
export interface DownloadAttempt {
  /** The base URL tried, or the provider id for `unverified_entry`. */
  readonly address: string;
  readonly outcome: /** The provider's directory entry did not verify, so it has no address. */
    | "unverified_entry"
    /** The address is not `https:` and not loopback, so nothing was sent. */
    | "unsafe_address"
    /** No answer, a redirect or a broken connection. */
    | "network"
    /** Nothing for `downloadLimits.idleMs`, or the body came too slowly on average. */
    | "timeout"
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
  /**
   * No bytes. `reason`:
   *
   * - `not_served`: no address of any location served the object; the
   *   attempts say why. A provider the gate refused has no attempt.
   * - `too_large`: the signed size is above what the hub accepts for an
   *   image (`WhitespaceCrypto.hubImageMaxBytes`), so no honest post names
   *   it. Nothing was fetched.
   * - `aborted`: the signal aborted the download.
   * - `unsupported_platform`: this platform's `fetch` gives no readable
   *   response body, so the size could not be held to the signed one while
   *   reading. Nothing was read past the headers, unless the `fetch` read
   *   the whole body before it resolved, as React Native's own does.
   */
  | {
      readonly ok: false;
      readonly reason: "not_served" | "too_large" | "aborted" | "unsupported_platform";
      readonly attempts: readonly DownloadAttempt[];
    };

export interface DownloadOptions {
  readonly crypto: WhitespaceCrypto;
  readonly image: Pick<VerifiedImage, "original" | "size" | "mediaType" | "locations">;
  readonly addresses: ProviderAddresses;
  /**
   * Defaults to `globalThis.fetch`. It must stream the body: Expo's
   * runtime installs such a `fetch` as the global one. React Native's own
   * `fetch` (`EXPO_PUBLIC_USE_RN_FETCH`) reads the whole body before it
   * resolves, so the size cannot be held to the signed one: do not use it.
   */
  readonly fetch?: (input: string, init: RequestInit) => Promise<Response>;
  readonly signal?: AbortSignal;
  /**
   * Waited for before each provider is asked, so the caller can bound how
   * many downloads one provider holds at once, and refuse a provider.
   * Without one, a provider is asked as soon as its addresses are known.
   */
  readonly gate?: ProviderGate;
  /**
   * Asks the provider to count the load for no account (storage binding,
   * section 8.1), where its uploader must not learn of it.
   */
  readonly unattributed?: boolean;
  /** Defaults to the platform's timers. */
  readonly timers?: Timers;
}

/**
 * Whether the browser leaves the page. Its scripts run on for a moment and
 * see their requests fail, which says nothing about a provider: a request to
 * the next one would only tell a stranger's computer of the reader.
 */
let isLeft = false;
globalThis.addEventListener?.("pagehide", () => {
  isLeft = true;
});
// A page that the way back shows again goes on.
globalThis.addEventListener?.("pageshow", () => {
  isLeft = false;
});

/**
 * Downloads the original of `image`, trying each location the signed
 * manifest names, and each address of it, in order. The request carries
 * no account, signature, cookie, referrer or header of its own: only
 * `GET`, the path and what the platform adds. Bytes come out only after
 * the whole object checked out; a wrong, short, long or slow answer hands
 * out nothing and the next address is tried. Each attempt has the time
 * limits of `downloadLimits`, and reads into one buffer of the signed
 * size. A size above what the hub accepts for an image is refused with
 * `too_large` before anything is fetched. On a platform without response
 * streams it fetches nothing and answers `unsupported_platform`. The
 * caller's `signal` ends it at once with `aborted`, whatever it waits for:
 * a provider's addresses, an answer or a part of the body. Nothing is asked
 * any more once the browser leaves the page.
 */
export async function downloadImage(options: DownloadOptions): Promise<DownloadResult> {
  const { crypto, image, signal } = options;
  const fetchImpl = options.fetch ?? ((input, init) => globalThis.fetch(input, init));
  const timers = options.timers ?? platformTimers;
  const path = `/v1/objects/${image.original}${options.unattributed ? "?attribution=none" : ""}`;
  const attempts: DownloadAttempt[] = [];
  const aborted = () => signal?.aborted === true;
  const end = (reason?: "unsupported_platform" | "too_large"): DownloadResult => ({
    ok: false,
    reason: reason ?? (aborted() ? "aborted" : "not_served"),
    attempts: Object.freeze(attempts),
  });
  // A hostile account can sign any size up to the protocol's 4 GiB: hold
  // it to what the hub publishes, so one buffer of that size is the most
  // a download holds.
  if (image.size > crypto.hubImageMaxBytes) return end("too_large");
  if (typeof globalThis.ReadableStream !== "function") return end("unsupported_platform");
  for (const provider of image.locations) {
    if (aborted()) return end();
    let addresses: readonly string[] | "unverified" | null;
    try {
      // The lookup may hang: the caller's abort ends the wait at once.
      addresses = await unlessAborted(options.addresses(provider, signal), signal);
    } catch {
      addresses = [];
    }
    if (addresses === null) return end();
    if (addresses === "unverified") {
      attempts.push({ address: provider, outcome: "unverified_entry", status: null });
      continue;
    }
    // The leave to ask this provider, taken before its first request.
    let giveBack: ((heard: ProviderHeard) => void) | null = null;
    let heard: ProviderHeard = "stopped";
    try {
      for (const address of addresses) {
        if (aborted()) return end();
        if (!isSafeAddress(address)) {
          attempts.push({ address, outcome: "unsafe_address", status: null });
          continue;
        }
        if (giveBack === null && options.gate !== undefined) {
          const leave = options.gate(provider, addresses, signal);
          giveBack = await unlessAborted(leave, signal);
          if (giveBack === null) {
            if (!aborted()) break;
            // Granted after the download stopped waiting: given back at once.
            leave.then(
              (late) => late?.("stopped"),
              () => undefined,
            );
            return end();
          }
          // Granted after an abort the wait did not see: nothing is asked.
          if (aborted()) return end();
        }
        if (isLeft) return end();
        const attempt = await fetchChecked(
          crypto,
          fetchImpl,
          timers,
          `${address}${path}`,
          image.size,
          image.original,
          signal,
        );
        if (attempt.ok) {
          heard = "answered";
          return { ok: true, bytes: attempt.bytes, mediaType: image.mediaType };
        }
        if (attempt.outcome === "unsupported_platform") return end("unsupported_platform");
        heard = aborted() ? "stopped" : refusal(attempt) ? "answered" : "failed";
        attempts.push({ address, outcome: attempt.outcome, status: attempt.status });
      }
    } finally {
      giveBack?.(heard);
    }
  }
  return end();
}

type Fetched =
  | { readonly ok: true; readonly bytes: Uint8Array }
  | {
      readonly ok: false;
      readonly outcome: DownloadAttempt["outcome"] | "unsupported_platform";
      readonly status: number | null;
    };

/** Thrown into the waits of an attempt when one of its time limits passed. */
class TimedOut {}

/** Thrown into the waits of an attempt when the caller's signal aborted. */
class Aborted {}

async function fetchChecked(
  crypto: WhitespaceCrypto,
  fetchImpl: (input: string, init: RequestInit) => Promise<Response>,
  timers: Timers,
  url: string,
  size: number,
  original: string,
  signal: AbortSignal | undefined,
): Promise<Fetched> {
  // The attempt's own signal: the caller's abort, or a time limit, ends
  // the request, and ends every wait of the attempt at once, whether or
  // not the platform's body ends with the request.
  const controller = new AbortController();
  let end: (reason: TimedOut | Aborted) => void = () => undefined;
  const ended = new Promise<never>((_, reject) => {
    end = reject;
  });
  // Nothing may stay unhandled when no wait is racing it.
  ended.catch(() => undefined);
  const stop = () => {
    end(new TimedOut());
    controller.abort();
  };
  const forward = () => {
    end(new Aborted());
    controller.abort();
  };
  signal?.addEventListener("abort", forward);
  const cancelWhole = timers.after(
    downloadLimits.idleMs + Math.ceil((size * 1000) / downloadLimits.bytesPerSecond),
    stop,
  );
  let cancelIdle = timers.after(downloadLimits.idleMs, stop);
  // Something arrived: the wait for the next part starts again.
  const arrived = () => {
    cancelIdle();
    cancelIdle = timers.after(downloadLimits.idleMs, stop);
  };
  const timed = <T>(wait: Promise<T>): Promise<T> => Promise.race([wait, ended]);
  const check = crypto.objectCheck(fromHex(original), size);
  let reader: ReadableStreamDefaultReader<Uint8Array> | undefined;
  try {
    if (signal?.aborted === true) forward();
    const response = await timed(
      fetchImpl(url, { ...providerRequest, method: "GET", signal: controller.signal }),
    );
    arrived();
    if (response.status !== 200) {
      await response.body?.cancel().catch(() => undefined);
      return { ok: false, outcome: "status", status: response.status };
    }
    reader = response.body?.getReader();
    // Without a stream the body can only be read whole, whatever its size.
    if (reader === undefined) return { ok: false, outcome: "unsupported_platform", status: 200 };
    // The one buffer: `update` refuses a part past the signed size before
    // it is copied in.
    const bytes = new Uint8Array(size);
    let at = 0;
    for (;;) {
      const { done, value } = await timed(reader.read());
      if (done) break;
      arrived();
      check.update(value);
      bytes.set(value, at);
      at += value.length;
    }
    check.finish();
    return { ok: true, bytes };
  } catch (error: unknown) {
    await reader?.cancel().catch(() => undefined);
    if (error instanceof TimedOut) return { ok: false, outcome: "timeout", status: null };
    if (error instanceof CryptoError) {
      const outcome = error.code === "hash_mismatch" ? "hash_mismatch" : "size_mismatch";
      return { ok: false, outcome, status: 200 };
    }
    return { ok: false, outcome: "network", status: reader === undefined ? null : 200 };
  } finally {
    cancelIdle();
    cancelWhole();
    signal?.removeEventListener("abort", forward);
    check.dispose();
  }
}
