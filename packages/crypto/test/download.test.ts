// Downloading an image: bytes come out only after size and content id
// match, the request names nobody, and every failure moves on to the next
// address. And what a verified post says of its images.

import { createApiClient, type FetchFunction } from "@whitespace/api-client";
import { downloadLimits } from "../src/download.ts";
import {
  type Clock,
  directoryAddresses,
  downloadImage,
  hintsFit,
  imagesOf,
  loadCrypto,
  type ProviderGate,
  toBase64Url,
  type ViewerState,
  type WhitespaceCrypto,
} from "../src/index.ts";
import { loadFixture } from "./helpers.ts";

const f = loadFixture();
const fixed: Clock = () => f.now;

let crypto: WhitespaceCrypto;
beforeAll(async () => {
  crypto = await loadCrypto();
});

function ready(): ViewerState {
  const state = crypto.createViewerState(f.hubRootKey, fixed);
  for (const certificate of f.hubKeyCertificates) state.addHubKeyCertificate(certificate);
  state.pinRootKey(f.account, f.rootKeyStatement, []);
  return state;
}

const bytes = Uint8Array.from({ length: 1000 }, (_, i) => (i * 7) % 256);

function imageOf(data: Uint8Array = bytes) {
  return {
    original: crypto.contentIdText(data),
    size: data.length,
    mediaType: "image/jpeg",
    locations: ["aa".repeat(32), "bb".repeat(32)],
  };
}

interface Seen {
  url: string;
  init: RequestInit;
}

/** A provider per address prefix, each answering with `answer`. */
function providers(answers: Record<string, () => Response>): {
  fetch: FetchFunction;
  seen: Seen[];
} {
  const seen: Seen[] = [];
  const fetch: FetchFunction = async (url, init) => {
    seen.push({ url, init });
    for (const [prefix, answer] of Object.entries(answers)) {
      if (url.startsWith(prefix)) return answer();
    }
    throw new TypeError("no route");
  };
  return { fetch, seen };
}

const addresses = async (provider: string) =>
  provider === "aa".repeat(32)
    ? ["https://one.test", "https://two.test/base"]
    : ["https://three.test"];

test("the bytes come out once they check out, from a request that names nobody", async () => {
  const { fetch, seen } = providers({ "https://one.test": () => new Response(bytes) });
  const result = await downloadImage({ crypto, image: imageOf(), addresses, fetch });
  expect(result).toEqual({ ok: true, bytes, mediaType: "image/jpeg" });
  expect(seen).toHaveLength(1);
  const [{ url, init }] = seen as [Seen];
  expect(url).toBe(`https://one.test/v1/objects/${crypto.contentIdText(bytes)}`);
  expect(init.method).toBe("GET");
  expect(init.credentials).toBe("omit");
  expect(init.referrerPolicy).toBe("no-referrer");
  expect(init.redirect).toBe("error");
  expect(init.cache).toBe("no-store");
  expect(init.headers).toBeUndefined();
  expect(init.body).toBeUndefined();
});

test("wrong, short and missing bytes hand out nothing and the next address is tried", async () => {
  const changed = bytes.slice();
  changed[0] = (changed[0] ?? 0) ^ 1;
  const { fetch } = providers({
    "https://one.test": () => new Response(changed),
    "https://two.test": () => new Response(bytes.slice(1)),
    "https://three.test": () => new Response("not here", { status: 404 }),
  });
  const result = await downloadImage({ crypto, image: imageOf(), addresses, fetch });
  expect(result).toEqual({
    ok: false,
    reason: "not_served",
    attempts: [
      { address: "https://one.test", outcome: "hash_mismatch", status: 200 },
      { address: "https://two.test/base", outcome: "size_mismatch", status: 200 },
      { address: "https://three.test", outcome: "status", status: 404 },
    ],
  });
});

test("no other address is asked for what fails because the browser leaves the page", async () => {
  const page = new EventTarget();
  Object.assign(globalThis, { addEventListener: page.addEventListener.bind(page) });
  jest.resetModules();
  const { downloadImage: download } = await import("../src/download.ts");
  Reflect.deleteProperty(globalThis, "addEventListener");
  const { fetch, seen } = providers({
    "https://one.test": () => {
      page.dispatchEvent(new Event("pagehide"));
      throw new TypeError("Failed to fetch");
    },
    "https://two.test": () => new Response(bytes),
  });
  const image = imageOf();
  expect(await download({ crypto, image, addresses, fetch })).toMatchObject({ ok: false });
  expect(seen).toHaveLength(1);
  // The way back shows the same page again.
  page.dispatchEvent(new Event("pageshow"));
  const second = async () => ["https://two.test"];
  expect(await download({ crypto, image, addresses: second, fetch })).toMatchObject({ ok: true });
});

test("an answer longer than the signed size is cut off at once", async () => {
  let pulled = 0;
  const endless = () =>
    new Response(
      new ReadableStream<Uint8Array>({
        pull(controller) {
          pulled += 1;
          controller.enqueue(new Uint8Array(400));
        },
      }),
    );
  const { fetch } = providers({ "https://one.test": endless, "https://two.test": endless });
  const result = await downloadImage({
    crypto,
    image: { ...imageOf(), locations: ["aa".repeat(32)] },
    addresses,
    fetch,
  });
  expect(result).toMatchObject({
    ok: false,
    attempts: [{ outcome: "size_mismatch" }, { outcome: "size_mismatch" }],
  });
  // 1000 bytes take three pieces of 400; the third is past the size.
  expect(pulled).toBeLessThanOrEqual(10);
});

test("a provider whose directory entry does not verify gets no request and is named", async () => {
  const { fetch, seen } = providers({ "https://three.test": () => new Response(bytes) });
  const result = await downloadImage({
    crypto,
    image: imageOf(),
    addresses: async (provider) =>
      provider === "aa".repeat(32) ? "unverified" : ["https://three.test"],
    fetch,
  });
  expect(result).toEqual({ ok: true, bytes, mediaType: "image/jpeg" });
  expect(seen.map(({ url }) => new URL(url).host)).toEqual(["three.test"]);
  const alone = await downloadImage({
    crypto,
    image: { ...imageOf(), locations: ["aa".repeat(32)] },
    addresses: async () => "unverified",
    fetch,
  });
  expect(alone).toEqual({
    ok: false,
    reason: "not_served",
    attempts: [{ address: "aa".repeat(32), outcome: "unverified_entry", status: null }],
  });
});

test("an address in clear text gets no request", async () => {
  const { fetch, seen } = providers({ "http://": () => new Response(bytes) });
  const result = await downloadImage({
    crypto,
    image: { ...imageOf(), locations: ["aa".repeat(32)] },
    addresses: async () => ["http://media.test", "http://127.0.0.1:9000"],
    fetch,
  });
  expect(result).toEqual({ ok: true, bytes, mediaType: "image/jpeg" });
  expect(seen.map((s) => s.url.split("/v1/")[0])).toEqual(["http://127.0.0.1:9000"]);
});

test("a network failure, a failing directory and an abort", async () => {
  const { fetch } = providers({});
  const failing = await downloadImage({
    crypto,
    image: imageOf(),
    addresses: async (provider) => {
      if (provider === "bb".repeat(32)) throw new Error("directory down");
      return ["https://one.test"];
    },
    fetch,
  });
  expect(failing).toEqual({
    ok: false,
    reason: "not_served",
    attempts: [{ address: "https://one.test", outcome: "network", status: null }],
  });
  const controller = new AbortController();
  controller.abort();
  const aborted = await downloadImage({
    crypto,
    image: imageOf(),
    addresses,
    fetch,
    signal: controller.signal,
  });
  expect(aborted).toEqual({ ok: false, reason: "aborted", attempts: [] });
});

/** Timers on a clock of their own, which moves only when the test says so. */
class FakeTimers {
  readonly #pending = new Map<number, { callback: () => void; ms: number; due: number }>();
  #next = 0;
  #now = 0;
  readonly after = (ms: number, callback: () => void): (() => void) => {
    this.#next += 1;
    const id = this.#next;
    this.#pending.set(id, { callback, ms, due: this.#now + ms });
    return () => this.#pending.delete(id);
  };
  /** The delays of the timers that are set, in order. */
  delays(): number[] {
    return [...this.#pending.values()].map((t) => t.ms);
  }
  /** Fires the timers set with `ms`. */
  fire(ms: number): void {
    for (const [id, timer] of [...this.#pending]) {
      if (timer.ms !== ms) continue;
      this.#pending.delete(id);
      timer.callback();
    }
  }
  /** Moves the clock on by `ms` and fires every timer due by then. */
  advance(ms: number): void {
    this.#now += ms;
    for (const [id, timer] of [...this.#pending]) {
      if (timer.due > this.#now) continue;
      this.#pending.delete(id);
      timer.callback();
    }
  }
}

/** Lets every queued promise job run. */
const settle = () => new Promise<void>((resolve) => setImmediate(resolve));

/** What `promise` settled with once every queued job ran, or `"pending"`. */
function soon<T>(promise: Promise<T>): Promise<T | "pending"> {
  return Promise.race([promise, settle().then(() => "pending" as const)]);
}

test("the caller's abort ends a download whose provider lookup never answers", async () => {
  const controller = new AbortController();
  const result = downloadImage({
    crypto,
    image: imageOf(),
    addresses: () => new Promise<readonly string[]>(() => undefined),
    fetch: providers({}).fetch,
    signal: controller.signal,
  });
  await settle();
  controller.abort();
  expect(await soon(result)).toEqual({ ok: false, reason: "aborted", attempts: [] });
});

describe("a directory lookup the caller stops waiting for", () => {
  /** A directory whose answers wait for `answer`, and end when their request is aborted. */
  function slowDirectory() {
    const requests: { signal: AbortSignal | null | undefined; answer: () => void }[] = [];
    const fetch: FetchFunction = (_, init) =>
      new Promise<Response>((resolve, reject) => {
        init.signal?.addEventListener("abort", () =>
          reject(new DOMException("aborted", "AbortError")),
        );
        requests.push({
          signal: init.signal,
          answer: () =>
            resolve(
              new Response(JSON.stringify({ entry: toBase64Url(f.provider.entry) }), {
                status: 200,
                headers: { "Content-Type": "application/json" },
              }),
            ),
        });
      });
    const lookup = directoryAddresses(
      createApiClient({ baseUrl: "https://hub.test", fetch }),
      ready(),
    );
    return { lookup, requests };
  }

  test("goes on for another caller that still waits", async () => {
    const { lookup, requests } = slowDirectory();
    const leaving = new AbortController();
    const first = lookup(f.provider.id, leaving.signal);
    const second = lookup(f.provider.id, new AbortController().signal);
    await settle();
    leaving.abort();
    expect(await soon(first)).toEqual([]);
    expect(requests).toHaveLength(1);
    expect(requests[0]?.signal?.aborted).toBe(false);
    requests[0]?.answer();
    expect(await second).toEqual(f.provider.addresses);
    // Kept: the next caller asks nobody.
    expect(await lookup(f.provider.id)).toEqual(f.provider.addresses);
    expect(requests).toHaveLength(1);
  });

  test("is stopped once no caller waits, and the next caller asks again", async () => {
    const { lookup, requests } = slowDirectory();
    const leaving = new AbortController();
    const first = lookup(f.provider.id, leaving.signal);
    await settle();
    leaving.abort();
    expect(await soon(first)).toEqual([]);
    expect(requests[0]?.signal?.aborted).toBe(true);
    const next = lookup(f.provider.id);
    await settle();
    expect(requests).toHaveLength(2);
    requests[1]?.answer();
    expect(await next).toEqual(f.provider.addresses);
  });
});

test("a failed lookup gives its waiting callers nothing, and the next caller asks again", async () => {
  const answers: ((response: Response) => void)[] = [];
  const fetch: FetchFunction = () =>
    new Promise<Response>((resolve) => {
      answers.push(resolve);
    });
  const lookup = directoryAddresses(
    createApiClient({ baseUrl: "https://hub.test", fetch }),
    ready(),
  );
  const first = lookup(f.provider.id);
  const second = lookup(f.provider.id);
  await settle();
  expect(answers).toHaveLength(1);
  answers[0]?.(
    new Response(JSON.stringify({ type: "about:blank", title: "busy", status: 503 }), {
      status: 503,
      headers: { "Content-Type": "application/problem+json" },
    }),
  );
  expect(await first).toEqual([]);
  expect(await second).toEqual([]);
  const next = lookup(f.provider.id);
  await settle();
  expect(answers).toHaveLength(2);
  answers[1]?.(
    new Response(JSON.stringify({ entry: toBase64Url(f.provider.entry) }), {
      status: 200,
      headers: { "Content-Type": "application/json" },
    }),
  );
  expect(await next).toEqual(f.provider.addresses);
});

describe("time limits", () => {
  const one = () => ({ ...imageOf(), locations: ["aa".repeat(32)] });
  const idle = downloadLimits.idleMs;
  const whole = idle + Math.ceil((bytes.length * 1000) / downloadLimits.bytesPerSecond);

  test("a provider that never answers is left after the idle limit", async () => {
    const timers = new FakeTimers();
    const { fetch } = providers({
      "https://one.test": () => {
        throw new Error("replaced below");
      },
      "https://two.test": () => new Response(bytes),
    });
    const silent: FetchFunction = (url, init) =>
      url.startsWith("https://one.test")
        ? new Promise<Response>(() => undefined)
        : fetch(url, init);
    const result = downloadImage({ crypto, image: one(), addresses, fetch: silent, timers });
    await settle();
    expect(timers.delays()).toEqual([whole, idle]);
    timers.fire(idle);
    expect(await result).toEqual({ ok: true, bytes, mediaType: "image/jpeg" });
    expect(timers.delays()).toEqual([]);
  });

  /** A body that sends `data` one byte at a time, each when `next` is called. */
  function dripping(data: Uint8Array<ArrayBuffer> = bytes) {
    const sent: (() => void)[] = [];
    let signal: AbortSignal | null | undefined;
    const fetch: FetchFunction = async (url, init) => {
      if (!url.startsWith("https://one.test")) return new Response(data);
      signal = init.signal;
      let at = 0;
      return new Response(
        new ReadableStream<Uint8Array>({
          pull(controller) {
            return new Promise<void>((resolve) => {
              sent.push(() => {
                controller.enqueue(data.slice(at, at + 1));
                at += 1;
                resolve();
              });
            });
          },
        }),
      );
    };
    return {
      fetch,
      next: () => sent.shift()?.(),
      aborted: () => signal?.aborted === true,
    };
  }

  test("a body that stops is left after the idle limit, and each part starts the wait again", async () => {
    const timers = new FakeTimers();
    // 1 MiB, so the whole attempt may take 30 + 128 seconds.
    const large = Uint8Array.from({ length: 1 << 20 }, (_, i) => (i * 13) % 256);
    const drip = dripping(large);
    const image = { ...imageOf(large), locations: ["aa".repeat(32)] };
    const result = downloadImage({ crypto, image, addresses, fetch: drip.fetch, timers });
    await settle();
    // A part comes every 20 seconds, three times: the attempt goes on.
    for (let i = 0; i < 3; i += 1) {
      timers.advance(20_000);
      drip.next();
      await settle();
    }
    expect(drip.aborted()).toBe(false);
    // Then nothing: 30 seconds after the last part the attempt ends, and
    // the next address serves the bytes.
    timers.advance(idle - 1);
    await settle();
    expect(drip.aborted()).toBe(false);
    timers.advance(1);
    expect(await result).toEqual({ ok: true, bytes: large, mediaType: "image/jpeg" });
    expect(drip.aborted()).toBe(true);
  });

  test("a body that comes a byte now and then is left once the whole attempt's time is up", async () => {
    const timers = new FakeTimers();
    const drip = dripping();
    const result = downloadImage({
      crypto,
      image: { ...one(), locations: ["bb".repeat(32)] },
      addresses: async () => ["https://one.test"],
      fetch: drip.fetch,
      timers,
    });
    await settle();
    drip.next();
    await settle();
    timers.fire(whole);
    expect(await result).toEqual({
      ok: false,
      reason: "not_served",
      attempts: [{ address: "https://one.test", outcome: "timeout", status: null }],
    });
    // The request was cut: its signal is aborted, and no timer is left.
    expect(drip.aborted()).toBe(true);
    expect(timers.delays()).toEqual([]);
  });

  test("the caller's abort ends an attempt whose body drips", async () => {
    const timers = new FakeTimers();
    const drip = dripping();
    const controller = new AbortController();
    const result = downloadImage({
      crypto,
      image: one(),
      addresses,
      fetch: drip.fetch,
      timers,
      signal: controller.signal,
    });
    await settle();
    drip.next();
    await settle();
    controller.abort();
    expect(await soon(result)).toEqual({
      ok: false,
      reason: "aborted",
      attempts: [{ address: "https://one.test", outcome: "network", status: 200 }],
    });
    expect(drip.aborted()).toBe(true);
    expect(timers.delays()).toEqual([]);
  });

  test("the limits are 30 seconds without a byte and 8 KiB/s on average", () => {
    expect(downloadLimits).toEqual({ idleMs: 30_000, bytesPerSecond: 8192 });
    // A photo of 4 MiB, and the largest image the hub accepts.
    const limit = (size: number) => idle + (size * 1000) / downloadLimits.bytesPerSecond;
    expect(limit(4 * 1024 * 1024)).toBe(542_000);
    expect(limit(crypto.hubImageMaxBytes)).toBe(8_222_000);
  });
});

test("a size above what the hub accepts is refused before anything is fetched", async () => {
  const max = crypto.hubImageMaxBytes;
  const asked: string[] = [];
  const { fetch, seen } = providers({ "https://one.test": () => new Response(bytes) });
  const download = (size: number) =>
    downloadImage({
      crypto,
      image: { ...imageOf(), size },
      addresses: async (provider) => {
        asked.push(provider);
        return addresses(provider);
      },
      fetch,
    });
  expect(await download(max + 1)).toEqual({ ok: false, reason: "too_large", attempts: [] });
  expect(asked).toEqual([]);
  expect(seen).toHaveLength(0);
  // At the limit the download goes ahead, and the draft check draws the
  // same line from the same constant.
  expect((await download(max)).ok).toBe(false);
  expect(seen).not.toHaveLength(0);
  const draft = (size: number) =>
    crypto.checkPostDraft({
      blocks: [
        {
          kind: "image",
          image: {
            contentId: crypto.contentId(bytes),
            size,
            mediaType: "image/jpeg",
            width: 1000,
            height: 1000,
            aspectRatio: 1,
          },
        },
      ],
    });
  expect(draft(max)).toBeNull();
  expect(draft(max + 1)).toEqual({ code: "over_limit", block: 0 });
});

describe("a platform without response streams", () => {
  test("fetches nothing", async () => {
    const { fetch, seen } = providers({ "https://one.test": () => new Response(bytes) });
    const streams = globalThis.ReadableStream;
    Reflect.deleteProperty(globalThis, "ReadableStream");
    try {
      expect(await downloadImage({ crypto, image: imageOf(), addresses, fetch })).toEqual({
        ok: false,
        reason: "unsupported_platform",
        attempts: [],
      });
    } finally {
      globalThis.ReadableStream = streams;
    }
    expect(seen).toHaveLength(0);
  });

  test("never reads a body it cannot stream", async () => {
    let read = false;
    const bodiless = async () => {
      const response = new Response(bytes);
      Object.defineProperty(response, "body", { value: null });
      response.arrayBuffer = async () => {
        read = true;
        return new ArrayBuffer(0);
      };
      return response;
    };
    const result = await downloadImage({ crypto, image: imageOf(), addresses, fetch: bodiless });
    expect(result).toEqual({ ok: false, reason: "unsupported_platform", attempts: [] });
    expect(read).toBe(false);
  });
});

test("the provider lookup is the public read: no signature, no credentials", async () => {
  const seen: RequestInit[] = [];
  const fetch: FetchFunction = async (_, init) => {
    seen.push(init);
    return new Response(JSON.stringify({ entry: toBase64Url(f.provider.entry) }), {
      status: 200,
      headers: { "Content-Type": "application/json" },
    });
  };
  // The app's client signs what must be signed.
  const signed = createApiClient({
    baseUrl: "https://hub.test",
    fetch,
    signer: async () => "c2ln",
  });
  expect(await directoryAddresses(signed, ready())(f.provider.id)).toEqual(f.provider.addresses);
  const [init] = seen;
  const headers = new Headers(init?.headers);
  expect(headers.has("whitespace-signature")).toBe(false);
  expect(headers.has("authorization")).toBe(false);
  expect(init?.credentials).toBe("omit");
});

test("provider addresses come from a verified directory entry", async () => {
  const seen: string[] = [];
  const fetch: FetchFunction = async (url) => {
    seen.push(url);
    return new Response(JSON.stringify({ entry: toBase64Url(f.provider.entry) }), {
      status: 200,
      headers: { "Content-Type": "application/json" },
    });
  };
  const client = createApiClient({ baseUrl: "https://hub.test", fetch });
  const lookup = directoryAddresses(client, ready());
  expect(await lookup(f.provider.id)).toEqual(f.provider.addresses);
  expect(await lookup(f.provider.id)).toEqual(f.provider.addresses);
  expect(seen).toEqual([`https://hub.test/directory/providers/${f.provider.id}`]);
  // The entry of another provider does not verify for this id.
  expect(await lookup("cc".repeat(32))).toBe("unverified");
});

test("an image block carries the signed facts and the hub's hints apart", () => {
  const manifest = f.image.manifest;
  if (manifest === undefined) throw new Error("no manifest");
  const post = ready().verifyPost({
    record: f.image.record,
    post: f.image.post,
    manifest,
    standings: [f.image.standing],
  });
  const original = post.blocks[1]?.imageOriginal ?? "";
  const hints = {
    original,
    width: 640,
    height: 640,
    blurhash: "UBMOZfK1GG%LBBNG,;Rj2skq=eE1s9n4S5Na",
    dominant_colour: "#808080",
    luminance: 500,
  };
  const [image] = imagesOf(post, [{ ...hints, original: "00".repeat(33) }, hints]);
  expect(image).toEqual({
    block: 1,
    original,
    size: 1000,
    mediaType: "image/jpeg",
    locations: [],
    altText: "A grey square.",
    aspectRatio: 1,
    hub: {
      width: 640,
      height: 640,
      blurhash: hints.blurhash,
      dominantColour: "#808080",
      luminance: 500,
    },
  });
  expect(imagesOf(post)[0]?.hub).toBeNull();
  for (const broken of [
    { dominant_colour: "grey" },
    { width: 0 },
    { luminance: 1001 },
    { blurhash: "<script>" },
  ]) {
    expect(imagesOf(post, [{ ...hints, ...broken }])[0]?.hub).toBeNull();
  }
  if (image?.hub === null || image === undefined) throw new Error("no hints");
  expect(hintsFit(image.hub, 640, 640)).toBe(true);
  expect(hintsFit(image.hub, 640, 641)).toBe(false);
});

describe("a gate per provider", () => {
  /** A gate that logs each leave taken and given back, and holds the ones the test names. */
  function gateLog(held: readonly string[] = []) {
    const log: string[] = [];
    const grants = new Map<string, () => void>();
    const gate: ProviderGate = (provider) =>
      new Promise((resolve) => {
        const name = provider.slice(0, 2);
        const grant = () => {
          log.push(`take ${name}`);
          resolve((heard) => log.push(`give ${name}: ${heard}`));
        };
        if (held.includes(name)) grants.set(name, grant);
        else grant();
      });
    return { gate, log, grant: (name: string) => grants.get(name)?.() };
  }

  test("takes leave before the first request to a provider and gives it back before the next", async () => {
    const { gate, log } = gateLog();
    const { fetch, seen } = providers({
      "https://one.test": () => {
        log.push("fetch one");
        return new Response("gone", { status: 404 });
      },
      "https://two.test": () => {
        log.push("fetch two");
        return new Response("gone", { status: 404 });
      },
      "https://three.test": () => {
        log.push("fetch three");
        return new Response(bytes);
      },
    });
    const result = await downloadImage({ crypto, image: imageOf(), addresses, fetch, gate });
    expect(result.ok).toBe(true);
    expect(seen).toHaveLength(3);
    expect(log).toEqual([
      "take aa",
      "fetch one",
      "fetch two",
      "give aa: answered",
      "take bb",
      "fetch three",
      "give bb: answered",
    ]);
  });

  test("asks nothing while the gate holds it, and gives back a leave granted after an abort", async () => {
    const { gate, log, grant } = gateLog(["aa"]);
    const { fetch, seen } = providers({ "https://": () => new Response(bytes) });
    const controller = new AbortController();
    const result = downloadImage({
      crypto,
      image: imageOf(),
      addresses,
      fetch,
      gate,
      signal: controller.signal,
    });
    expect(await soon(result)).toBe("pending");
    expect(seen).toEqual([]);
    controller.abort();
    expect(await soon(result)).toEqual({ ok: false, reason: "aborted", attempts: [] });
    grant("aa");
    await settle();
    expect(log).toEqual(["take aa", "give aa: stopped"]);
    expect(seen).toEqual([]);
  });

  test("asks nothing when the caller aborts after the gate granted its leave", async () => {
    const controller = new AbortController();
    const log: string[] = [];
    let leave: Promise<() => void> | undefined;
    let grant: () => void = () => undefined;
    const gate = () => {
      leave = new Promise<() => void>((resolve) => {
        grant = () => resolve(() => log.push("give aa"));
      });
      return leave;
    };
    const { fetch, seen } = providers({ "https://": () => new Response(bytes) });
    const result = downloadImage({
      crypto,
      image: imageOf(),
      addresses,
      fetch,
      gate,
      signal: controller.signal,
    });
    expect(await soon(result)).toBe("pending");
    // The abort lands once the download heard of the leave, before it asks.
    leave?.then(() => controller.abort());
    grant();
    expect(await soon(result)).toEqual({ ok: false, reason: "aborted", attempts: [] });
    expect(seen).toEqual([]);
    expect(log).toEqual(["give aa"]);
  });

  test("gives the leave back when the caller aborts a request under way", async () => {
    const { gate, log } = gateLog();
    const controller = new AbortController();
    const { fetch } = providers({
      "https://one.test": () =>
        new Response(new ReadableStream<Uint8Array>({ pull: () => new Promise(() => undefined) })),
    });
    const result = downloadImage({
      crypto,
      image: imageOf(),
      addresses,
      fetch,
      gate,
      signal: controller.signal,
    });
    await settle();
    expect(log).toEqual(["take aa"]);
    controller.abort();
    expect(await soon(result)).toMatchObject({ ok: false, reason: "aborted" });
    expect(log).toEqual(["take aa", "give aa: stopped"]);
  });

  test("sends nothing to a provider the gate refuses, and goes on to the next location", async () => {
    const asked: unknown[] = [];
    const { fetch, seen } = providers({ "https://": () => new Response(bytes) });
    const gate: ProviderGate = async (provider, given) => {
      asked.push(given);
      return provider === "aa".repeat(32) ? null : () => undefined;
    };
    const result = await downloadImage({ crypto, image: imageOf(), addresses, fetch, gate });
    expect(result.ok).toBe(true);
    expect(asked).toEqual([["https://one.test", "https://two.test/base"], ["https://three.test"]]);
    expect(seen.map(({ url }) => new URL(url).host)).toEqual(["three.test"]);
  });

  test.each<[string, () => Response, string]>([
    ["no answer", () => Promise.reject(new TypeError()) as never, "failed"],
    ["cannot serve now", () => new Response("", { status: 503 }), "failed"],
    ["asks to slow down", () => new Response("", { status: 429 }), "failed"],
    ["other bytes", () => new Response(bytes.slice(1)), "failed"],
    ["does not serve it", () => new Response("", { status: 404 }), "answered"],
  ])("tells the gate how the provider did: %s", async (_, answer, heard) => {
    const { gate, log } = gateLog();
    const image = { ...imageOf(), locations: ["bb".repeat(32)] };
    const { fetch } = providers({ "https://three.test": answer });
    await downloadImage({ crypto, image, addresses, fetch, gate });
    expect(log).toEqual(["take bb", `give bb: ${heard}`]);
  });

  test("takes no leave for a provider with no address it may ask", async () => {
    const { gate, log } = gateLog();
    const result = await downloadImage({
      crypto,
      image: imageOf(),
      addresses: async (provider) =>
        provider === "aa".repeat(32) ? "unverified" : ["http://media.test"],
      fetch: providers({}).fetch,
      gate,
    });
    expect(result).toMatchObject({ ok: false, reason: "not_served" });
    expect(log).toEqual([]);
  });
});
