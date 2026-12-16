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
  loadCrypto,
  MemorySecretStore,
  type WhitespaceCrypto,
} from "../src/index.ts";
import { startHub, stopAllHubs, type TestHub } from "./hub.ts";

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

test("a preflight for a method the path does not have fails as in a browser", async () => {
  const transport = browser([]);
  await expect(
    transport(`${running().url}/profiles/me`, { method: "PATCH", headers: {} }),
  ).rejects.toThrow(/preflight of PATCH \/profiles\/me: status 405/);
});
