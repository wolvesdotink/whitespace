// The requests of publishing and downloading images, as Chromium sends them
// from a page of the app to a hub on another origin and to its hosted
// provider. The client's own code (`publishPost`, `abandonPost`,
// `directoryAddresses`, `downloadImage` of @whitespace/crypto) builds every
// request in the test's process; the `fetch` it is given sends each one
// from the page with the page's own `fetch`, with the same URL, method,
// headers, body and request settings, and hands back what the page could
// read of the answer. So Chromium applies its CORS rules, preflights
// included, to exactly the requests the client makes, and the client sees
// only the headers a page may read. A blocked request or a hidden header
// fails the test.
//
// No route may be active in this file: while one is, Playwright answers
// every preflight itself.

import { request as httpRequest } from "node:http";
import type { CDPSession, Page } from "@playwright/test";
import { createApiClient, type FetchFunction } from "@whitespace/api-client";
import {
  abandonPost,
  createAccount,
  directoryAddresses,
  downloadImage,
  fromBase64,
  imagesOf,
  loadCrypto,
  MemoryPendingStore,
  MemorySecretStore,
  type PendingPost,
  preparePost,
  publishPost,
  systemClock,
  type WhitespaceCrypto,
} from "@whitespace/crypto";
import { png } from "@whitespace/crypto/test-png";
import { expect, test } from "../fixtures";
import { openApp } from "../support/app";

// Four grants an account may get in ten minutes: the fifth answers 429.
// One upload an account may run at once at the provider.
test.use({
  hubOrigin: "other",
  hubEnv: { WS_API_RATE_LIMIT_MEDIA_GRANT: "account=4/600", WS_STORAGE_MAX_UPLOADS: "1" },
});

/** The response headers the client reads: the API client's and the publisher's. */
const READ_HEADERS = ["content-type", "retry-after"];
/** And of the hub's own answers, `Date`, by which the abandon of a text post decides. */
const HUB_READ_HEADERS = [...READ_HEADERS, "date"];

interface Sent {
  readonly method: string;
  readonly url: string;
  /** Every header Chromium put on the wire, cookies and `Origin` included, names in lower case. */
  headers: Record<string, string>;
  status: number | null;
  /** The answer's headers on the wire. */
  answer: Record<string, string>;
}

const lower = (headers: Record<string, unknown>) =>
  Object.fromEntries(
    Object.entries(headers).map(([name, value]) => [name.toLowerCase(), String(value)]),
  );

/** Every request of `page`, preflights included, as Chromium's network events report it. */
async function wire(page: Page): Promise<{ sent: Sent[]; cdp: CDPSession }> {
  const byId = new Map<string, Sent>();
  const sent: Sent[] = [];
  const cdp = await page.context().newCDPSession(page);
  // The extra info holds the headers as they went on the wire; it may come
  // before or after the request's own event.
  const onWire = new Map<string, Record<string, string>>();
  cdp.on("Network.requestWillBeSent", ({ requestId, request }) => {
    const entry = {
      method: request.method,
      url: request.url,
      headers: onWire.get(requestId) ?? lower(request.headers),
      status: null,
      answer: {},
    };
    byId.set(requestId, entry);
    sent.push(entry);
  });
  cdp.on("Network.requestWillBeSentExtraInfo", ({ requestId, headers }) => {
    onWire.set(requestId, lower(headers));
    const entry = byId.get(requestId);
    if (entry !== undefined) entry.headers = lower(headers);
  });
  cdp.on("Network.responseReceived", ({ requestId, response }) => {
    const entry = byId.get(requestId);
    if (entry === undefined) return;
    entry.status = response.status;
    entry.answer = { ...entry.answer, ...lower(response.headers) };
  });
  cdp.on("Network.responseReceivedExtraInfo", ({ requestId, headers }) => {
    const entry = byId.get(requestId);
    if (entry !== undefined) entry.answer = { ...entry.answer, ...lower(headers) };
  });
  await cdp.send("Network.enable");
  return { sent, cdp };
}

/** A header of `headers`, by its name in lower case. */
function header(headers: Record<string, string> | undefined, name: string): string | undefined {
  return headers?.[name];
}

interface Seen {
  readonly method: string;
  readonly url: string;
  readonly status: number;
  /** The header names the page could read. */
  readonly readable: readonly string[];
}

function base64(bytes: Uint8Array): string {
  let text = "";
  for (let i = 0; i < bytes.length; i += 0x8000) {
    text += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
  }
  return btoa(text);
}

async function bodyBytes(body: RequestInit["body"]): Promise<Uint8Array | null> {
  if (body === undefined || body === null) return null;
  if (body instanceof Uint8Array) return body;
  if (typeof body === "string") return new TextEncoder().encode(body);
  if (body instanceof Blob) return new Uint8Array(await body.arrayBuffer());
  throw new TypeError("a body the bridge does not carry");
}

/**
 * A `fetch` that sends each request from `page`. `blocked` gets every
 * request the page's `fetch` rejected, `seen` every answer the page read.
 */
function fromPage(page: Page, seen: Seen[], blocked: string[]): FetchFunction {
  return async (input, init) => {
    const { body, headers, signal: _signal, ...settings } = init;
    const bytes = await bodyBytes(body);
    const request = {
      url: String(input),
      settings,
      headers: Object.fromEntries(new Headers(headers)),
      body: bytes === null ? null : base64(bytes),
    };
    const answer = await page.evaluate(async ({ url, settings, headers, body }) => {
      try {
        const sent = body === null ? null : Uint8Array.from(atob(body), (c) => c.charCodeAt(0));
        const response = await fetch(url, { ...settings, headers, body: sent });
        const received = new Uint8Array(await response.arrayBuffer());
        let text = "";
        for (let i = 0; i < received.length; i += 0x8000) {
          text += String.fromCharCode(...received.subarray(i, i + 0x8000));
        }
        return {
          ok: true as const,
          status: response.status,
          headers: [...response.headers],
          body: btoa(text),
          url: response.url,
          redirected: response.redirected,
        };
      } catch (error) {
        return { ok: false as const, error: String(error) };
      }
    }, request);
    if (!answer.ok) {
      blocked.push(`${settings.method ?? "GET"} ${request.url}: ${answer.error}`);
      throw new TypeError("the page's fetch failed");
    }
    seen.push({
      method: settings.method ?? "GET",
      url: request.url,
      status: answer.status,
      readable: answer.headers.map(([name]) => name.toLowerCase()),
    });
    const nullBody = [101, 204, 205, 304].includes(answer.status) || settings.method === "HEAD";
    const response = new Response(nullBody ? null : fromBase64Text(answer.body), {
      status: answer.status,
      headers: answer.headers,
    });
    Object.defineProperty(response, "url", { value: answer.url });
    Object.defineProperty(response, "redirected", { value: answer.redirected });
    return response;
  };
}

function fromBase64Text(text: string): Uint8Array<ArrayBuffer> {
  return Uint8Array.from(atob(text), (c) => c.charCodeAt(0));
}

/**
 * Starts an upload from the test's own process that the provider has
 * admitted and that sends no byte of its body until `release`. It asks
 * for `100 Continue`, which the provider sends only once it has reserved
 * the upload and reads the body, so the promise settles with the upload
 * running.
 */
function heldUpload(url: string, grant: string, size: number): Promise<{ release(): void }> {
  return new Promise((resolve, reject) => {
    const request = httpRequest(url, {
      method: "POST",
      headers: {
        "Whitespace-Grant": grant,
        "Content-Type": "application/octet-stream",
        "Content-Length": String(size),
        Expect: "100-continue",
      },
    });
    request.on("continue", () => resolve({ release: () => request.destroy() }));
    request.on("response", (response) =>
      reject(new Error(`the provider answered the held upload: ${response.statusCode}`)),
    );
    request.on("error", reject);
    request.flushHeaders();
  });
}

function draft(crypto: WhitespaceCrypto, image: Uint8Array) {
  const prepared = preparePost(crypto, {
    blocks: [
      { kind: "text", text: "A picture sent from a page." },
      {
        kind: "image",
        image: {
          contentId: crypto.contentId(image),
          size: image.length,
          mediaType: "image/png",
          width: 16,
          height: 16,
          aspectRatio: 1,
          altText: "Coloured stripes.",
        },
      },
    ],
    language: "en",
  });
  if (!prepared.ok) throw new Error(`the draft is refused: ${prepared.fault.code}`);
  return prepared.pending;
}

test("Chromium sends every media request of the client to a hub on another origin and to its provider, and the client reads every header it needs", async ({
  page,
  stack,
}) => {
  const app = new URL(stack.url).origin;
  const hub = new URL(stack.hubUrl).origin;
  expect(hub, "the hub is on its own origin").not.toBe(app);
  const crypto = await loadCrypto();
  const created = await createAccount(crypto, {
    baseUrl: stack.hubUrl,
    hubRootKey: fromBase64(stack.hubRootKey),
    store: new MemorySecretStore(),
    allowCleartextSigning: true,
  });
  if (!created.ok) throw new Error(`no account: ${created.step}`);
  const session = created.session;

  await openApp(page);
  // A cookie of the page's host, which the hub and its provider share
  // (cookies do not name a port): no request may carry it.
  await page
    .context()
    .addCookies([{ name: "probe", value: "page-cookie", domain: "127.0.0.1", path: "/" }]);
  expect(await page.evaluate(() => navigator.cookieEnabled)).toBe(true);
  const { sent } = await wire(page);
  const seen: Seen[] = [];
  const blocked: string[] = [];
  const pageFetch = fromPage(page, seen, blocked);
  // The answer of the first upload is lost after the provider stored it,
  // so the client asks the provider with HEAD, as after a dropped connection.
  let loseUpload = true;
  const fetch: FetchFunction = async (input, init) => {
    const response = await pageFetch(input, init);
    if (loseUpload && init.method === "POST" && String(input).endsWith("/v1/uploads")) {
      loseUpload = false;
      throw new TypeError("the connection broke");
    }
    return response;
  };
  const client = createApiClient({
    baseUrl: stack.hubUrl,
    signer: session.signer(),
    fetch,
    allowCleartextSigning: true,
  });
  const publish = (pending: PendingPost, image: Uint8Array, drafts = new MemoryPendingStore()) =>
    publishPost({
      crypto,
      session,
      client,
      fetch,
      clock: systemClock,
      pending: drafts.put(pending),
      bytes: async () => image,
      save: drafts.save,
    });

  // A grant, an upload whose answer is lost, a HEAD, a registration, a post.
  const image = png(16, 16, 41);
  const published = await publish(draft(crypto, image), image);
  if (published.kind !== "published") throw new Error(`not published: ${published.kind}`);

  // A reader's requests: the post, the author's root key, the provider's
  // directory entry, and the download.
  const reader = createApiClient({ baseUrl: stack.hubUrl, fetch });
  const view = await reader.get("/posts/{post_id}", { path: { post_id: published.postId } });
  if (!view.ok) throw new Error(`the post is not served: ${view.error.kind}`);
  const viewer = crypto.createViewerState(fromBase64(stack.hubRootKey), systemClock);
  for (const certificate of view.data.directory.hub_key_certificates) {
    viewer.addHubKeyCertificate(fromBase64(certificate));
  }
  const rootKey = await reader.get("/directory/accounts/{account}/root-key", {
    path: { account: session.accountText },
  });
  if (!rootKey.ok) throw new Error("no root key");
  viewer.pinRootKey(session.account, fromBase64(rootKey.data.statement), []);
  if (view.data.manifest == null) throw new Error("the post names no manifest");
  const post = viewer.verifyPost({
    record: fromBase64(view.data.publication),
    post: fromBase64(view.data.post),
    manifest: fromBase64(view.data.manifest),
    standings: view.data.directory.key_standings.map((standing) => fromBase64(standing)),
  });
  const [shown] = imagesOf(post, view.data.display_hints);
  if (shown === undefined) throw new Error("the post has no image");
  const downloaded = await downloadImage({
    crypto,
    image: shown,
    addresses: directoryAddresses(reader, viewer),
    fetch,
  });
  if (!downloaded.ok) throw new Error(`no download: ${JSON.stringify(downloaded)}`);
  expect(Buffer.from(downloaded.bytes).equals(Buffer.from(image))).toBe(true);

  // An abandoned draft: the post's read answers 404, the manifest is deleted.
  const second = png(16, 16, 42);
  const drafts = new MemoryPendingStore();
  const offline: FetchFunction = (input, init) =>
    init.method === "PUT" && new URL(String(input)).pathname.startsWith("/posts/")
      ? Promise.reject(new TypeError("offline"))
      : fetch(input, init);
  const offlineClient = createApiClient({
    baseUrl: stack.hubUrl,
    signer: session.signer(),
    fetch: offline,
    allowCleartextSigning: true,
  });
  const stopped = await publishPost({
    crypto,
    session,
    client: offlineClient,
    fetch: offline,
    clock: systemClock,
    pending: drafts.put(draft(crypto, second)),
    bytes: async () => second,
    save: drafts.save,
  });
  expect(stopped).toMatchObject({ kind: "retry", reason: "network" });
  const held = drafts.value;
  if (held === null) throw new Error("the store holds no value");
  expect(
    await abandonPost({ client, clock: systemClock, pending: held, save: drafts.save }),
  ).toEqual({ kind: "abandoned" });

  // A text post sent without an answer: the abandon reads the Date of the
  // hub's 404, so it waits for a copy that may still arrive. Without a
  // Date it could read, it would answer retry.
  const words = preparePost(crypto, { blocks: [{ kind: "text", text: "Words from a page." }] });
  if (!words.ok) throw new Error(`the draft is refused: ${words.fault.code}`);
  const wordDrafts = new MemoryPendingStore();
  const unanswered = await publishPost({
    crypto,
    session,
    client: offlineClient,
    fetch: offline,
    clock: systemClock,
    pending: wordDrafts.put(words.pending),
    bytes: async () => new Uint8Array(),
    save: wordDrafts.save,
  });
  expect(unanswered).toMatchObject({ kind: "retry", reason: "network" });
  const sentWords = wordDrafts.value;
  if (sentWords === null) throw new Error("the store holds no value");
  expect(
    await abandonPost({ client, clock: systemClock, pending: sentWords, save: wordDrafts.save }),
  ).toMatchObject({ kind: "in_flight" });

  // An upload while another of the account runs: the provider answers
  // 429, and the wait comes from its Retry-After, which the page can read
  // (checked with every other header below). The other upload runs from
  // the test's process, on a grant the page does not see.
  const busy = png(16, 16, 44);
  const busyDrafts = new MemoryPendingStore();
  const other = png(16, 16, 45);
  const otherGrant = await createApiClient({
    baseUrl: stack.hubUrl,
    signer: session.signer(),
    allowCleartextSigning: true,
  }).post("/media/grants", {
    body: {
      content_id: Buffer.from(crypto.contentId(other)).toString("hex"),
      size: other.length,
      media_type: 1,
      role: 1,
    },
  });
  if (!otherGrant.ok) throw new Error(`no grant: ${otherGrant.error.kind}`);
  const running: { release(): void }[] = [];
  const crowded: FetchFunction = async (input, init) => {
    if (init.method === "POST" && String(input).endsWith("/v1/uploads")) {
      running.push(await heldUpload(String(input), otherGrant.data.grant, other.length));
    }
    return fetch(input, init);
  };
  const waited = await publishPost({
    crypto,
    session,
    client,
    fetch: crowded,
    clock: systemClock,
    pending: busyDrafts.put(draft(crypto, busy)),
    bytes: async () => busy,
    save: busyDrafts.save,
  });
  for (const upload of running) upload.release();
  expect(running).toHaveLength(1);
  const crowdedAnswer = sent.find((s) => s.url.endsWith("/v1/uploads") && s.status === 429);
  const providerWait = Number(crowdedAnswer?.answer["retry-after"]);
  expect(Number.isInteger(providerWait) && providerWait > 0, "the provider sent Retry-After").toBe(
    true,
  );
  expect(waited).toMatchObject({ kind: "retry", reason: "rate_limited", after: providerWait });

  // The fifth grant in ten minutes: 429, and the wait comes from Retry-After.
  const third = png(16, 16, 43);
  const limited = await publish(draft(crypto, third), third);
  const refusal = sent.find((s) => s.url.endsWith("/media/grants") && s.status === 429);
  const wait = Number(refusal?.answer["retry-after"]);
  expect(Number.isInteger(wait) && wait > 0, "the hub sent Retry-After").toBe(true);
  expect(limited).toMatchObject({
    kind: "retry",
    reason: "rate_limited",
    after: Math.min(wait, 300),
  });

  // Nothing was blocked, and the client sent what the spec expects.
  expect(blocked).toEqual([]);
  const calls = seen.map((s) => {
    const url = new URL(s.url);
    const path = url.pathname.replace(/[0-9a-f]{32,66}/g, "{id}");
    return `${s.method} ${url.origin === hub ? path : url.href} ${s.status}`;
  });
  expect(calls).toEqual([
    "POST /media/grants 200",
    "POST /hosted-storage/v1/uploads 204",
    "HEAD /hosted-storage/v1/objects/{id} 200",
    "PUT /media/manifests/{id} 201",
    "PUT /posts/{id} 201",
    "GET /posts/{id} 200",
    "GET /directory/accounts/{id}/root-key 200",
    "GET /directory/providers/{id} 200",
    "GET /hosted-storage/v1/objects/{id} 200",
    "POST /media/grants 200",
    "POST /hosted-storage/v1/uploads 204",
    "PUT /media/manifests/{id} 201",
    "GET /posts/{id} 404",
    "DELETE /media/manifests/{id} 204",
    "GET /posts/{id} 404",
    "POST /media/grants 200",
    "POST /hosted-storage/v1/uploads 429",
    "POST /media/grants 429",
  ]);

  // Every header the client reads that was on the wire, the page could read.
  for (const call of seen) {
    const onWire = sent.find(
      (s) => s.url === call.url && s.method === call.method && s.status === call.status,
    );
    const url = new URL(call.url);
    const fromHub = url.origin === hub && !url.pathname.startsWith("/hosted-storage/");
    for (const name of fromHub ? HUB_READ_HEADERS : READ_HEADERS) {
      if (onWire?.answer[name] !== undefined) {
        expect(call.readable, `${name} of ${call.method} ${call.url}`).toContain(name);
      }
    }
  }

  // Each request that needs a preflight had one for its address that
  // allowed its method and headers (Chromium keeps an answer for its
  // max-age, so a later request to the same address may reuse it), and
  // nothing crossed to an origin but the hub's.
  const preflights = sent.filter((s) => s.method === "OPTIONS");
  for (const s of preflights) expect(s.status, `the preflight of ${s.url}`).toBe(204);
  const requests = sent.filter((s) => s.method !== "OPTIONS" && new URL(s.url).origin !== app);
  for (const s of requests) expect(new URL(s.url).origin).toBe(hub);
  const needing = requests.filter(
    (s) =>
      !["GET", "HEAD", "POST"].includes(s.method) ||
      header(s.headers, "whitespace-signature") !== undefined ||
      header(s.headers, "whitespace-grant") !== undefined,
  );
  expect(needing.length).toBeGreaterThanOrEqual(8);
  for (const s of needing) {
    const allowed = preflights.some(
      (p) =>
        p.url === s.url &&
        (header(p.answer, "access-control-allow-methods") ?? "")
          .split(",")
          .map((m) => m.trim())
          .includes(s.method),
    );
    expect(allowed, `a preflight allowed ${s.method} ${s.url}`).toBe(true);
  }
  const uploadPreflight = preflights.find((p) => p.url.endsWith("/v1/uploads"));
  expect(header(uploadPreflight?.headers, "access-control-request-headers")).toBe(
    "content-type,whitespace-grant",
  );

  // No request to the hub or the provider carries the page's cookie, and
  // the reads and the download carry no signature or referrer.
  for (const s of sent.filter((s) => new URL(s.url).origin === hub)) {
    expect(header(s.headers, "cookie"), `${s.method} ${s.url}`).toBeUndefined();
  }
  const reads = sent.filter(
    (s) =>
      s.method === "GET" &&
      new URL(s.url).origin === hub &&
      !new URL(s.url).pathname.startsWith("/media/"),
  );
  expect(reads.length).toBeGreaterThanOrEqual(5);
  for (const s of reads) {
    expect(s.headers["whitespace-signature"], s.url).toBeUndefined();
  }
  const download = sent.find(
    (s) => s.method === "GET" && s.url.includes("/hosted-storage/v1/objects/"),
  );
  // What a download sends: the method and path, the page's Origin (the
  // app's origin, the same for every viewer of the web app), and what
  // Chromium adds to every fetch (User-Agent, Accept-Language, the client
  // hints, Sec-Fetch-*, and Cache-Control and Pragma for `no-store`). No
  // cookie, no referrer, no signature. The packages/crypto README says so.
  expect(header(download?.headers, "origin")).toBe(app);
  expect(header(download?.headers, "referer")).toBeUndefined();
  expect(header(download?.headers, "cookie")).toBeUndefined();
  expect(header(download?.headers, "authorization")).toBeUndefined();
  expect(download?.headers["whitespace-signature"]).toBeUndefined();
  test.info().annotations.push({
    type: "download headers",
    description: Object.keys(download?.headers ?? {})
      .sort()
      .join(", "),
  });
});

test("the guard fails on a failed status of the provider other than the 429 of an upload", async ({
  page,
  guard,
  stack,
}) => {
  await openApp(page);
  const url = `${stack.hubUrl}/hosted-storage/v1/objects/01${"ab".repeat(32)}`;
  const logged = page.waitForEvent("console", (message) => message.type() === "error");
  expect(await page.evaluate((target) => fetch(target).then((r) => r.status), url)).toBe(404);
  await logged;
  expect(await guard.settle()).toEqual({
    foreign: [],
    scriptErrors: [],
    consoleErrors: [expect.stringMatching(/^Failed to load resource: .*404/)],
  });
});

test("the guard fails on a failed status of an upload other than 429", async ({
  page,
  guard,
  stack,
}) => {
  await openApp(page);
  const url = `${stack.hubUrl}/hosted-storage/v1/uploads`;
  const logged = page.waitForEvent("console", (message) => message.type() === "error");
  // An upload without a grant.
  expect(
    await page.evaluate((target) => fetch(target, { method: "POST" }).then((r) => r.status), url),
  ).toBe(400);
  await logged;
  expect(await guard.settle()).toEqual({
    foreign: [],
    scriptErrors: [],
    consoleErrors: [expect.stringMatching(/^Failed to load resource: .*400/)],
  });
});
