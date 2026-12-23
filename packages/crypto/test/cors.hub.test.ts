// The typed client and this package against the real hub, as a page on
// another origin calls it. Node's fetch applies no CORS rules, so the
// transport below does what a browser does under the Fetch standard
// (https://fetch.spec.whatwg.org/): it sends a preflight when the request
// needs one and checks the answer (section 4.8), adds `Origin`, checks the
// answer's `Access-Control-Allow-Origin` (section 4.9), and hands the client
// only the response headers a page may read (section 2.2.6). A failed check
// is a `TypeError`, as a browser's network error is.

import { ApiProblem, createApiClient, type FetchFunction } from "@whitespace/api-client";
import {
  createAccount,
  directoryAddresses,
  downloadImage,
  fromBase64,
  imagesOf,
  loadCrypto,
  MemorySecretStore,
  preparePost,
  publishPost,
  systemClock,
  type WhitespaceCrypto,
} from "../src/index.ts";
import { providerRequest } from "../src/publish.ts";
import { startHub, stopAllHubs, type TestHub } from "./hub.ts";
import { png } from "./png.ts";

/** The page's origin: the app's dev server, another origin than the hub's. */
const origin = "http://localhost:8081";

/** Fetch 2.2.1: methods that need no preflight. */
const safelistedMethods = ["GET", "HEAD", "POST"];

/** Fetch 2.2.6: response headers a page may always read. */
const safelistedResponseHeaders = [
  "cache-control",
  "content-language",
  "content-length",
  "content-type",
  "expires",
  "last-modified",
  "pragma",
];

/** Fetch 2.2.2, for the headers the client sends: whether `name` needs no preflight. */
function safelistedRequestHeader(name: string, value: string): boolean {
  switch (name) {
    case "accept":
    case "accept-language":
    case "content-language":
      return value.length <= 128;
    case "content-type": {
      const type = value.split(";")[0]?.trim().toLowerCase();
      return (
        type === "application/x-www-form-urlencoded" ||
        type === "multipart/form-data" ||
        type === "text/plain"
      );
    }
    default:
      return false;
  }
}

/** The comma-separated items of a header, trimmed. */
function items(value: string | null): string[] {
  return (value ?? "")
    .split(",")
    .map((item) => item.trim())
    .filter((item) => item !== "");
}

/** Fetch 4.9 for a request without credentials, which the client always sends. */
function corsCheck(response: Response, what: string): void {
  const allowOrigin = response.headers.get("access-control-allow-origin");
  if (allowOrigin !== "*" && allowOrigin !== origin) {
    throw new TypeError(`${what}: Access-Control-Allow-Origin is ${String(allowOrigin)}`);
  }
  if (response.headers.has("access-control-allow-credentials")) {
    throw new TypeError(`${what}: the hub allows credentials`);
  }
}

/** A null body status (Fetch 2.2.3): a `Response` with one cannot have a body. */
const nullBodyStatus = [101, 103, 204, 205, 304];

/** Each preflight the transport sent, as `METHOD path`. */
type Log = string[];

function browser(preflights: Log): FetchFunction {
  return async (input, init) => {
    const url = new URL(String(input));
    const method = (init?.method ?? "GET").toUpperCase();
    const headers = new Headers(init?.headers);
    const unsafe: string[] = [];
    headers.forEach((value, name) => {
      if (!safelistedRequestHeader(name, value)) unsafe.push(name);
    });
    if (!safelistedMethods.includes(method) || unsafe.length > 0) {
      const asked: Record<string, string> = {
        Origin: origin,
        "Access-Control-Request-Method": method,
      };
      if (unsafe.length > 0) asked["Access-Control-Request-Headers"] = unsafe.sort().join(",");
      const preflight = await fetch(url, { method: "OPTIONS", headers: asked });
      await preflight.arrayBuffer();
      const what = `preflight of ${method} ${url.pathname}`;
      if (preflight.status < 200 || preflight.status > 299) {
        throw new TypeError(`${what}: status ${preflight.status}`);
      }
      corsCheck(preflight, what);
      const methods = items(preflight.headers.get("access-control-allow-methods"));
      if (!safelistedMethods.includes(method) && !methods.includes(method)) {
        throw new TypeError(`${what}: ${method} is not allowed`);
      }
      const allowed = items(preflight.headers.get("access-control-allow-headers")).map((name) =>
        name.toLowerCase(),
      );
      for (const name of unsafe) {
        if (!allowed.includes(name)) throw new TypeError(`${what}: ${name} is not allowed`);
      }
      preflights.push(`${method} ${url.pathname}`);
    }

    headers.set("Origin", origin);
    const response = await fetch(url, { ...init, headers });
    corsCheck(response, `${method} ${url.pathname}`);
    const exposed = items(response.headers.get("access-control-expose-headers")).map((name) =>
      name.toLowerCase(),
    );
    const readable = new Headers();
    response.headers.forEach((value, name) => {
      if (safelistedResponseHeaders.includes(name) || exposed.includes(name)) {
        readable.set(name, value);
      }
    });
    const body = nullBodyStatus.includes(response.status) ? null : await response.arrayBuffer();
    return new Response(body, {
      status: response.status,
      statusText: response.statusText,
      headers: readable,
    });
  };
}

let hub: TestHub | undefined;
let crypto: WhitespaceCrypto;

beforeAll(async () => {
  crypto = await loadCrypto();
  // One handle lookup an hour per client, for the 429. Every other budget
  // is off.
  hub = await startHub({ env: { WS_API_RATE_LIMIT_HANDLE_LOOKUP: "client=1/3600" } });
});

afterAll(async () => {
  await stopAllHubs();
});

function running(): TestHub {
  if (hub === undefined) throw new Error("the hub did not start");
  return hub;
}

test("a page on another origin creates an account and writes its profile", async () => {
  const preflights: Log = [];
  const created = await createAccount(crypto, {
    baseUrl: running().url,
    hubRootKey: running().rootKey,
    store: new MemorySecretStore(),
    allowCleartextSigning: true,
    fetch: browser(preflights),
  });
  if (!created.ok) throw new Error(`${created.step}: ${created.error.message}`);

  const profile = await created.client.put("/profiles/me", {
    body: { handle: "cors.e2e", display_name: "Cors e2e" },
  });
  if (!profile.ok) throw new Error(profile.error.message);
  expect(profile.status).toBe(201);
  // The headers the app reads are readable from the page.
  expect(profile.headers.get("Location")).toBe("/profiles/cors.e2e");
  expect(Number.isNaN(Date.parse(profile.headers.get("Date") ?? ""))).toBe(false);
  expect(profile.headers.get("Content-Type")).toBe("application/json");

  // A signed read, with the signature header and no body.
  const read = await created.client.get("/profiles/me");
  expect(read.ok && read.data.handle).toBe("cors.e2e");

  // Every signed request and JSON body needed a preflight, and each passed.
  expect(preflights).toEqual(
    expect.arrayContaining(["POST /identity/reservations", "PUT /profiles/me", "GET /profiles/me"]),
  );
});

test("a page on another origin reads a problem and the Retry-After of a 429", async () => {
  const client = createApiClient({ baseUrl: running().url, fetch: browser([]) });
  const lookup = () => client.get("/profiles/{handle}", { path: { handle: "nobody.here" } });

  const first = await lookup();
  if (first.ok) throw new Error("an unknown handle was found");
  expect(first.error).toBeInstanceOf(ApiProblem);
  expect(first.error).toMatchObject({ kind: "problem", status: 404 });

  const second = await lookup();
  if (second.ok) throw new Error("the second lookup was admitted");
  const refused = second.error;
  if (!(refused instanceof ApiProblem)) throw new Error(`not a problem: ${refused.kind}`);
  expect(refused.status).toBe(429);
  expect(refused.is("rate_limited")).toBe(true);
  const retryAfter = Number(refused.read().headers.get("Retry-After"));
  expect(retryAfter).toBeGreaterThan(3500);
  expect(retryAfter).toBeLessThanOrEqual(3600);
});

test("a page on another origin reads the Date of the hub's 404 for a post", async () => {
  // The abandon of a text post decides by this Date (publish.ts, `abandonPost`).
  const client = createApiClient({ baseUrl: running().url, fetch: browser([]) });
  const read = await client.get("/posts/{post_id}", { path: { post_id: `01${"ab".repeat(32)}` } });
  if (read.ok) throw new Error("an unknown post was found");
  const missing = read.error;
  if (!(missing instanceof ApiProblem)) throw new Error(`not a problem: ${missing.kind}`);
  expect(missing.status).toBe(404);
  expect(missing.is("post_not_found")).toBe(true);
  const date = missing.read().headers.get("Date") ?? "";
  expect(date).toMatch(/^[A-Z][a-z]{2}, \d{2} [A-Z][a-z]{2} \d{4} \d{2}:\d{2}:\d{2} GMT$/);
});

test("a preflight for a method the path does not have fails as in a browser", async () => {
  const transport = browser([]);
  await expect(
    transport(`${running().url}/profiles/me`, { method: "PATCH", headers: {} }),
  ).rejects.toThrow(/preflight of PATCH \/profiles\/me: status 405/);
});

test("a page on another origin publishes an image, and another page verifies and downloads it", async () => {
  const preflights: Log = [];
  const transport = browser(preflights);
  const created = await createAccount(crypto, {
    baseUrl: running().url,
    hubRootKey: running().rootKey,
    store: new MemorySecretStore(),
    allowCleartextSigning: true,
    fetch: transport,
  });
  if (!created.ok) throw new Error(`${created.step}: ${created.error.message}`);
  const image = png(16, 16, 7);
  const draft = preparePost(crypto, {
    blocks: [
      {
        kind: "image",
        image: {
          contentId: crypto.contentId(image),
          size: image.length,
          mediaType: "image/png",
          width: 16,
          height: 16,
          aspectRatio: 1,
        },
      },
    ],
    language: "en",
  });
  if (!draft.ok) throw new Error(draft.fault.code);
  const published = await publishPost({
    crypto,
    session: created.session,
    client: created.client,
    fetch: transport,
    clock: systemClock,
    pending: draft.pending,
    bytes: async () => image,
    save: async () => true,
  });
  if (published.kind !== "published") throw new Error(JSON.stringify(published));
  // The grant, the upload with its grant header and type, the manifest and
  // the post each needed a preflight, and each passed.
  const preflighted = preflights.map((entry) => entry.replace(/[0-9a-f]{66}$/, "{id}"));
  expect(preflighted).toEqual(
    expect.arrayContaining([
      "POST /media/grants",
      "POST /hosted-storage/v1/uploads",
      "PUT /media/manifests/{id}",
      "PUT /posts/{id}",
    ]),
  );

  // A reader without an account, on another page.
  const reader = createApiClient({ baseUrl: running().url, fetch: browser([]) });
  const answer = await reader.get("/posts/{post_id}", { path: { post_id: published.postId } });
  if (!answer.ok) throw new Error(answer.error.message);
  const viewer = crypto.createViewerState(running().rootKey, systemClock);
  for (const certificate of answer.data.directory.hub_key_certificates) {
    viewer.addHubKeyCertificate(fromBase64(certificate));
  }
  const rootKey = await reader.get("/directory/accounts/{account}/root-key", {
    path: { account: created.session.accountText },
  });
  if (!rootKey.ok) throw new Error(rootKey.error.message);
  viewer.pinRootKey(created.session.account, fromBase64(rootKey.data.statement), []);
  if (answer.data.manifest == null) throw new Error("the post names no manifest");
  const post = viewer.verifyPost({
    record: fromBase64(answer.data.publication),
    post: fromBase64(answer.data.post),
    manifest: fromBase64(answer.data.manifest),
    standings: answer.data.directory.key_standings.map((standing) => fromBase64(standing)),
  });
  const [shown] = imagesOf(post, answer.data.display_hints);
  if (shown === undefined) throw new Error("the post has no image");
  const downloaded = await downloadImage({
    crypto,
    image: shown,
    addresses: directoryAddresses(reader, viewer),
    fetch: browser([]),
  });
  if (!downloaded.ok) throw new Error(JSON.stringify(downloaded.attempts));
  expect(Buffer.from(downloaded.bytes).equals(Buffer.from(image))).toBe(true);

  // The HEAD a lost upload answer sends, and the headers the module reads
  // from the provider, are readable from a page.
  const object = `${running().url}/hosted-storage/v1/objects/${shown.original}`;
  const head = await browser([])(object, { ...providerRequest, method: "HEAD" });
  expect(head.status).toBe(200);
  for (const [method, url] of [
    ["HEAD", object],
    ["POST", `${running().url}/hosted-storage/v1/uploads`],
  ] as const) {
    const raw = await fetch(url, { method, headers: { Origin: origin } });
    await raw.arrayBuffer();
    expect(items(raw.headers.get("access-control-expose-headers"))).toContain("Retry-After");
  }
});
