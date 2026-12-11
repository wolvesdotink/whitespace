// What the client promises about the requests it sends: redirects of signed
// requests, the body serialised once, no cache option, no console output and
// no state shared between calls.

import { once } from "node:events";
import { createServer, type IncomingMessage, type Server, type ServerResponse } from "node:http";
import type { AddressInfo } from "node:net";
import { createApiClient } from "../src/index";
import { account, baseUrl, fakeFetch, json, problem, recordingSigner } from "./helpers";

const keys = "/identity/accounts/{account}/keys";
const keysBody = { account, root_key: "x", devices: [], revocations: [] };
const created = { account, root_key_id: "aa", device_key_id: "bb" };

/** A response whose `redirected` and `url` say what a transport reports. */
function reported(response: Response, fields: { redirected?: boolean; url?: string }): Response {
  for (const [name, value] of Object.entries(fields)) {
    Object.defineProperty(response, name, { value });
  }
  return response;
}

describe("redirects the transport followed", () => {
  test("a response marked as redirected is a redirect error", async () => {
    const { fetch } = fakeFetch(() => reported(json(200, keysBody), { redirected: true }));
    const client = createApiClient({ baseUrl, fetch, signer: () => "c2ln" });

    const result = await client.get(keys, { path: { account } });

    expect(!result.ok && result.error).toMatchObject({
      kind: "redirect",
      status: 200,
      followed: true,
    });
  });

  test("a response from another URL is a redirect error", async () => {
    // React Native's legacy fetch sets no `redirected`, only the final URL.
    const { fetch } = fakeFetch(() =>
      reported(json(200, keysBody), {
        url: `https://other.example/identity/accounts/${account}/keys`,
      }),
    );
    const client = createApiClient({ baseUrl, fetch, signer: () => "c2ln" });

    const result = await client.get(keys, { path: { account } });

    expect(!result.ok && result.error).toMatchObject({ kind: "redirect", followed: true });
  });

  test("a response from the URL requested is used", async () => {
    const { fetch } = fakeFetch((request) =>
      reported(json(200, keysBody), { url: request.url, redirected: false }),
    );
    const client = createApiClient({ baseUrl, fetch, signer: () => "c2ln" });

    const result = await client.get(keys, { path: { account } });

    expect(result).toMatchObject({ ok: true, status: 200 });
  });

  test("an unsigned request may follow redirects", async () => {
    const { fetch } = fakeFetch(() =>
      reported(json(200, { status: "ok" }), { redirected: true, url: "https://other.example/" }),
    );
    const client = createApiClient({ baseUrl, fetch });

    const result = await client.get("/healthz");

    expect(result).toMatchObject({ ok: true, status: 200 });
  });

  test("a followed redirect that ends in a 3xx is marked as followed", async () => {
    // The transport followed a 307 and got a 302 without Location at the
    // other place, which it could not follow further.
    const { fetch } = fakeFetch(() =>
      reported(new Response(null, { status: 302 }), {
        redirected: true,
        url: `https://other.example/identity/accounts/${account}/keys`,
      }),
    );
    const client = createApiClient({ baseUrl, fetch, signer: () => "c2ln" });

    const result = await client.get(keys, { path: { account } });

    expect(!result.ok && result.error).toMatchObject({
      kind: "redirect",
      status: 302,
      followed: true,
    });
  });

  test("an unfollowed 3xx that the transport flags as redirected is not marked as followed", async () => {
    // Expo's fetch on Android sets `redirected` from the status of the
    // response it returns, so an unfollowed 307 from the URL requested has
    // the flag set. The signature did not travel.
    const { fetch } = fakeFetch((request) =>
      reported(
        new Response(null, { status: 307, headers: { Location: "https://other.example/x" } }),
        { redirected: true, url: request.url },
      ),
    );
    const client = createApiClient({ baseUrl, fetch, signer: () => "c2ln" });

    const result = await client.get(keys, { path: { account } });

    expect(!result.ok && result.error).toMatchObject({
      kind: "redirect",
      status: 307,
      followed: false,
    });
  });

  test("a success from the URL requested that is flagged as redirected is marked as followed", async () => {
    // A status outside 3xx with the flag set can only be redirect history,
    // for example a redirect that led back to the URL requested.
    const { fetch } = fakeFetch((request) =>
      reported(json(200, keysBody), { redirected: true, url: request.url }),
    );
    const client = createApiClient({ baseUrl, fetch, signer: () => "c2ln" });

    const result = await client.get(keys, { path: { account } });

    expect(!result.ok && result.error).toMatchObject({ kind: "redirect", followed: true });
  });

  test.each([
    ["only redirected", { redirected: true }],
    ["only the final URL", { url: `https://other.example/identity/accounts/${account}/keys` }],
  ])("a 3xx from a transport that reports %s is marked as followed", async (_, fields) => {
    const { fetch } = fakeFetch(() => reported(new Response(null, { status: 302 }), fields));
    const client = createApiClient({ baseUrl, fetch, signer: () => "c2ln" });

    const result = await client.get(keys, { path: { account } });

    expect(!result.ok && result.error).toMatchObject({
      kind: "redirect",
      status: 302,
      followed: true,
    });
  });

  test("a 3xx from the URL requested is an unfollowed redirect", async () => {
    const { fetch } = fakeFetch((request) =>
      reported(new Response(null, { status: 307, headers: { Location: "/x" } }), {
        redirected: false,
        url: request.url,
      }),
    );
    const client = createApiClient({ baseUrl, fetch, signer: () => "c2ln" });

    const result = await client.get(keys, { path: { account } });

    expect(!result.ok && result.error).toMatchObject({
      kind: "redirect",
      status: 307,
      followed: false,
    });
  });
});

describe("a redirect to another origin with Node's own fetch", () => {
  let hub: Server;
  let other: Server;
  let otherRequests: IncomingMessage[];
  let hubUrl: string;

  beforeEach(async () => {
    otherRequests = [];
    other = createServer((request: IncomingMessage, response: ServerResponse) => {
      otherRequests.push(request);
      response.writeHead(200, { "Content-Type": "application/json" });
      response.end(JSON.stringify(keysBody));
    });
    other.listen(0, "127.0.0.1");
    await once(other, "listening");
    const otherPort = (other.address() as AddressInfo).port;

    hub = createServer((request: IncomingMessage, response: ServerResponse) => {
      response.writeHead(307, { Location: `http://127.0.0.1:${otherPort}${request.url}` });
      response.end();
    });
    hub.listen(0, "127.0.0.1");
    await once(hub, "listening");
    hubUrl = `http://127.0.0.1:${(hub.address() as AddressInfo).port}`;
  });

  afterEach(async () => {
    hub.closeAllConnections();
    other.closeAllConnections();
    await Promise.all([
      new Promise((resolve) => hub.close(resolve)),
      new Promise((resolve) => other.close(resolve)),
    ]);
  });

  test("a signed request never reaches the other origin", async () => {
    // The local servers speak cleartext HTTP, with no proxy in between.
    const client = createApiClient({
      baseUrl: hubUrl,
      signer: () => "c2ln",
      allowCleartextSigning: true,
    });

    const result = await client.get(keys, { path: { account } });

    expect(!result.ok && result.error).toMatchObject({ kind: "redirect", status: 307 });
    expect(otherRequests).toHaveLength(0);
  });

  test("the servers do redirect: an unsigned request reaches the other origin", async () => {
    const client = createApiClient({ baseUrl: hubUrl });

    await client.get("/healthz");

    expect(otherRequests).toHaveLength(1);
  });
});

describe("each call", () => {
  test("serialises the body exactly once", async () => {
    const { fetch, sentBodies } = fakeFetch(() => json(201, created));
    const { signer, inputs } = recordingSigner();
    const client = createApiClient({ baseUrl, fetch, signer });
    let calls = 0;
    const body = {
      toJSON() {
        calls += 1;
        return { account, certificate: `call ${calls}` };
      },
    };

    await client.post("/identity/accounts", { body: body as never });

    expect(calls).toBe(1);
    expect(new TextDecoder().decode(sentBodies[0])).toContain("call 1");
    expect(inputs[0]?.body).toEqual(sentBodies[0]);
  });

  test("sets no cache option", async () => {
    const { fetch, sent } = fakeFetch(() => json(201, created));
    const client = createApiClient({ baseUrl, fetch, signer: () => "c2ln" });

    const signed = await client.post("/identity/accounts", { body: { account, certificate: "A" } });
    const unsigned = await client.get("/healthz");

    expect(signed.ok).toBe(true);
    expect(unsigned.ok).toBe(false);
    expect(sent).toHaveLength(2);
    for (const request of sent) expect(request.init).not.toHaveProperty("cache");
  });

  test("writes nothing to the console, on success or failure", async () => {
    const methods = ["log", "info", "warn", "error", "debug", "trace"] as const;
    const spies = methods.map((method) => jest.spyOn(console, method).mockImplementation(() => {}));
    try {
      const answers = [
        () => json(201, created),
        () => problem(400, { title: "Bad Request", code: "malformed" }),
        () => new Response("{", { status: 201, headers: { "Content-Type": "application/json" } }),
        () => Promise.reject(new TypeError("fetch failed")),
        () => new Response(null, { status: 307, headers: { Location: "/x" } }),
      ];
      for (const answer of answers) {
        const { fetch } = fakeFetch(answer);
        const client = createApiClient({ baseUrl, fetch, signer: () => "c2ln" });
        await client.post("/identity/accounts", { body: { account, certificate: "A" } });
      }
      const throwing = createApiClient({
        baseUrl,
        signer: () => {
          throw new Error("no key");
        },
      });
      await throwing.post("/identity/accounts", { body: { account, certificate: "A" } });

      for (const spy of spies) expect(spy).not.toHaveBeenCalled();
    } finally {
      for (const spy of spies) spy.mockRestore();
    }
  });

  test("shares no state with the call before it", async () => {
    const { fetch, sent, sentBodies } = fakeFetch((request) =>
      request.url.endsWith("/healthz") ? json(200, { status: "ok" }) : json(201, created),
    );
    const values = ["Zmlyc3Q", "c2Vjb25k"];
    let signed = 0;
    const signer = () => values[signed++] ?? "bGF0ZXI";
    const client = createApiClient({ baseUrl, fetch, signer });

    await client.post("/identity/accounts", { body: { account, certificate: "first" } });
    await client.get("/healthz");
    await client.post("/identity/accounts", { body: { account, certificate: "second" } });

    const [first, second, third] = sent.map((request) => request.init);
    expect(first?.headers).toEqual({
      Accept: "application/json, application/problem+json",
      "Content-Type": "application/json",
      "Whitespace-Signature": "Zmlyc3Q",
    });
    // The unsigned call in between carries neither the signature nor a body.
    expect(second?.headers).toEqual({ Accept: "application/json, application/problem+json" });
    expect(second?.body).toBeUndefined();
    expect(second?.redirect).toBe("follow");
    expect(third?.headers).toEqual({
      Accept: "application/json, application/problem+json",
      "Content-Type": "application/json",
      "Whitespace-Signature": "c2Vjb25k",
    });
    expect(first?.headers).not.toBe(third?.headers);
    expect(new TextDecoder().decode(sentBodies[0])).toContain("first");
    expect(new TextDecoder().decode(sentBodies[2])).toContain("second");
  });
});
