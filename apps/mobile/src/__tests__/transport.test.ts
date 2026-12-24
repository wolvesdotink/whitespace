// The time limit on every hub request, and what the person reads when it
// runs out. Fake timers stand in for the 20 seconds, and for the 35 that a
// publication gets.

import { createApiClient, type FetchFunction } from "@whitespace/api-client";
import { MESSAGES } from "@whitespace/i18n";
import { Platform } from "react-native";
import { messageOf, problemOf } from "../session/problems";
import {
  EXPORT_TIMEOUT_MS,
  PUBLISH_TIMEOUT_MS,
  platformFetch,
  REQUEST_TIMEOUT_MS,
  timedFetch,
  uploadTimeout,
} from "../session/transport";

/** A fetch that never answers, and rejects as browsers do when its signal aborts. */
function hanging() {
  const signals: AbortSignal[] = [];
  const fetch: FetchFunction = (_input, init) =>
    new Promise((_resolve, reject) => {
      const signal = init.signal;
      if (signal === undefined || signal === null) return;
      signals.push(signal);
      const abort = () => reject(new DOMException("The operation was aborted.", "AbortError"));
      if (signal.aborted) abort();
      else signal.addEventListener("abort", abort);
    });
  return { fetch, signals };
}

beforeEach(() => {
  jest.useFakeTimers();
});

afterEach(() => {
  jest.useRealTimers();
});

describe("timedFetch", () => {
  it("ends a request after 20 seconds and not before", async () => {
    const { fetch, signals } = hanging();
    const outcome = timedFetch(REQUEST_TIMEOUT_MS, fetch)("https://hub.example/x", {}).catch(
      (error: unknown) => error,
    );
    await jest.advanceTimersByTimeAsync(REQUEST_TIMEOUT_MS - 1);
    expect(signals[0]?.aborted).toBe(false);
    await jest.advanceTimersByTimeAsync(1);
    expect(signals[0]?.aborted).toBe(true);
    expect(await outcome).toMatchObject({ name: "TimeoutError" });
  });

  it.each([
    ["GET", "https://hub.example/posts/abc", REQUEST_TIMEOUT_MS],
    ["DELETE", "https://hub.example/posts/abc", REQUEST_TIMEOUT_MS],
    ["PUT", "https://hub.example/profiles/me", REQUEST_TIMEOUT_MS],
    ["PUT", "https://hub.example/posts/abc", PUBLISH_TIMEOUT_MS],
    ["POST", "https://hub.example/organisations/abc/website/check", PUBLISH_TIMEOUT_MS],
    ["POST", "https://hub.example/media/nodes", PUBLISH_TIMEOUT_MS],
    ["GET", "https://hub.example/media/relay/abc/v1/objects/def", PUBLISH_TIMEOUT_MS],
    ["POST", "https://provider.example/v1/uploads", uploadTimeout(0)],
    ["POST", `https://hub.example/identity/accounts/${"a".repeat(32)}/export`, EXPORT_TIMEOUT_MS],
    [
      "POST",
      `https://hub.example/identity/accounts/${"a".repeat(32)}/deletion`,
      REQUEST_TIMEOUT_MS,
    ],
  ])("gives %s %s its own limit by default", async (method, url, limit) => {
    const { fetch, signals } = hanging();
    const outcome = timedFetch(undefined, fetch)(url, { method }).catch((error: unknown) => error);
    await jest.advanceTimersByTimeAsync(limit - 1);
    expect(signals[0]?.aborted).toBe(false);
    await jest.advanceTimersByTimeAsync(1);
    expect(signals[0]?.aborted).toBe(true);
    expect(await outcome).toMatchObject({ name: "TimeoutError" });
  });

  it("gives an upload 30 seconds and one more second for each 8 KiB of its body", async () => {
    expect(uploadTimeout(0)).toBe(30_000);
    expect(uploadTimeout(8192)).toBe(31_000);
    expect(uploadTimeout(8193)).toBe(31_001);
    // A gigabyte: no longer than an upload grant lasts.
    expect(uploadTimeout(2 ** 30)).toBe(4_230_000);
    // A copy of the longest side, about 2 MB, still has over four minutes.
    expect(uploadTimeout(2_000_000)).toBeGreaterThan(4 * 60_000);
    const { fetch, signals } = hanging();
    const body = new Uint8Array(81_920);
    const outcome = timedFetch(undefined, fetch)("https://provider.example/v1/uploads", {
      method: "POST",
      body,
    }).catch((error: unknown) => error);
    await jest.advanceTimersByTimeAsync(40_000 - 1);
    expect(signals[0]?.aborted).toBe(false);
    await jest.advanceTimersByTimeAsync(1);
    expect(signals[0]?.aborted).toBe(true);
    expect(await outcome).toMatchObject({ name: "TimeoutError" });
  });

  it("ends a request when the caller's own signal aborts", async () => {
    const { fetch, signals } = hanging();
    const caller = new AbortController();
    const outcome = timedFetch(REQUEST_TIMEOUT_MS, fetch)("https://hub.example/x", {
      signal: caller.signal,
    }).catch((error: unknown) => error);
    caller.abort();
    expect(await outcome).toMatchObject({ name: "AbortError" });
    expect(signals[0]?.aborted).toBe(true);
  });

  it("starts aborted when the caller's signal already is", async () => {
    const { fetch, signals } = hanging();
    const caller = new AbortController();
    caller.abort();
    const outcome = timedFetch(REQUEST_TIMEOUT_MS, fetch)("https://hub.example/x", {
      signal: caller.signal,
    }).catch((error: unknown) => error);
    expect(signals[0]?.aborted).toBe(true);
    expect(await outcome).toMatchObject({ name: "AbortError" });
  });

  it("leaves no timer behind after an answer", async () => {
    const answer = new Response("{}", { status: 200 });
    await timedFetch(REQUEST_TIMEOUT_MS, async () => answer)("https://hub.example/x", {});
    expect(jest.getTimerCount()).toBe(0);
  });

  it("ends in the sentence that Whitespace did not answer, through the API client", async () => {
    const { fetch } = hanging();
    const hub = createApiClient({
      baseUrl: "https://hub.example",
      fetch: timedFetch(REQUEST_TIMEOUT_MS, fetch),
    });
    const reading = hub.get("/posts/by-account/{account}", {
      path: { account: "a".repeat(32) },
      query: {},
    });
    await jest.advanceTimersByTimeAsync(REQUEST_TIMEOUT_MS);
    const answer = await reading;
    if (answer.ok) throw new Error("expected a failure");
    // Not aborted: `publishPost` reads an aborted call as one the person stopped.
    expect(answer.error).toMatchObject({ kind: "network", aborted: false });
    const problem = problemOf(answer.error);
    expect(problem).toEqual({ kind: "unreachable" });
    expect(MESSAGES.en[messageOf(problem).id]).toBe(
      "Whitespace did not answer. Check your connection and try again.",
    );
  });
});

it.each([
  ["reload", "no-cache"],
  ["no-cache", "no-cache"],
  ["no-store", "no-store"],
] as const)(
  "asks past a copy with `cache: %s` in the header a phone's cache follows, and in a browser by the option alone",
  async (cache, header) => {
    const seen: RequestInit[] = [];
    const fetch = jest.spyOn(globalThis, "fetch").mockImplementation(async (_input, init) => {
      seen.push(init ?? {});
      return new Response("{}");
    });
    const headers = { Accept: "application/json" };
    await platformFetch("https://hub.example/x", { headers, cache });
    await platformFetch("https://hub.example/x", { headers });
    const platform = jest.replaceProperty(Platform, "OS", "web");
    await platformFetch("https://hub.example/x", { headers, cache });
    platform.restore();
    fetch.mockRestore();
    expect(seen.map((init) => init.cache)).toEqual([undefined, undefined, cache]);
    expect(seen.map((init) => new Headers(init.headers).get("cache-control"))).toEqual([
      header,
      null,
      null,
    ]);
  },
);

it("reports a call the caller's signal stopped as aborted, through the API client", async () => {
  const { fetch } = hanging();
  const hub = createApiClient({
    baseUrl: "https://hub.example",
    fetch: timedFetch(REQUEST_TIMEOUT_MS, fetch),
  });
  const caller = new AbortController();
  const reading = hub.get("/posts/by-account/{account}", {
    path: { account: "a".repeat(32) },
    query: {},
    signal: caller.signal,
  });
  caller.abort();
  const answer = await reading;
  if (answer.ok) throw new Error("expected a failure");
  expect(answer.error).toMatchObject({ kind: "network", aborted: true });
});
