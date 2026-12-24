import { createApiClient } from "../src/index";
import { account, baseUrl, fakeFetch, json, problem, recordingSigner } from "./helpers";

const created = { account, root_key_id: "aa", device_key_id: "bb" };
const keysUrl = `/identity/accounts/${account}/keys`;
const signedKeys = { path: { account } } as const;

describe("signed requests", () => {
  test("the bytes signed are the bytes sent", async () => {
    const { fetch, sent, sentBodies } = fakeFetch(() => json(201, created));
    const { signer, inputs } = recordingSigner();
    const client = createApiClient({ baseUrl, fetch, signer });

    const body = { account, certificate: "AAAA" };
    const result = await client.post("/identity/accounts", { body });

    expect(result.ok).toBe(true);
    expect(sent).toHaveLength(1);
    const signedBody = inputs[0]?.body;
    expect(signedBody).toBeInstanceOf(Uint8Array);
    expect(sentBodies[0]).toEqual(signedBody);
    expect(new TextDecoder().decode(sentBodies[0])).toBe(JSON.stringify(body));
    expect(sent[0]?.init.body).toBeInstanceOf(Uint8Array);
  });

  test("a body with non-ASCII text is signed and sent as UTF-8", async () => {
    const { fetch, sentBodies } = fakeFetch(() => json(201, created));
    const { signer, inputs } = recordingSigner();
    const client = createApiClient({ baseUrl, fetch, signer });

    const certificate = "Grüße, 世界 😀";
    await client.post("/identity/accounts", { body: { account, certificate } });

    const expected = new TextEncoder().encode(JSON.stringify({ account, certificate }));
    expect(inputs[0]?.body).toEqual(expected);
    expect(sentBodies[0]).toEqual(expected);
    // "ü" is two bytes in UTF-8, 0xc3 0xbc. UTF-16 or Latin-1 would differ.
    expect(Buffer.from(expected).includes(Buffer.from([0xc3, 0xbc]))).toBe(true);
  });

  test("a picture is signed and sent as its own bytes", async () => {
    const { fetch, sent, sentBodies } = fakeFetch(() => json(200, { picture: "aa" }));
    const { signer, inputs } = recordingSigner();
    const client = createApiClient({ baseUrl, fetch, signer });

    const body = Uint8Array.of(0xff, 0xd8, 0x00, 0xff);
    await client.put("/media/pictures/{page}", { path: { page: account }, body });

    expect(inputs[0]?.body).toEqual(body);
    expect(sentBodies[0]).toEqual(body);
    expect(sent[0]?.init.headers).toMatchObject({ "Content-Type": "application/octet-stream" });
  });

  test("a request without a body signs zero bytes and sends no body", async () => {
    const { fetch, sent } = fakeFetch(() =>
      json(200, { account, root_key: "x", devices: [], revocations: [] }),
    );
    const { signer, inputs } = recordingSigner();
    const client = createApiClient({ baseUrl, fetch, signer });

    await client.get("/identity/accounts/{account}/keys", signedKeys);

    expect(inputs[0]?.body).toEqual(new Uint8Array(0));
    expect(sent[0]?.init.body).toBeUndefined();
  });

  test("the signer gets a copy, so it cannot change what is sent", async () => {
    const { fetch, sentBodies } = fakeFetch(() => json(201, created));
    const signer = jest.fn((input: { body: Uint8Array }) => {
      input.body.fill(0x41);
      return "c2ln";
    });
    const client = createApiClient({ baseUrl, fetch, signer });

    const body = { account, certificate: "AAAA" };
    await client.post("/identity/accounts", { body });

    expect(new TextDecoder().decode(sentBodies[0])).toBe(JSON.stringify(body));
  });

  test("the signer gets the method, path and raw query exactly as sent", async () => {
    const { fetch, sent } = fakeFetch(() =>
      json(200, { account, root_key: "x", devices: [], revocations: [] }),
    );
    const { signer, inputs } = recordingSigner();
    const client = createApiClient({ baseUrl: "https://hub.example/api/", fetch, signer });

    await client.get("/identity/accounts/{account}/keys", signedKeys);

    const sentUrl = new URL(sent[0]?.url ?? "");
    expect(inputs[0]).toMatchObject({
      method: "GET",
      path: `/api${keysUrl}`,
      rawQuery: "",
    });
    expect(sentUrl.pathname).toBe(inputs[0]?.path);
    expect(sentUrl.search).toBe("");
    expect(sentUrl.hash).toBe("");
    expect(sent[0]?.init.method).toBe(inputs[0]?.method);
    expect(sent[0]?.url).toBe(`https://hub.example/api${keysUrl}`);
  });

  test("a path parameter is signed in the percent-encoded form that is sent", async () => {
    const { fetch, sent } = fakeFetch(() =>
      json(200, { account, root_key: "x", devices: [], revocations: [] }),
    );
    const { signer, inputs } = recordingSigner();
    const client = createApiClient({ baseUrl, fetch, signer });

    await client.get("/identity/accounts/{account}/keys", { path: { account: "a b/ü?#" } });

    expect(inputs[0]?.path).toBe("/identity/accounts/a%20b%2F%C3%BC%3F%23/keys");
    expect(new URL(sent[0]?.url ?? "").pathname).toBe(inputs[0]?.path);
  });

  test.each([[""], ["."], [".."], ["\ud800"]])(
    "a path parameter %j is refused before anything is signed or sent",
    async (value) => {
      const { fetch } = fakeFetch(() => json(200, {}));
      const { signer } = recordingSigner();
      const client = createApiClient({ baseUrl, fetch, signer });

      const result = await client.get("/identity/accounts/{account}/keys", {
        path: { account: value },
      });

      expect(result.ok).toBe(false);
      expect(!result.ok && result.error).toMatchObject({
        kind: "request",
        reason: "invalid_path_parameter",
      });
      expect(signer).not.toHaveBeenCalled();
      expect(fetch).not.toHaveBeenCalled();
    },
  );

  test("the header carries the signer's value unchanged", async () => {
    const { fetch, sent } = fakeFetch(() => json(201, created));
    const value = "AQIDBAUGBwgJ-_abcXYZ019";
    const { signer } = recordingSigner(value);
    const client = createApiClient({ baseUrl, fetch, signer });

    await client.post("/identity/accounts", { body: { account, certificate: "AAAA" } });

    const headers = sent[0]?.init.headers as Record<string, string>;
    expect(headers["Whitespace-Signature"]).toBe(value);
    expect(headers["Content-Type"]).toBe("application/json");
  });

  test("a signed operation without a signer fails before anything is sent", async () => {
    const { fetch } = fakeFetch(() => json(201, created));
    const client = createApiClient({ baseUrl, fetch });

    const result = await client.post("/identity/accounts", {
      body: { account, certificate: "AAAA" },
    });

    expect(result.ok).toBe(false);
    expect(!result.ok && result.error).toMatchObject({
      kind: "signature",
      reason: "missing_signer",
      name: "ApiSignatureError",
    });
    expect(fetch).not.toHaveBeenCalled();
  });

  test("a signed operation over cleartext HTTP is refused unless the configuration allows it", async () => {
    const cleartext = "http://hub.example";
    const { fetch } = fakeFetch(() => json(201, created));
    const signer = jest.fn(() => "c2ln");
    const refusing = createApiClient({ baseUrl: cleartext, fetch, signer });

    const refused = await refusing.post("/identity/accounts", {
      body: { account, certificate: "AAAA" },
    });

    expect(!refused.ok && refused.error).toMatchObject({
      kind: "signature",
      reason: "cleartext_refused",
    });
    expect(signer).not.toHaveBeenCalled();
    expect(fetch).not.toHaveBeenCalled();

    // Without a signer the reason is the missing signer, as with any base URL.
    const unsignable = await createApiClient({ baseUrl: cleartext, fetch }).post(
      "/identity/accounts",
      { body: { account, certificate: "AAAA" } },
    );
    expect(!unsignable.ok && unsignable.error).toMatchObject({
      kind: "signature",
      reason: "missing_signer",
    });
    expect(fetch).not.toHaveBeenCalled();

    // A request that cannot be prepared fails for that reason first, with or
    // without a signer.
    const cycle: { self?: unknown } = {};
    cycle.self = cycle;
    for (const config of [{}, { signer }]) {
      const unprepared = await createApiClient({ baseUrl: cleartext, fetch, ...config }).post(
        "/identity/accounts",
        { body: cycle as never },
      );
      expect(!unprepared.ok && unprepared.error).toMatchObject({
        kind: "request",
        reason: "invalid_body",
      });
    }
    expect(signer).not.toHaveBeenCalled();
    expect(fetch).not.toHaveBeenCalled();

    // An unsigned operation carries no signature, so it may use cleartext.
    const health = fakeFetch(() => json(200, { status: "ok" }));
    const unsigned = await createApiClient({
      baseUrl: cleartext,
      fetch: health.fetch,
      signer,
    }).get("/healthz");
    expect(unsigned.ok).toBe(true);
    expect(signer).not.toHaveBeenCalled();

    const allowing = createApiClient({
      baseUrl: cleartext,
      fetch,
      signer,
      allowCleartextSigning: true,
    });
    const allowed = await allowing.post("/identity/accounts", {
      body: { account, certificate: "AAAA" },
    });
    expect(allowed.ok).toBe(true);
    expect(signer).toHaveBeenCalledTimes(1);
  });

  test("a signer that throws stops the request", async () => {
    const { fetch } = fakeFetch(() => json(201, created));
    const cause = new Error("no key");
    const client = createApiClient({
      baseUrl,
      fetch,
      signer: () => {
        throw cause;
      },
    });

    const result = await client.post("/identity/accounts", {
      body: { account, certificate: "AAAA" },
    });

    expect(!result.ok && result.error).toMatchObject({
      kind: "signature",
      reason: "signer_failed",
    });
    expect(!result.ok && "cause" in result.error).toBe(false);
    expect(fetch).not.toHaveBeenCalled();
  });

  test.each([["c2ln\r\nX-Other: 1"], ["c2ln=="], [""], ["a".repeat(8193)]])(
    "a signer value that is not strict base64url (%#) stops the request",
    async (value) => {
      const { fetch } = fakeFetch(() => json(201, created));
      const client = createApiClient({ baseUrl, fetch, signer: () => value });

      const result = await client.post("/identity/accounts", {
        body: { account, certificate: "AAAA" },
      });

      expect(!result.ok && result.error).toMatchObject({
        kind: "signature",
        reason: "invalid_signature_value",
      });
      expect(fetch).not.toHaveBeenCalled();
    },
  );

  test("an unsigned operation never calls the signer and never sends the header", async () => {
    const { fetch, sent } = fakeFetch(() => json(201, { account, expires_at: 1 }));
    const { signer } = recordingSigner();
    const client = createApiClient({ baseUrl, fetch, signer });

    await client.post("/identity/reservations", { body: { root_key: "AAAA" } });
    await client.post("/identity/accounts/{account}/sign-outs", {
      path: { account },
      body: { sign_out: "AAAA" },
    });

    expect(signer).not.toHaveBeenCalled();
    for (const request of sent) {
      const names = Object.keys(request.init.headers as Record<string, string>);
      expect(names.map((name) => name.toLowerCase())).not.toContain("whitespace-signature");
    }
  });

  test("an unsigned operation works without a signer", async () => {
    const { fetch } = fakeFetch(() => json(200, { status: "ok" }));
    const client = createApiClient({ baseUrl, fetch });

    const result = await client.get("/healthz");

    expect(result).toMatchObject({ ok: true, status: 200, data: { status: "ok" } });
  });

  test("a failed request is not retried", async () => {
    const network = fakeFetch(() => Promise.reject(new TypeError("fetch failed")));
    const unavailable = fakeFetch(() =>
      problem(503, { type: "about:blank", title: "Service Unavailable", status: 503 }),
    );
    for (const { fetch } of [network, unavailable]) {
      const { signer } = recordingSigner();
      const client = createApiClient({ baseUrl, fetch, signer });

      const result = await client.post("/identity/accounts", {
        body: { account, certificate: "AAAA" },
      });

      expect(result.ok).toBe(false);
      expect(fetch).toHaveBeenCalledTimes(1);
      expect(signer).toHaveBeenCalledTimes(1);
    }
  });

  test("each call is signed anew", async () => {
    const { fetch } = fakeFetch(() => json(201, created));
    const { signer } = recordingSigner();
    const client = createApiClient({ baseUrl, fetch, signer });

    const body = { account, certificate: "AAAA" };
    await client.post("/identity/accounts", { body });
    await client.post("/identity/accounts", { body });

    expect(signer).toHaveBeenCalledTimes(2);
  });

  test("a signed request does not follow redirects", async () => {
    const { fetch, sent } = fakeFetch(
      () => new Response(null, { status: 307, headers: { Location: "https://other.example/" } }),
    );
    const { signer } = recordingSigner();
    const client = createApiClient({ baseUrl, fetch, signer });

    const result = await client.get("/identity/accounts/{account}/keys", signedKeys);

    expect(sent[0]?.init.redirect).toBe("manual");
    expect(fetch).toHaveBeenCalledTimes(1);
    expect(!result.ok && result.error).toMatchObject({ kind: "redirect", status: 307 });
  });

  test("a browser's opaque redirect of a signed request is a redirect error", async () => {
    const opaque = { type: "opaqueredirect", status: 0, headers: new Headers() } as Response;
    const { fetch } = fakeFetch(() => opaque);
    const { signer } = recordingSigner();
    const client = createApiClient({ baseUrl, fetch, signer });

    const result = await client.get("/identity/accounts/{account}/keys", signedKeys);

    expect(!result.ok && result.error).toMatchObject({ kind: "redirect", status: 0 });
  });

  test("an unsigned request follows redirects as fetch does", async () => {
    const { fetch, sent } = fakeFetch(() => json(200, { status: "ok" }));
    const client = createApiClient({ baseUrl, fetch });

    await client.get("/healthz");

    expect(sent[0]?.init.redirect).toBe("follow");
  });

  test("no request sends cookies", async () => {
    const { fetch, sent } = fakeFetch(() => json(201, created));
    const client = createApiClient({ baseUrl, fetch, signer: () => "c2ln" });

    await client.get("/healthz");
    await client.post("/identity/accounts", { body: { account, certificate: "AAAA" } });

    expect(sent.map((request) => request.init.credentials)).toEqual(["omit", "omit"]);
  });
});
