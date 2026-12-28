import type { FetchFunction } from "@whitespace/api-client";
import { Platform } from "react-native";

/** How long one request to the hub may take before the app gives up on it. */
export const REQUEST_TIMEOUT_MS = 20_000;

/**
 * How long the publication of a post, `PUT /posts/{post_id}`, may take. It
 * must stay above the hub's limit for one request, `WS_API_REQUEST_TIMEOUT_SECS`
 * (30 seconds by default): a hub with that limit, counted from when the
 * request reaches it, has then answered before the app takes the answer for
 * lost, and stores the post later only if it was already committing it. So the
 * check that "Edit the post" makes cannot read 404 while the hub still works
 * on the post. The check of an organisation's website, `POST
 * /organisations/{id}/website/check`, gets the same: the hub waits up to 21
 * seconds for the website. So does `POST /media/nodes`: the hub checks the
 * computer for up to 20 seconds before it answers. So does a photo through
 * the hub's relay, `GET /media/relay…`: the hub waits up to 20 seconds for it.
 */
export const PUBLISH_TIMEOUT_MS = 35_000;

/**
 * How long the account export, `POST /identity/accounts/{account}/export`,
 * may take, its answer included. The hub's deadline covers 15 minutes from
 * when it accepted the request, waiting for a database connection and
 * writing the bundle included, and bytes it queued before the deadline can
 * still arrive after it (identity module README, "Deadline and ending").
 * The minute on top is room for those bytes, not a measured number.
 */
export const EXPORT_TIMEOUT_MS = 16 * 60_000;

/**
 * How long an upload to a provider, `POST {base}/v1/uploads`,
 * may take: 30 seconds, and the body's size at 8 KiB/s on top, the rule the
 * client's downloads follow (`downloadLimits` in `packages/crypto`). 8 KiB/s
 * is 64 kbit/s, so a copy of 1.5 MB gets about 3.6 minutes. The upload
 * finds out after a lost answer whether the provider holds the object, so
 * a limit that ends a slow upload costs only the time it ran. A video gets
 * no longer than a provider receives it: until 5 minutes after its upload
 * grant, which lasts 65 minutes at most, ended.
 */
export function uploadTimeout(bytes: number): number {
  return 30_000 + Math.min(Math.ceil((bytes / (8 * 1024)) * 1000), 4_200_000);
}

/**
 * How long one part of a video or a file of sound may take. A line that
 * carries nothing any more, as after a change from Wi-Fi to mobile data, can
 * look alive for much longer. A part cut off here costs nothing: what arrived
 * of it stays, and the upload goes on from there.
 */
export const PART_TIMEOUT_MS = 120_000;

/** The size of a request body, where it is bytes. */
function bodySize(body: RequestInit["body"]): number {
  if (body instanceof Blob) return body.size;
  if (body instanceof Uint8Array || body instanceof ArrayBuffer) return body.byteLength;
  return 0;
}

/** The time limit of one request: longer for the publication of a post, the check of a website or of a person's own computer, a photo through the relay, an upload, a part of one and the account export. */
export function timeoutOf(input: string, init: RequestInit): number {
  const path = input.split(/[?#]/, 1)[0] ?? "";
  const method = init.method?.toUpperCase();
  if (method === "PUT" && /\/posts\/[^/]+$/.test(path)) return PUBLISH_TIMEOUT_MS;
  if (method === "POST" && /\/(website\/check|media\/nodes)$/.test(path)) return PUBLISH_TIMEOUT_MS;
  if (method === "GET" && /\/media\/relay(-for-members)?\//.test(path)) return PUBLISH_TIMEOUT_MS;
  if (method === "POST" && /\/v1\/uploads$/.test(path)) {
    const part = new Headers(init.headers).has("Whitespace-Upload-Offset");
    return part ? PART_TIMEOUT_MS : uploadTimeout(bodySize(init.body));
  }
  if (method === "POST" && /\/identity\/accounts\/[^/]+\/export$/.test(path)) {
    return EXPORT_TIMEOUT_MS;
  }
  return REQUEST_TIMEOUT_MS;
}

/**
 * The platform's `fetch`, for every request of the app: with it a `cache`
 * option holds on the phones too. A browser follows the option by itself,
 * and the header would cost it a preflight. The fetch of the phones ignores
 * it (Expo's) or turns it into a `_=<time>` query parameter that the hub
 * refuses (React Native's), so there the header that their HTTP caches
 * follow takes its place.
 *
 * The global `fetch` is looked up at each call, as the API client does, so a
 * test can replace it.
 */
export const platformFetch: FetchFunction = (input, { cache, ...init }) => {
  if (cache === undefined) return globalThis.fetch(input, init);
  if (Platform.OS === "web") return globalThis.fetch(input, { ...init, cache });
  const headers = new Headers(init.headers);
  headers.set("Cache-Control", cache === "no-store" ? "no-store" : "no-cache");
  return globalThis.fetch(input, { ...init, headers });
};

/**
 * Wraps `fetch` so that every request ends after its time limit: `limit`,
 * or what `limit` answers for the request, with a `TimeoutError`. The API
 * client then reports a network error that was not aborted, which the screens
 * show as "Whitespace did not answer". A signal the caller passes still works
 * and ends the request with its `AbortError`.
 */
export function timedFetch(
  limit: number | ((input: string, init: RequestInit) => number) = timeoutOf,
  base: FetchFunction = platformFetch,
): FetchFunction {
  return async (input, init) => {
    const controller = new AbortController();
    const ms = typeof limit === "number" ? limit : limit(input, init);
    let late = false;
    const timer = setTimeout(() => {
      late = true;
      controller.abort();
    }, ms);
    const outer = init.signal;
    const forward = () => controller.abort();
    if (outer?.aborted) controller.abort();
    outer?.addEventListener("abort", forward);
    try {
      return await base(input, { ...init, signal: controller.signal });
    } catch (error) {
      // A request that ran out of time rejects as a `TimeoutError`, not an
      // `AbortError`: the API client then reports it as not aborted, and
      // `publishPost` waits for its next run instead of ending as stopped.
      if (late && outer?.aborted !== true) {
        throw new DOMException("The hub did not answer in time.", "TimeoutError");
      }
      throw error;
    } finally {
      clearTimeout(timer);
      outer?.removeEventListener("abort", forward);
    }
  };
}

/**
 * Wraps `fetch` so that no copy of an answer stays: a cache would tell the
 * next person at the device whose page somebody read.
 */
export function uncached(base: FetchFunction): FetchFunction {
  return (input, init) => base(input, { ...init, cache: "no-store" });
}
