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
 * seconds for the website.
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

/** The size of a request body, where it is bytes. */
function bodySize(body: RequestInit["body"]): number {
  if (body instanceof Blob) return body.size;
  if (body instanceof Uint8Array || body instanceof ArrayBuffer) return body.byteLength;
  return 0;
}

/** The time limit of one request: longer for the publication of a post, the check of a website, an upload and the account export. */
export function timeoutOf(input: string, init: RequestInit): number {
  const path = input.split(/[?#]/, 1)[0] ?? "";
  const method = init.method?.toUpperCase();
  if (method === "PUT" && /\/posts\/[^/]+$/.test(path)) return PUBLISH_TIMEOUT_MS;
  if (method === "POST" && /\/website\/check$/.test(path)) return PUBLISH_TIMEOUT_MS;
  if (method === "POST" && /\/v1\/uploads$/.test(path)) return uploadTimeout(bodySize(init.body));
  if (method === "POST" && /\/identity\/accounts\/[^/]+\/export$/.test(path)) {
    return EXPORT_TIMEOUT_MS;
  }
  return REQUEST_TIMEOUT_MS;
}

/**
 * Wraps `fetch` so that every request ends after its time limit: `limit`,
 * or what `limit` answers for the request, with a `TimeoutError`. The API
 * client then reports a network error that was not aborted, which the screens
 * show as "Whitespace did not answer". A signal the caller passes still works
 * and ends the request with its `AbortError`.
 *
 * The global `fetch` is looked up at each call, as the API client does, so a
 * test can replace it.
 */
export function timedFetch(
  limit: number | ((input: string, init: RequestInit) => number) = timeoutOf,
  base?: FetchFunction,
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
      const send = base ?? ((i, n) => globalThis.fetch(i, n));
      return await send(input, { ...init, signal: controller.signal });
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
 * Wraps `fetch` so that a browser keeps no copy of an answer: its cache
 * would tell the next person on the computer whose page somebody read. Not
 * on iOS and Android, where `fetch` turns the option into a `_=<time>` query
 * parameter, which the hub refuses, and the device is one person's.
 */
export function uncached(base: FetchFunction): FetchFunction {
  if (Platform.OS !== "web") return base;
  return (input, init) => base(input, { ...init, cache: "no-store" });
}

/**
 * A request that the cache on the way to the hub must not answer from its
 * copy. A browser revalidates with `cache: "no-cache"` and sends
 * `Cache-Control: max-age=0` by itself, which needs no preflight. React
 * Native's fetch turns that option into a `_=<time>` query parameter, which
 * the hub refuses, so iOS and Android send `Cache-Control: no-cache`, which
 * their HTTP caches honour, and no `cache` option.
 */
export function pastCache(init: RequestInit): RequestInit {
  if (Platform.OS === "web") return { ...init, cache: "no-cache" };
  const headers = new Headers(init.headers);
  headers.set("Cache-Control", "no-cache");
  return { ...init, headers };
}
