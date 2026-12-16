import type { FetchFunction } from "@whitespace/api-client";

/** How long one request to the hub may take before the app gives up on it. */
export const REQUEST_TIMEOUT_MS = 20_000;

/**
 * Wraps `fetch` so that every request ends after `ms`. The API client then
 * reports a network error, which the screens show as "Whitespace did not
 * answer". A signal the caller passes still works.
 *
 * The global `fetch` is looked up at each call, as the API client does, so a
 * test can replace it.
 */
export function timedFetch(ms: number = REQUEST_TIMEOUT_MS, base?: FetchFunction): FetchFunction {
  return async (input, init) => {
    const controller = new AbortController();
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
