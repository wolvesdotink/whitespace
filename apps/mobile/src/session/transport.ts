import type { FetchFunction } from "@whitespace/api-client";

/** How long one request to the hub may take before the app gives up on it. */
export const REQUEST_TIMEOUT_MS = 20_000;

/**
 * How long the publication of a post, `PUT /posts/{post_id}`, may take. It
 * must stay above the hub's limit for one request, `WS_API_REQUEST_TIMEOUT_SECS`
 * (30 seconds by default): a hub with that limit, counted from when the
 * request reaches it, has then answered before the app takes the answer for
 * lost, and stores the post later only if it was already committing it. So the
 * check that "Edit the post" makes cannot read 404 while the hub still works
 * on the post.
 */
export const PUBLISH_TIMEOUT_MS = 35_000;

/** The time limit of one request: longer for the publication of a post. */
export function timeoutOf(input: string, init: RequestInit): number {
  const path = input.split(/[?#]/, 1)[0] ?? "";
  const publication = init.method?.toUpperCase() === "PUT" && /\/posts\/[^/]+$/.test(path);
  return publication ? PUBLISH_TIMEOUT_MS : REQUEST_TIMEOUT_MS;
}

/**
 * Wraps `fetch` so that every request ends after its time limit: `limit`,
 * or what `limit` answers for the request. The API client then reports a
 * network error, which the screens show as "Whitespace did not answer". A
 * signal the caller passes still works.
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
    const timer = setTimeout(() => controller.abort(), ms);
    const outer = init.signal;
    const forward = () => controller.abort();
    if (outer?.aborted) controller.abort();
    outer?.addEventListener("abort", forward);
    try {
      const send = base ?? ((i, n) => globalThis.fetch(i, n));
      return await send(input, { ...init, signal: controller.signal });
    } finally {
      clearTimeout(timer);
      outer?.removeEventListener("abort", forward);
    }
  };
}
